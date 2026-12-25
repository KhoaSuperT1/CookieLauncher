import { computed, ref } from 'vue'

import {
	bedrockCancelTask,
	bedrockCreateComMojangBackup,
	bedrockCreateInstallation,
	bedrockDeleteInstallation,
	bedrockDownloadAndExtractVersion,
	bedrockGetSettings,
	bedrockGetSystemStatus,
	bedrockLaunchInstallation,
	bedrockListBackups,
	bedrockListInstallations,
	bedrockListVersions,
	bedrockOpenDataFolder,
	bedrockOpenDeveloperSettings,
	bedrockRefreshVersionCatalog,
	bedrockRemoveVersionFiles,
	bedrockRestoreComMojangBackup,
	bedrockSubscribeTaskEvents,
	bedrockUpdateInstallation,
	bedrockUpdateSettings,
} from '@/platform/bedrock/ipc'
import {
	type BedrockActiveTaskState,
	type BedrockBackup,
	type BedrockDownloadProgressEvent,
	type BedrockErrorPayload,
	type BedrockExtractProgressEvent,
	type BedrockInstallation,
	type BedrockLaunchResult,
	type BedrockPackageProgressEvent,
	type BedrockSettings,
	type BedrockSettingsPatch,
	type BedrockSystemStatus,
	type BedrockTaskFinishedEvent,
	type BedrockTaskHandle,
	type BedrockVersion,
	type CreateInstallationInput,
	formatBedrockError,
	isBedrockErrorPayload,
	type UpdateInstallationInput,
} from '@/platform/bedrock/types'

const systemStatus = ref<BedrockSystemStatus | null>(null)
const settings = ref<BedrockSettings | null>(null)
const installations = ref<BedrockInstallation[]>([])
const versions = ref<BedrockVersion[]>([])
const backups = ref<BedrockBackup[]>([])
const activeTasks = ref<Record<string, BedrockActiveTaskState>>({})
const selectedInstallationId = ref<string | null>(null)
const loading = ref(false)
const loadingBackups = ref(false)
const creatingBackup = ref(false)
const restoringBackupId = ref<string | null>(null)
const launchingInstallationId = ref<string | null>(null)
const packageProgress = ref<BedrockPackageProgressEvent | null>(null)
const lastLaunchResult = ref<BedrockLaunchResult | null>(null)
const refreshingStatus = ref(false)
const refreshingVersions = ref(false)
const removingVersionUuids = ref<Set<string>>(new Set())
const savingSettings = ref(false)
const error = ref<BedrockErrorPayload | string | null>(null)

let loadGeneration = 0
let versionsGeneration = 0
let backupsGeneration = 0
let catalogRefreshGeneration = 0
let pendingVersionsReload = false
let selectionSaveChain: Promise<void> = Promise.resolve()
let selectionGeneration = 0
let listenerRefCount = 0
let listenerGeneration = 0
let taskUnlisten: (() => void) | null = null
let listenerAttachPromise: Promise<void> | null = null
const finishedTaskIds = new Set<string>()
const maxFinishedTaskHistory = 64

const selectedInstallation = computed<BedrockInstallation | null>(() => {
	if (!selectedInstallationId.value) {
		return null
	}
	return installations.value.find((item) => item.id === selectedInstallationId.value) ?? null
})

const activeTaskCount = computed(() => Object.keys(activeTasks.value).length)

function syncSelectedInstallation() {
	const currentId = selectedInstallationId.value
	if (currentId && installations.value.some((item) => item.id === currentId)) {
		return
	}
	const defaultId = settings.value?.default_installation_id
	if (defaultId && installations.value.some((item) => item.id === defaultId)) {
		selectedInstallationId.value = defaultId
		return
	}
	selectedInstallationId.value = installations.value[0]?.id ?? null
}

function toErrorValue(err: unknown): BedrockErrorPayload | string {
	return isBedrockErrorPayload(err) ? err : formatBedrockError(err)
}

function captureError(err: unknown): BedrockErrorPayload | string {
	const value = toErrorValue(err)
	error.value = value
	return value
}

