import { computed, ref, watch } from 'vue'

import {
	bedrockCancelTask,
	bedrockClearPackageCache,
	bedrockCreateComMojangBackup,
	bedrockCreateInstallation,
	bedrockDeleteInstallation,
	bedrockDownloadAndExtractVersion,
	bedrockGetPackageCacheStats,
	bedrockGetSettings,
	bedrockGetSystemStatus,
	bedrockImportContent,
	bedrockLaunchInstallation,
	bedrockListBackups,
	bedrockListInstallations,
	bedrockListVersions,
	bedrockMigrateDirectory,
	bedrockOpenDataFolder,
	bedrockOpenDeveloperSettings,
	bedrockPickContentFile,
	bedrockPreviewDirectoryMigration,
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
	type BedrockChannel,
	type BedrockClearCacheResult,
	type BedrockDirectoryKind,
	type BedrockDirectoryMigrationPlan,
	type BedrockDirectoryMigrationProgressEvent,
	type BedrockDirectoryMigrationResult,
	type BedrockDownloadProgressEvent,
	type BedrockErrorPayload,
	type BedrockExtractProgressEvent,
	type BedrockGlobalProgress,
	type BedrockImportResult,
	type BedrockInstallation,
	type BedrockLaunchResult,
	type BedrockPackageCacheStats,
	type BedrockPackageProgressEvent,
	type BedrockPackageStage,
	type BedrockSettings,
	type BedrockSettingsPatch,
	type BedrockSystemStatus,
	type BedrockTaskFinishedEvent,
	type BedrockTaskHandle,
	type BedrockVersion,
	type CreateInstallationInput,
	formatBedrockError,
	formatBedrockVersionDisplayName,
	isBedrockErrorPayload,
	type UpdateInstallationInput,
} from '@/platform/bedrock/types'

const LATEST_RELEASE_UUID = 'latest-release'
const LATEST_PREVIEW_UUID = 'latest-preview'
const LATEST_BETA_UUID = 'latest-beta'
const SYNTHETIC_VERSION_UUIDS = new Set([
	LATEST_RELEASE_UUID,
	LATEST_PREVIEW_UUID,
	LATEST_BETA_UUID,
])

function compareVersionDesc(a: BedrockVersion, b: BedrockVersion): number {
	const aParts = a.version_name.split('.').map((part) => Number.parseInt(part, 10))
	const bParts = b.version_name.split('.').map((part) => Number.parseInt(part, 10))
	const maxLen = Math.max(aParts.length, bParts.length)
	for (let i = 0; i < maxLen; i += 1) {
		const av = Number.isFinite(aParts[i]) ? aParts[i] : 0
		const bv = Number.isFinite(bParts[i]) ? bParts[i] : 0
		if (bv !== av) {
			return bv - av
		}
	}
	return b.updated_at.localeCompare(a.updated_at)
}

function pickLatestForChannel(channel: BedrockChannel): BedrockVersion | null {
	const matches = versions.value.filter(
		(item) => !SYNTHETIC_VERSION_UUIDS.has(item.uuid) && item.channel === channel,
	)
	if (matches.length === 0) {
		return null
	}
	matches.sort(compareVersionDesc)
	return matches[0] ?? null
}

const STAGE_LABELS: Record<BedrockPackageStage, string> = {
	downloading: 'Downloading package',
	extracting: 'Extracting package',
	backing_up: 'Backing up com.mojang',
	removing_old: 'Removing previous package',
	registering: 'Registering package',
	syncing_data: 'Syncing profile data',
	launching: 'Launching Minecraft',
	running: 'Running',
}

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
const importingContent = ref(false)
const importingInstallationId = ref<string | null>(null)

function syncBedrockHibernation(): void {
	if (typeof document === 'undefined') return
	const running =
		systemStatus.value?.bedrock_running === true || launchingInstallationId.value !== null
	document.documentElement.dataset.bedrockRunning = running ? '1' : '0'
	document.documentElement.classList.toggle(
		'game-running-hibernated',
		document.documentElement.dataset.javaRunning === '1' ||
			document.documentElement.dataset.bedrockRunning === '1',
	)
}

