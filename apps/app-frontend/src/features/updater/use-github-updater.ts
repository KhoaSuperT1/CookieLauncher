import { ref } from 'vue'

import {
	githubCancelUpdateDownload,
	githubCheckForUpdate,
	githubDownloadAndInstallUpdate,
	githubSkipUpdateVersion,
	githubSubscribeUpdateProgress,
} from '@/platform/updater/ipc'
import type {
	GithubUpdateCheckResult,
	GithubUpdateInfo,
	GithubUpdateProgressEvent,
} from '@/platform/updater/types'

const updateInfo = ref<GithubUpdateInfo | null>(null)
const currentVersion = ref<string | null>(null)
const skippedVersion = ref<string | null>(null)
const modalOpen = ref(false)
const checking = ref(false)
const updating = ref(false)
const cancelling = ref(false)
const progress = ref<GithubUpdateProgressEvent | null>(null)
const error = ref<string | null>(null)
const statusMessage = ref<string | null>(null)

function extractErrorMessage(err: unknown): string {
	if (typeof err === 'string' && err.trim().length > 0) {
		return err
	}
	if (err instanceof Error && err.message.trim().length > 0) {
		return err.message
	}
	if (typeof err === 'object' && err !== null && 'message' in err) {
		const message = (err as { message?: unknown }).message
		if (typeof message === 'string' && message.trim().length > 0) {
			return message
		}
	}
	return 'An unexpected update error occurred.'
}

async function checkForUpdates(options?: {
	manual?: boolean
}): Promise<GithubUpdateCheckResult | null> {
	if (checking.value) {
		return null
	}
	const manual = options?.manual === true
	checking.value = true
	if (manual) {
		error.value = null
		statusMessage.value = null
	}
	try {
		const result = await githubCheckForUpdate(manual)
		currentVersion.value = result.current_version
		skippedVersion.value = result.skipped_version
		if (result.update_available && result.update) {
			updateInfo.value = result.update
			error.value = null
			progress.value = null
			modalOpen.value = true
		} else if (manual) {
			updateInfo.value = result.update
			if (result.skipped && result.update) {
				error.value = null
				progress.value = null
				modalOpen.value = true
			} else {
				statusMessage.value = `You are up to date (v${result.current_version}).`
			}
		}
		return result
	} catch (err) {
		if (manual) {
			const message = extractErrorMessage(err)
			error.value = message
			statusMessage.value = message
		}
		return null
	} finally {
		checking.value = false
	}
}

async function skipUpdate(): Promise<void> {
	if (updating.value || !updateInfo.value) {
		return
	}
	const target = updateInfo.value
	try {
		await githubSkipUpdateVersion(target.latest_version)
		skippedVersion.value = target.latest_version
		modalOpen.value = false
		error.value = null
	} catch (err) {
		error.value = extractErrorMessage(err)
	}
}

function dismissModal(): void {
	if (updating.value) {
		return
	}
	modalOpen.value = false
	error.value = null
}

async function installUpdate(): Promise<void> {
	if (updating.value || !updateInfo.value) {
		return
	}
	const target = updateInfo.value
	updating.value = true
	cancelling.value = false
	error.value = null
	progress.value = {
		stage: 'downloading',
		downloaded_bytes: 0,
		total_bytes: target.asset_size || null,
		percent: 0,
		speed_bps: 0,
	}
	let unlisten: (() => void) | null = null
	let succeeded = false
	try {
		unlisten = await githubSubscribeUpdateProgress((event) => {
			progress.value = event
		})
		await githubDownloadAndInstallUpdate(target)
		succeeded = true
		progress.value = {
			stage: 'restarting',
			downloaded_bytes: progress.value?.downloaded_bytes ?? target.asset_size,
			total_bytes: progress.value?.total_bytes ?? (target.asset_size || null),
			percent: 100,
			speed_bps: 0,
		}
	} catch (err) {
		error.value = extractErrorMessage(err)
		progress.value = null
	} finally {
		if (unlisten) {
			unlisten()
		}
		cancelling.value = false
		if (!succeeded) {
			updating.value = false
		}
	}
}

async function cancelUpdate(): Promise<void> {
	if (!updating.value || cancelling.value) {
		return
	}
	cancelling.value = true
	try {
		await githubCancelUpdateDownload()
	} catch (err) {
		cancelling.value = false
		error.value = extractErrorMessage(err)
	}
}

export function useGithubUpdater() {
	return {
		updateInfo,
		currentVersion,
		skippedVersion,
		modalOpen,
		checking,
		updating,
		cancelling,
		progress,
		error,
		statusMessage,
		checkForUpdates,
		skipUpdate,
		dismissModal,
		installUpdate,
		cancelUpdate,
	}
}