function rememberFinishedTask(taskId: string): void {
	if (finishedTaskIds.size >= maxFinishedTaskHistory) {
		const oldest = finishedTaskIds.values().next().value
		if (oldest !== undefined) {
			finishedTaskIds.delete(oldest)
		}
	}
	finishedTaskIds.add(taskId)
}

function upsertDownloadProgress(payload: BedrockDownloadProgressEvent): void {
	if (finishedTaskIds.has(payload.task_id)) {
		return
	}
	const existing = activeTasks.value[payload.version_uuid]
	activeTasks.value = {
		...activeTasks.value,
		[payload.version_uuid]: {
			task_id: payload.task_id,
			version_uuid: payload.version_uuid,
			mode: payload.phase,
			downloaded_bytes: payload.downloaded_bytes,
			total_bytes: payload.total_bytes,
			speed_bps: payload.speed_bps,
			processed_entries: existing?.processed_entries ?? 0,
			total_entries: existing?.total_entries ?? 0,
			extracted_bytes: existing?.extracted_bytes ?? 0,
		},
	}
}

function upsertExtractProgress(payload: BedrockExtractProgressEvent): void {
	if (finishedTaskIds.has(payload.task_id)) {
		return
	}
	const existing = activeTasks.value[payload.version_uuid]
	activeTasks.value = {
		...activeTasks.value,
		[payload.version_uuid]: {
			task_id: payload.task_id,
			version_uuid: payload.version_uuid,
			mode: 'extracting',
			downloaded_bytes: existing?.downloaded_bytes ?? 0,
			total_bytes: existing?.total_bytes ?? null,
			speed_bps: 0,
			processed_entries: payload.processed_entries,
			total_entries: payload.total_entries,
			extracted_bytes: payload.extracted_bytes,
		},
	}
}

function handleTaskFinished(payload: BedrockTaskFinishedEvent): void {
	rememberFinishedTask(payload.task_id)
	const nextTasks: Record<string, BedrockActiveTaskState> = {}
	let removed = false
	for (const [versionUuid, task] of Object.entries(activeTasks.value)) {
		if (task.task_id === payload.task_id) {
			removed = true
		} else {
			nextTasks[versionUuid] = task
		}
	}
	if (removed) {
		activeTasks.value = nextTasks
	}
	if (payload.status === 'failed' && payload.error) {
		captureError(payload.error)
	}
	if (refreshingVersions.value) {
		pendingVersionsReload = true
		return
	}
	void loadVersions()
}

function handlePackageProgress(payload: BedrockPackageProgressEvent): void {
	packageProgress.value = payload
}

function attachTaskListeners(): void {
	listenerRefCount += 1
	if (taskUnlisten || listenerAttachPromise) {
		return
	}
	const generation = ++listenerGeneration
	listenerAttachPromise = bedrockSubscribeTaskEvents({
		onDownloadProgress: upsertDownloadProgress,
		onExtractProgress: upsertExtractProgress,
		onPackageProgress: handlePackageProgress,
		onTaskFinished: handleTaskFinished,
	})
		.then((unlisten) => {
			if (listenerRefCount <= 0 || generation !== listenerGeneration) {
				unlisten()
				return
			}
			taskUnlisten = unlisten
		})
		.catch((err) => {
			if (listenerRefCount > 0 && generation === listenerGeneration) {
				captureError(err)
			}
		})
		.finally(() => {
			if (generation === listenerGeneration) {
				listenerAttachPromise = null
			}
		})
}

function detachTaskListeners(): void {
	if (listenerRefCount > 0) {
		listenerRefCount -= 1
	}
	if (listenerRefCount > 0) {
		return
	}
	listenerGeneration += 1
	listenerAttachPromise = null
	if (taskUnlisten) {
		const unlisten = taskUnlisten
		taskUnlisten = null
		unlisten()
	}
}