watch(
	[() => systemStatus.value?.bedrock_running, launchingInstallationId],
	syncBedrockHibernation,
	{ immediate: true },
)
const packageProgress = ref<BedrockPackageProgressEvent | null>(null)
const migrationProgress = ref<BedrockDirectoryMigrationProgressEvent | null>(null)
const migratingDirectory = ref(false)
const lastLaunchResult = ref<BedrockLaunchResult | null>(null)
const refreshingStatus = ref(false)
const refreshingVersions = ref(false)
const removingVersionUuids = ref<Set<string>>(new Set())
const packageCacheStats = ref<BedrockPackageCacheStats | null>(null)
const clearingPackageCache = ref(false)
const savingSettings = ref(false)
const error = ref<BedrockErrorPayload | string | null>(null)
const autoCatalogRefreshed = ref(false)

let loadGeneration = 0
let statusGeneration = 0
let statusRefreshGeneration = 0
let installationsGeneration = 0
let versionsGeneration = 0
let backupsGeneration = 0
let cacheStatsGeneration = 0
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

function formatCompactBytes(bytes: number): string {
	if (!Number.isFinite(bytes) || bytes < 0) {
		return '0 B'
	}
	if (bytes < 1024) {
		return `${Math.round(bytes)} B`
	}
	const kb = bytes / 1024
	if (kb < 1024) {
		return `${kb.toFixed(1)} KB`
	}
	const mb = kb / 1024
	if (mb < 1024) {
		return `${mb.toFixed(mb >= 100 ? 0 : 1)} MB`
	}
	return `${(mb / 1024).toFixed(2)} GB`
}

function formatCompactSpeed(bps: number): string {
	if (!Number.isFinite(bps) || bps <= 0) {
		return '0 KB/s'
	}
	const mbPerSec = bps / (1024 * 1024)
	if (mbPerSec >= 1) {
		return `${mbPerSec.toFixed(mbPerSec >= 10 ? 1 : 2)} MB/s`
	}
	return `${(bps / 1024).toFixed(0)} KB/s`
}

const selectedInstallation = computed<BedrockInstallation | null>(() => {
	if (!selectedInstallationId.value) {
		return null
	}
	return installations.value.find((item) => item.id === selectedInstallationId.value) ?? null
})

const latestReleaseVersion = computed<BedrockVersion | null>(() => pickLatestForChannel('release'))
const latestPreviewVersion = computed<BedrockVersion | null>(() => pickLatestForChannel('preview'))
const latestBetaVersion = computed<BedrockVersion | null>(() => pickLatestForChannel('beta'))
const latestConcreteVersion = computed<BedrockVersion | null>(() => latestReleaseVersion.value)

function resolveEffectiveVersion(versionUuid: string): BedrockVersion | null {
	if (versionUuid === LATEST_RELEASE_UUID) {
		return latestReleaseVersion.value
	}
	if (versionUuid === LATEST_PREVIEW_UUID) {
		return latestPreviewVersion.value
	}
	if (versionUuid === LATEST_BETA_UUID) {
		return latestBetaVersion.value
	}
	return versions.value.find((item) => item.uuid === versionUuid) ?? null
}

const activeTaskCount = computed(() => Object.keys(activeTasks.value).length)

