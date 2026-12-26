import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

import type {
	GithubUpdateCheckResult,
	GithubUpdateInfo,
	GithubUpdateProgressEvent,
} from './types'

export function githubCheckForUpdate(ignoreSkipped = false): Promise<GithubUpdateCheckResult> {
	return invoke<GithubUpdateCheckResult>('github_check_for_update', { ignoreSkipped })
}

export function githubSkipUpdateVersion(version: string): Promise<void> {
	return invoke<void>('github_skip_update_version', { version })
}

export function githubClearSkippedUpdate(): Promise<void> {
	return invoke<void>('github_clear_skipped_update')
}

export function githubDownloadAndInstallUpdate(update: GithubUpdateInfo): Promise<void> {
	return invoke<void>('github_download_and_install_update', { update })
}

export function githubCancelUpdateDownload(): Promise<void> {
	return invoke<void>('github_cancel_update_download')
}

export async function githubSubscribeUpdateProgress(
	onProgress: (event: GithubUpdateProgressEvent) => void,
): Promise<() => void> {
	return listen<GithubUpdateProgressEvent>('github-update://progress', (event) => {
		onProgress(event.payload)
	})
}