async function loadVersions(
	query?: string | null,
	installedOnly?: boolean | null,
): Promise<BedrockVersion[] | null> {
	const generation = ++versionsGeneration
	try {
		const list = await bedrockListVersions(query, installedOnly)
		if (generation === versionsGeneration) {
			versions.value = list
		}
		return list
	} catch (err) {
		if (generation === versionsGeneration) {
			captureError(err)
		}
		return null
	}
}

async function refreshVersionCatalog(): Promise<BedrockVersion[] | null> {
	const generation = ++versionsGeneration
	const refreshGeneration = ++catalogRefreshGeneration
	refreshingVersions.value = true
	error.value = null
	try {
		const refreshed = await bedrockRefreshVersionCatalog()
		if (generation === versionsGeneration) {
			versions.value = refreshed
		}
		return refreshed
	} catch (err) {
		captureError(err)
		return null
	} finally {
		if (refreshGeneration === catalogRefreshGeneration) {
			refreshingVersions.value = false
			if (pendingVersionsReload) {
				pendingVersionsReload = false
				void loadVersions()
			}
		}
	}
}

async function downloadAndExtractVersion(
	uuid: string,
): Promise<{ handle: BedrockTaskHandle | null; error: BedrockErrorPayload | string | null }> {
	error.value = null
	try {
		const handle = await bedrockDownloadAndExtractVersion(uuid)
		const existing = activeTasks.value[handle.version_uuid]
		if (
			!finishedTaskIds.has(handle.task_id) &&
			(!existing || existing.task_id !== handle.task_id)
		) {
			activeTasks.value = {
				...activeTasks.value,
				[handle.version_uuid]: {
					task_id: handle.task_id,
					version_uuid: handle.version_uuid,
					mode: 'resolving',
					downloaded_bytes: 0,
					total_bytes: null,
					speed_bps: 0,
					processed_entries: 0,
					total_entries: 0,
					extracted_bytes: 0,
				},
			}
		}
		return { handle, error: null }
	} catch (err) {
		const value = captureError(err)
		return { handle: null, error: value }
	}
}

async function cancelTask(taskId: string): Promise<boolean> {
	try {
		await bedrockCancelTask(taskId)
		return true
	} catch (err) {
		captureError(err)
		return false
	}
}

function isRemovingVersion(uuid: string): boolean {
	return removingVersionUuids.value.has(uuid)
}

async function removeVersionFiles(
	uuid: string,
): Promise<{ removed: boolean; error: BedrockErrorPayload | string | null }> {
	const nextStart = new Set(removingVersionUuids.value)
	nextStart.add(uuid)
	removingVersionUuids.value = nextStart
	try {
		await bedrockRemoveVersionFiles(uuid)
		await loadVersions()
		return { removed: true, error: null }
	} catch (err) {
		return { removed: false, error: toErrorValue(err) }
	} finally {
		const nextEnd = new Set(removingVersionUuids.value)
		nextEnd.delete(uuid)
		removingVersionUuids.value = nextEnd
	}
}

async function loadBackups(installationId?: string | null): Promise<BedrockBackup[] | null> {
	const generation = ++backupsGeneration
	loadingBackups.value = true
	try {
		const list = await bedrockListBackups(installationId)
		if (generation === backupsGeneration) {
			backups.value = list
		}
		return list
	} catch (err) {
		if (generation === backupsGeneration) {
			captureError(err)
		}
		return null
	} finally {
		if (generation === backupsGeneration) {
			loadingBackups.value = false
		}
	}
}