const globalProgress = computed<BedrockGlobalProgress>(() => {
	const tasks = Object.values(activeTasks.value)
	const activeTask = tasks[0] ?? null

	if (activeTask) {
		const matchedVersion = versions.value.find((item) => item.uuid === activeTask.version_uuid)
		const versionLabel = matchedVersion
			? formatBedrockVersionDisplayName(matchedVersion)
			: activeTask.version_uuid

		if (activeTask.mode === 'resolving') {
			return {
				visible: true,
				label: `Resolving ${versionLabel}`,
				detail: 'Requesting official Windows Update package URL',
				percent: 0,
				indeterminate: true,
				cancellable: true,
				taskId: activeTask.task_id,
			}
		}

		if (activeTask.mode === 'verifying') {
			return {
				visible: true,
				label: `Verifying ${versionLabel}`,
				detail: formatCompactBytes(activeTask.downloaded_bytes),
				percent: 100,
				indeterminate: true,
				cancellable: true,
				taskId: activeTask.task_id,
			}
		}

		if (activeTask.mode === 'extracting') {
			const hasTotal = activeTask.total_entries > 0
			const percent = hasTotal
				? Math.max(0, Math.min(100, Math.round((activeTask.processed_entries / activeTask.total_entries) * 100)))
				: 0
			const detail = hasTotal
				? `${activeTask.processed_entries} / ${activeTask.total_entries} files`
				: `${activeTask.processed_entries} files`
			return {
				visible: true,
				label: `Extracting ${versionLabel}`,
				detail,
				percent,
				indeterminate: !hasTotal,
				cancellable: true,
				taskId: activeTask.task_id,
			}
		}

		const hasTotalBytes = activeTask.total_bytes !== null && activeTask.total_bytes > 0
		const percent = hasTotalBytes
			? Math.max(
					0,
					Math.min(
						100,
						Math.round((activeTask.downloaded_bytes / (activeTask.total_bytes as number)) * 100),
					),
				)
			: 0
		const detail = hasTotalBytes
			? `${formatCompactBytes(activeTask.downloaded_bytes)} / ${formatCompactBytes(activeTask.total_bytes as number)} • ${formatCompactSpeed(activeTask.speed_bps)}`
			: `${formatCompactBytes(activeTask.downloaded_bytes)} • ${formatCompactSpeed(activeTask.speed_bps)}`

		return {
			visible: true,
			label: `Downloading ${versionLabel}`,
			detail,
			percent,
			indeterminate: !hasTotalBytes,
			cancellable: true,
			taskId: activeTask.task_id,
		}
	}

	if (launchingInstallationId.value !== null) {
		const instName =
			installations.value.find((item) => item.id === launchingInstallationId.value)?.name ?? null
		const pkg = packageProgress.value
		if (pkg) {
			const percent = Number.isFinite(pkg.percent) ? Math.max(0, Math.min(100, pkg.percent)) : 0
			const indeterminate =
				percent === 0 &&
				(pkg.stage === 'registering' || pkg.stage === 'removing_old' || pkg.stage === 'launching')
			return {
				visible: true,
				label: STAGE_LABELS[pkg.stage],
				detail: instName,
				percent,
				indeterminate,
				cancellable: false,
				taskId: null,
			}
		}
		return {
			visible: true,
			label: 'Preparing launch',
			detail: instName,
			percent: 0,
			indeterminate: true,
			cancellable: false,
			taskId: null,
		}
	}

	return {
		visible: false,
		label: '',
		detail: null,
		percent: 0,
		indeterminate: false,
		cancellable: false,
		taskId: null,
	}
})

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
		onMigrationProgress: (payload) => {
			migrationProgress.value = payload
		},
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