async function launchInstallation(
	installationId: string,
): Promise<{ result: BedrockLaunchResult | null; error: BedrockErrorPayload | string | null }> {
	if (launchingInstallationId.value !== null) {
		return { result: null, error: 'A Bedrock launch is already in progress.' }
	}
	launchingInstallationId.value = installationId
	lastLaunchResult.value = null
	packageProgress.value = null
	try {
		const result = await bedrockLaunchInstallation(installationId)
		lastLaunchResult.value = result
		return { result, error: null }
	} catch (err) {
		return { result: null, error: toErrorValue(err) }
	} finally {
		const currentBackupsGeneration = ++backupsGeneration
		const [statusResult, installationsResult, backupsResult] = await Promise.allSettled([
			bedrockGetSystemStatus(),
			bedrockListInstallations(),
			bedrockListBackups(),
		])
		if (statusResult.status === 'fulfilled') {
			systemStatus.value = statusResult.value
		}
		if (installationsResult.status === 'fulfilled') {
			installations.value = installationsResult.value
			syncSelectedInstallation()
		}
		if (backupsResult.status === 'fulfilled' && currentBackupsGeneration === backupsGeneration) {
			backups.value = backupsResult.value
		}
		if (launchingInstallationId.value === installationId) {
			launchingInstallationId.value = null
		}
	}
}

async function createBackup(
	installationId: string | null,
	label: string,
): Promise<{ backup: BedrockBackup | null; error: BedrockErrorPayload | string | null }> {
	creatingBackup.value = true
	try {
		const backup = await bedrockCreateComMojangBackup(installationId, label)
		const currentBackupsGeneration = ++backupsGeneration
		backups.value = [backup, ...backups.value.filter((item) => item.id !== backup.id)]
		try {
			const refreshed = await bedrockListBackups()
			if (currentBackupsGeneration === backupsGeneration) {
				backups.value = refreshed
			}
		} catch {
			return { backup, error: null }
		}
		return { backup, error: null }
	} catch (err) {
		return { backup: null, error: toErrorValue(err) }
	} finally {
		creatingBackup.value = false
	}
}

async function restoreBackup(
	backupId: string,
): Promise<{ restored: boolean; error: BedrockErrorPayload | string | null }> {
	restoringBackupId.value = backupId
	try {
		await bedrockRestoreComMojangBackup(backupId)
		return { restored: true, error: null }
	} catch (err) {
		return { restored: false, error: toErrorValue(err) }
	} finally {
		if (restoringBackupId.value === backupId) {
			restoringBackupId.value = null
		}
	}
}

async function openDataFolder(target: string): Promise<boolean> {
	try {
		await bedrockOpenDataFolder(target)
		return true
	} catch (err) {
		captureError(err)
		return false
	}
}

async function loadAll(): Promise<void> {
	const generation = ++loadGeneration
	const currentVersionsGeneration = ++versionsGeneration
	const currentBackupsGeneration = ++backupsGeneration
	loading.value = true
	error.value = null
	try {
		const [statusResult, settingsResult, installationsResult, versionsResult, backupsResult] =
			await Promise.allSettled([
				bedrockGetSystemStatus(),
				bedrockGetSettings(),
				bedrockListInstallations(),
				bedrockListVersions(),
				bedrockListBackups(),
			])

		if (generation !== loadGeneration) {
			return
		}

		let firstError: unknown = null

		if (statusResult.status === 'fulfilled') {
			systemStatus.value = statusResult.value
		} else if (firstError === null) {
			firstError = statusResult.reason
		}

		if (settingsResult.status === 'fulfilled') {
			settings.value = settingsResult.value
		} else if (firstError === null) {
			firstError = settingsResult.reason
		}

		if (installationsResult.status === 'fulfilled') {
			installations.value = installationsResult.value
		} else if (firstError === null) {
			firstError = installationsResult.reason
		}

		if (versionsResult.status === 'fulfilled') {
			if (currentVersionsGeneration === versionsGeneration) {
				versions.value = versionsResult.value
			}
		} else if (firstError === null) {
			firstError = versionsResult.reason
		}

		if (backupsResult.status === 'fulfilled') {
			if (currentBackupsGeneration === backupsGeneration) {
				backups.value = backupsResult.value
			}
		} else if (firstError === null) {
			firstError = backupsResult.reason
		}

		syncSelectedInstallation()

		if (firstError !== null) {
			captureError(firstError)
		}
	} finally {
		if (generation === loadGeneration) {
			loading.value = false
		}
	}
}

async function refreshSystemStatus(): Promise<BedrockSystemStatus | null> {
	refreshingStatus.value = true
	try {
		const status = await bedrockGetSystemStatus()
		systemStatus.value = status
		return status
	} catch (err) {
		captureError(err)
		return null
	} finally {
		refreshingStatus.value = false
	}
}

async function openDeveloperSettings(): Promise<boolean> {
	try {
		await bedrockOpenDeveloperSettings()
		return true
	} catch (err) {
		captureError(err)
		return false
	}
}

async function saveSettings(patch: BedrockSettingsPatch): Promise<BedrockSettings | null> {
	savingSettings.value = true
	error.value = null
	try {
		const updated = await bedrockUpdateSettings(patch)
		settings.value = updated
		syncSelectedInstallation()
		return updated
	} catch (err) {
		captureError(err)
		return null
	} finally {
		savingSettings.value = false
	}
}

async function createInstallation(
	input: CreateInstallationInput,
): Promise<{ installation: BedrockInstallation | null; error: BedrockErrorPayload | string | null }> {
	try {
		const created = await bedrockCreateInstallation(input)
		installations.value = [...installations.value, created]
		if (!selectedInstallationId.value) {
			selectedInstallationId.value = created.id
		}
		return { installation: created, error: null }
	} catch (err) {
		return { installation: null, error: toErrorValue(err) }
	}
}

async function updateInstallation(
	input: UpdateInstallationInput,
): Promise<{ installation: BedrockInstallation | null; error: BedrockErrorPayload | string | null }> {
	try {
		const updated = await bedrockUpdateInstallation(input)
		installations.value = installations.value.map((item) =>
			item.id === updated.id ? updated : item,
		)
		return { installation: updated, error: null }
	} catch (err) {
		return { installation: null, error: toErrorValue(err) }
	}
}

async function deleteInstallation(
	id: string,
	deleteData: boolean,
): Promise<{ deleted: boolean; error: BedrockErrorPayload | string | null }> {
	try {
		await bedrockDeleteInstallation(id, deleteData)
		installations.value = installations.value.filter((item) => item.id !== id)
		if (settings.value?.default_installation_id === id) {
			settings.value = {
				...settings.value,
				default_installation_id: null,
			}
		}
		if (selectedInstallationId.value === id) {
			selectedInstallationId.value = null
		}
		syncSelectedInstallation()
		return { deleted: true, error: null }
	} catch (err) {
		return { deleted: false, error: toErrorValue(err) }
	}
}

function selectInstallation(id: string | null): void {
	selectedInstallationId.value = id
	if (id && settings.value && settings.value.default_installation_id !== id) {
		const generation = ++selectionGeneration
		selectionSaveChain = selectionSaveChain
			.catch(() => {})
			.then(async () => {
				if (generation !== selectionGeneration) {
					return
				}
				const updated = await bedrockUpdateSettings({ default_installation_id: id })
				if (generation === selectionGeneration) {
					settings.value = updated
				}
			})
			.catch((err) => {
				if (generation === selectionGeneration) {
					captureError(err)
				}
			})
	}
}

function clearError(): void {
	error.value = null
}

export function useBedrockStore() {
	return {
		systemStatus,
		settings,
		installations,
		versions,
		backups,
		activeTasks,
		activeTaskCount,
		selectedInstallationId,
		selectedInstallation,
		loading,
		loadingBackups,
		creatingBackup,
		restoringBackupId,
		launchingInstallationId,
		packageProgress,
		lastLaunchResult,
		refreshingStatus,
		refreshingVersions,
		removingVersionUuids,
		isRemovingVersion,
		savingSettings,
		error,
		attachTaskListeners,
		detachTaskListeners,
		loadAll,
		loadVersions,
		loadBackups,
		refreshVersionCatalog,
		downloadAndExtractVersion,
		cancelTask,
		removeVersionFiles,
		launchInstallation,
		createBackup,
		restoreBackup,
		openDataFolder,
		refreshSystemStatus,
		openDeveloperSettings,
		saveSettings,
		createInstallation,
		updateInstallation,
		deleteInstallation,
		selectInstallation,
		clearError,
	}
}