async function refreshVersionCatalog(options?: {
	silent?: boolean
}): Promise<BedrockVersion[] | null> {
	const silent = options?.silent === true
	const generation = ++versionsGeneration
	const refreshGeneration = ++catalogRefreshGeneration
	refreshingVersions.value = true
	if (!silent) {
		error.value = null
	}
	try {
		const refreshed = await bedrockRefreshVersionCatalog()
		if (generation === versionsGeneration) {
			versions.value = refreshed
		}
		return refreshed
	} catch (err) {
		if (!silent) {
			captureError(err)
		}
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

async function cancelActiveTask(taskId: string | null): Promise<boolean> {
	if (!taskId) {
		return false
	}
	return cancelTask(taskId)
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

async function refreshPackageCacheStats(): Promise<BedrockPackageCacheStats | null> {
	const generation = ++cacheStatsGeneration
	try {
		const stats = await bedrockGetPackageCacheStats()
		if (generation === cacheStatsGeneration) {
			packageCacheStats.value = stats
		}
		return stats
	} catch (err) {
		if (generation === cacheStatsGeneration) {
			captureError(err)
		}
		return null
	}
}

async function clearPackageCache(): Promise<BedrockClearCacheResult> {
	clearingPackageCache.value = true
	error.value = null
	try {
		const result = await bedrockClearPackageCache()
		await refreshPackageCacheStats()
		return result
	} catch (err) {
		captureError(err)
		throw err
	} finally {
		clearingPackageCache.value = false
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

async function refreshAfterLaunch(): Promise<void> {
	const currentStatusGeneration = ++statusGeneration
	const currentInstallationsGeneration = ++installationsGeneration
	const currentVersionsGeneration = ++versionsGeneration
	const currentBackupsGeneration = ++backupsGeneration
	const [statusResult, installationsResult, versionsResult, backupsResult] =
		await Promise.allSettled([
			bedrockGetSystemStatus(),
			bedrockListInstallations(),
			bedrockListVersions(),
			bedrockListBackups(),
		])
	if (statusResult.status === 'fulfilled' && currentStatusGeneration === statusGeneration) {
		systemStatus.value = statusResult.value
	}
	if (
		installationsResult.status === 'fulfilled' &&
		currentInstallationsGeneration === installationsGeneration
	) {
		installations.value = installationsResult.value
		syncSelectedInstallation()
	}
	if (versionsResult.status === 'fulfilled' && currentVersionsGeneration === versionsGeneration) {
		versions.value = versionsResult.value
	}
	if (backupsResult.status === 'fulfilled' && currentBackupsGeneration === backupsGeneration) {
		backups.value = backupsResult.value
	}
}

function clearStaleActiveTasksForInstallation(installationId: string): void {
	const target = installations.value.find((item) => item.id === installationId)
	const candidates = new Set<string>()
	if (target) {
		candidates.add(target.version_uuid)
		const effective = resolveEffectiveVersion(target.version_uuid)
		if (effective) {
			candidates.add(effective.uuid)
		}
	}
	if (packageProgress.value?.installation_id === installationId) {
		candidates.add(packageProgress.value.version_uuid)
	}
	if (candidates.size === 0) {
		return
	}
	const nextTasks: Record<string, BedrockActiveTaskState> = {}
	let removed = false
	for (const [versionUuid, task] of Object.entries(activeTasks.value)) {
		if (candidates.has(versionUuid) || candidates.has(task.version_uuid)) {
			removed = true
		} else {
			nextTasks[versionUuid] = task
		}
	}
	if (removed) {
		activeTasks.value = nextTasks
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
		await refreshAfterLaunch()
		if (launchingInstallationId.value === installationId) {
			clearStaleActiveTasksForInstallation(installationId)
			packageProgress.value = null
			launchingInstallationId.value = null
		}
	}
}

async function playInstallation(
	installationId: string,
): Promise<{ result: BedrockLaunchResult | null; error: BedrockErrorPayload | string | null }> {
	if (launchingInstallationId.value !== null || importingContent.value) {
		return { result: null, error: 'Another Bedrock operation is already in progress.' }
	}
	selectedInstallationId.value = installationId
	return launchInstallation(installationId)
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

async function previewDirectoryMigration(
	kind: BedrockDirectoryKind,
	destinationDir: string | null,
): Promise<{
	plan: BedrockDirectoryMigrationPlan | null
	error: BedrockErrorPayload | string | null
}> {
	try {
		const plan = await bedrockPreviewDirectoryMigration(kind, destinationDir)
		return { plan, error: null }
	} catch (err) {
		return { plan: null, error: toErrorValue(err) }
	}
}

async function migrateDirectory(
	kind: BedrockDirectoryKind,
	destinationDir: string | null,
): Promise<{
	result: BedrockDirectoryMigrationResult | null
	error: BedrockErrorPayload | string | null
}> {
	if (migratingDirectory.value) {
		return { result: null, error: 'A directory migration is already in progress.' }
	}
	migratingDirectory.value = true
	migrationProgress.value = null
	try {
		const result = await bedrockMigrateDirectory(kind, destinationDir)
		settings.value = result.settings
		const refreshRoot = kind === 'root'
		const refreshVersions = refreshRoot || kind === 'versions'
		const refreshBackups = refreshRoot || kind === 'backups'
		const currentStatusGeneration = ++statusGeneration
		const currentInstallationsGeneration = refreshRoot
			? ++installationsGeneration
			: installationsGeneration
		const currentVersionsGeneration = refreshVersions
			? ++versionsGeneration
			: versionsGeneration
		const currentBackupsGeneration = refreshBackups ? ++backupsGeneration : backupsGeneration
		const currentCacheStatsGeneration = refreshRoot
			? ++cacheStatsGeneration
			: cacheStatsGeneration
		const [statusResult, installationsResult, versionsResult, backupsResult, cacheStatsResult] =
			await Promise.allSettled([
				bedrockGetSystemStatus(),
				refreshRoot ? bedrockListInstallations() : Promise.resolve(null),
				refreshVersions ? bedrockListVersions() : Promise.resolve(null),
				refreshBackups ? bedrockListBackups() : Promise.resolve(null),
				refreshRoot ? bedrockGetPackageCacheStats() : Promise.resolve(null),
			])
		if (statusResult.status === 'fulfilled' && currentStatusGeneration === statusGeneration) {
			systemStatus.value = statusResult.value
		}
		if (
			installationsResult.status === 'fulfilled' &&
			installationsResult.value !== null &&
			currentInstallationsGeneration === installationsGeneration
		) {
			installations.value = installationsResult.value
			syncSelectedInstallation()
		}
		if (
			versionsResult.status === 'fulfilled' &&
			versionsResult.value !== null &&
			currentVersionsGeneration === versionsGeneration
		) {
			versions.value = versionsResult.value
		}
		if (
			backupsResult.status === 'fulfilled' &&
			backupsResult.value !== null &&
			currentBackupsGeneration === backupsGeneration
		) {
			backups.value = backupsResult.value
		}
		if (
			cacheStatsResult.status === 'fulfilled' &&
			cacheStatsResult.value !== null &&
			currentCacheStatsGeneration === cacheStatsGeneration
		) {
			packageCacheStats.value = cacheStatsResult.value
		}
		return { result, error: null }
	} catch (err) {
		if (kind === 'root') {
			const currentStatusGeneration = ++statusGeneration
			const currentInstallationsGeneration = ++installationsGeneration
			const currentVersionsGeneration = ++versionsGeneration
			const currentBackupsGeneration = ++backupsGeneration
			const currentCacheStatsGeneration = ++cacheStatsGeneration
			const [
				statusResult,
				settingsResult,
				installationsResult,
				versionsResult,
				backupsResult,
				cacheStatsResult,
			] = await Promise.allSettled([
				bedrockGetSystemStatus(),
				bedrockGetSettings(),
				bedrockListInstallations(),
				bedrockListVersions(),
				bedrockListBackups(),
				bedrockGetPackageCacheStats(),
			])
			if (statusResult.status === 'fulfilled' && currentStatusGeneration === statusGeneration) {
				systemStatus.value = statusResult.value
			}
			if (settingsResult.status === 'fulfilled') {
				settings.value = settingsResult.value
			}
			if (
				installationsResult.status === 'fulfilled' &&
				currentInstallationsGeneration === installationsGeneration
			) {
				installations.value = installationsResult.value
				syncSelectedInstallation()
			}
			if (
				versionsResult.status === 'fulfilled' &&
				currentVersionsGeneration === versionsGeneration
			) {
				versions.value = versionsResult.value
			}
			if (
				backupsResult.status === 'fulfilled' &&
				currentBackupsGeneration === backupsGeneration
			) {
				backups.value = backupsResult.value
			}
			if (
				cacheStatsResult.status === 'fulfilled' &&
				currentCacheStatsGeneration === cacheStatsGeneration
			) {
				packageCacheStats.value = cacheStatsResult.value
			}
		}
		return { result: null, error: toErrorValue(err) }
	} finally {
		migrationProgress.value = null
		migratingDirectory.value = false
	}
}

async function loadAll(): Promise<void> {
	const generation = ++loadGeneration
	const currentStatusGeneration = ++statusGeneration
	const currentInstallationsGeneration = ++installationsGeneration
	const currentVersionsGeneration = ++versionsGeneration
	const currentBackupsGeneration = ++backupsGeneration
	loading.value = true
	error.value = null
	let shouldAutoRefreshCatalog = false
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
			if (currentStatusGeneration === statusGeneration) {
				systemStatus.value = statusResult.value
			}
		} else if (firstError === null) {
			firstError = statusResult.reason
		}

		if (settingsResult.status === 'fulfilled') {
			settings.value = settingsResult.value
		} else if (firstError === null) {
			firstError = settingsResult.reason
		}

		if (installationsResult.status === 'fulfilled') {
			if (currentInstallationsGeneration === installationsGeneration) {
				installations.value = installationsResult.value
			}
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

		if (!autoCatalogRefreshed.value) {
			autoCatalogRefreshed.value = true
			shouldAutoRefreshCatalog = true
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

	if (shouldAutoRefreshCatalog) {
		void refreshVersionCatalog({ silent: true })
	}
}

async function refreshSystemStatus(): Promise<BedrockSystemStatus | null> {
	const generation = ++statusGeneration
	const refreshGeneration = ++statusRefreshGeneration
	refreshingStatus.value = true
	try {
		const status = await bedrockGetSystemStatus()
		if (generation === statusGeneration) {
			systemStatus.value = status
		}
		return status
	} catch (err) {
		if (generation === statusGeneration) {
			captureError(err)
		}
		return null
	} finally {
		if (refreshGeneration === statusRefreshGeneration) {
			refreshingStatus.value = false
		}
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

async function importContent(
	installationId: string,
	filePath: string,
): Promise<{ result: BedrockImportResult | null; error: BedrockErrorPayload | string | null }> {
	if (importingContent.value || launchingInstallationId.value !== null) {
		return { result: null, error: 'Another Bedrock operation is already in progress.' }
	}
	importingContent.value = true
	importingInstallationId.value = installationId
	try {
		const result = await bedrockImportContent(installationId, filePath)
		return { result, error: null }
	} catch (err) {
		return { result: null, error: toErrorValue(err) }
	} finally {
		importingContent.value = false
		importingInstallationId.value = null
	}
}

async function pickAndImportContent(installationId: string): Promise<{
	cancelled: boolean
	result: BedrockImportResult | null
	error: BedrockErrorPayload | string | null
}> {
	if (importingContent.value || launchingInstallationId.value !== null) {
		return {
			cancelled: false,
			result: null,
			error: 'Another Bedrock operation is already in progress.',
		}
	}
	importingContent.value = true
	importingInstallationId.value = installationId
	try {
		const selected = await bedrockPickContentFile()
		if (!selected) {
			return { cancelled: true, result: null, error: null }
		}
		const result = await bedrockImportContent(installationId, selected)
		return { cancelled: false, result, error: null }
	} catch (err) {
		return { cancelled: false, result: null, error: toErrorValue(err) }
	} finally {
		importingContent.value = false
		importingInstallationId.value = null
	}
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
		globalProgress,
		selectedInstallationId,
		selectedInstallation,
		latestReleaseVersion,
		latestPreviewVersion,
		latestBetaVersion,
		latestConcreteVersion,
		resolveEffectiveVersion,
		loading,
		loadingBackups,
		creatingBackup,
		restoringBackupId,
		launchingInstallationId,
		importingContent,
		importingInstallationId,
		packageProgress,
		migrationProgress,
		migratingDirectory,
		lastLaunchResult,
		refreshingStatus,
		refreshingVersions,
		autoCatalogRefreshed,
		removingVersionUuids,
		isRemovingVersion,
		packageCacheStats,
		clearingPackageCache,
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
		cancelActiveTask,
		removeVersionFiles,
		refreshPackageCacheStats,
		clearPackageCache,
		launchInstallation,
		playInstallation,
		createBackup,
		restoreBackup,
		openDataFolder,
		importContent,
		pickAndImportContent,
		previewDirectoryMigration,
		migrateDirectory,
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
