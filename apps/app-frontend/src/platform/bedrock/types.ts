export type BedrockChannel = 'release' | 'beta' | 'preview'
export type BedrockPackageFormat = 'uwp_appx' | 'gdk_msixvc'
export type BedrockVersionStatus = 'remote' | 'downloading' | 'extracting' | 'installed' | 'failed'
export type BedrockTaskStatus = 'completed' | 'cancelled' | 'failed'
export type BedrockPackageStage =
	| 'downloading'
	| 'extracting'
	| 'backing_up'
	| 'removing_old'
	| 'registering'
	| 'syncing_data'
	| 'launching'
	| 'running'
export type BedrockDownloadPhase = 'resolving' | 'downloading' | 'verifying'

export type BedrockErrorCode =
	| 'DEV_MODE_DISABLED'
	| 'GAME_ALREADY_RUNNING'
	| 'UWP_PACKAGE_CONFLICT'
	| 'STORE_LICENSE_OR_DEPENDENCY_MISSING'
	| 'INVALID_PATH_OR_TRAVERSAL'
	| 'INSUFFICIENT_DISK_SPACE'
	| 'NETWORK_ERROR'
	| 'DOWNLOAD_CANCELLED'
	| 'ZIP_SLIP_DETECTED'
	| 'DB_ERROR'
	| 'WINRT_ERROR'
	| 'IO_LOCKED'
	| 'UNSUPPORTED_PLATFORM'
	| 'GDK_FORMAT_PENDING'
	| 'VERSION_NOT_INSTALLED'
	| 'DATA_DIR_MISSING'
	| 'NOT_FOUND'
	| 'ALREADY_EXISTS'

export interface BedrockErrorPayload {
	code: BedrockErrorCode
	message: string
	recoverable: boolean
	action_hint?: string | null
}

export interface BedrockSystemStatus {
	windows_version: string
	windows_build: number
	developer_mode_enabled: boolean
	uwp_package_installed: boolean
	preview_package_installed?: boolean
	gaming_services_installed?: boolean
	installed_package_version: string | null
	installed_display_version?: string | null
	installed_package_full_name: string | null
	installed_package_format?: BedrockPackageFormat | null
	uwp_query_warning?: string | null
	bedrock_running: boolean
	data_root_path: string
	default_data_root_path?: string
	is_custom_data_root?: boolean
	default_versions_dir?: string
	default_backups_dir?: string
	versions_dir_path?: string
	backups_dir_path?: string
	free_disk_bytes: number
	total_ram_bytes: number
}

export interface BedrockSettings {
	auto_backup_before_switch: boolean
	hide_on_launch: boolean
	keep_backups_limit: number
	max_concurrent_downloads: number
	download_buffer_bytes: number
	keep_downloaded_packages: boolean
	custom_versions_dir: string | null
	custom_backups_dir: string | null
	default_installation_id: string | null
}

export interface BedrockSettingsPatch {
	auto_backup_before_switch?: boolean
	hide_on_launch?: boolean
	keep_backups_limit?: number
	max_concurrent_downloads?: number
	download_buffer_bytes?: number
	keep_downloaded_packages?: boolean
	custom_versions_dir?: string | null
	custom_backups_dir?: string | null
	default_installation_id?: string | null
}

export type BedrockDirectoryKind = 'root' | 'versions' | 'backups'

export type BedrockMigrationStage =
	| 'scanning'
	| 'copying'
	| 'verifying'
	| 'updating_db'
	| 'cleaning_up'
	| 'completed'

export interface BedrockDirectoryMigrationPlan {
	kind: BedrockDirectoryKind
	source_dir: string
	target_dir: string
	is_reset_to_default: boolean
	same_directory: boolean
	file_count: number
	total_bytes: number
	free_disk_bytes: number
	has_sufficient_space: boolean
	bedrock_running: boolean
	has_active_tasks: boolean
}

export interface BedrockDirectoryMigrationProgressEvent {
	kind: BedrockDirectoryKind
	stage: BedrockMigrationStage
	processed_files: number
	total_files: number
	copied_bytes: number
	total_bytes: number
	percent: number
	current_file: string | null
}

export interface BedrockDirectoryMigrationResult {
	kind: BedrockDirectoryKind
	old_dir: string
	new_dir: string
	moved_files: number
	moved_bytes: number
	settings: BedrockSettings
	cleanup_warning: string | null
}

export interface BedrockPackageCacheStats {
	file_count: number
	total_bytes: number
}

export interface BedrockClearCacheResult {
	removed_files: number
	freed_bytes: number
}

export type BedrockContentKind =
	| 'world'
	| 'resource_pack'
	| 'behavior_pack'
	| 'skin_pack'
	| 'world_template'

export interface BedrockImportedItem {
	kind: BedrockContentKind
	name: string
	destination_path: string
	file_count: number
	total_bytes: number
}

export interface BedrockImportResult {
	installation_id: string
	imported: BedrockImportedItem[]
}

export interface BedrockVersion {
	uuid: string
	version_name: string
	update_id: string
	revision_number: number
	channel: BedrockChannel
	package_format: BedrockPackageFormat
	status: BedrockVersionStatus
	install_dir: string | null
	package_size_bytes: number | null
	package_full_name?: string | null
	architecture?: string
	installed_at: string | null
	updated_at: string
}

export interface BedrockInstallation {
	id: string
	name: string
	version_uuid: string
	icon: string | null
	directory_name: string
	last_played_at: string | null
	created_at: string
	updated_at: string
}

export interface CreateInstallationInput {
	name: string
	version_uuid: string
	icon?: string | null
	directory_name?: string | null
}

export interface UpdateInstallationInput {
	id: string
	name?: string
	version_uuid?: string
	icon?: string | null
}

export interface BedrockTaskHandle {
	task_id: string
	version_uuid: string
}

export interface BedrockBackup {
	id: string
	installation_id: string | null
	label: string
	archive_path: string
	size_bytes: number
	created_at: string
}

export interface BedrockLaunchResult {
	installation_id: string
	version_uuid: string
	package_full_name: string
	launched: boolean
	backup_id: string | null
}

export interface BedrockDownloadProgressEvent {
	task_id: string
	version_uuid: string
	downloaded_bytes: number
	total_bytes: number | null
	speed_bps: number
	phase: BedrockDownloadPhase
}

export interface BedrockExtractProgressEvent {
	task_id: string
	version_uuid: string
	processed_entries: number
	total_entries: number
	extracted_bytes: number
}

export interface BedrockPackageProgressEvent {
	installation_id: string
	version_uuid: string
	stage: BedrockPackageStage
	percent: number
}

export interface BedrockTaskFinishedEvent {
	task_id: string
	status: BedrockTaskStatus
	error: BedrockErrorPayload | null
}

export interface BedrockActiveTaskState {
	task_id: string
	version_uuid: string
	mode: BedrockDownloadPhase | 'extracting'
	downloaded_bytes: number
	total_bytes: number | null
	speed_bps: number
	processed_entries: number
	total_entries: number
	extracted_bytes: number
}

export interface BedrockGlobalProgress {
	visible: boolean
	label: string
	detail: string | null
	percent: number
	indeterminate: boolean
	cancellable: boolean
	taskId: string | null
}

export function formatBedrockVersionDisplayName(
	version: Pick<BedrockVersion, 'uuid' | 'version_name' | 'channel' | 'package_format'>,
): string {
	if (version.uuid === 'latest-release') {
		return 'Latest Release'
	}
	if (version.uuid === 'latest-preview') {
		return 'Latest Preview'
	}
	if (version.uuid === 'latest-beta') {
		return 'Latest Beta'
	}
	return version.version_name
}

export function isBedrockErrorPayload(err: unknown): err is BedrockErrorPayload {
	if (typeof err !== 'object' || err === null) {
		return false
	}
	const candidate = err as Record<string, unknown>
	return (
		typeof candidate.code === 'string' &&
		typeof candidate.message === 'string' &&
		typeof candidate.recoverable === 'boolean'
	)
}

export function formatBedrockImportSummary(
	result: BedrockImportResult,
	installationName: string,
): string {
	const count = result.imported.length
	if (count === 0) {
		return `Imported into ${installationName}.`
	}
	if (count === 1) {
		const item = result.imported[0]
		return `Imported ${item.name} into ${installationName} → ${item.destination_path}`
	}
	const names = result.imported.map((entry) => entry.name).join(', ')
	const parentDirs = Array.from(
		new Set(
			result.imported.map((entry) => {
				const lastSep = Math.max(
					entry.destination_path.lastIndexOf('\\'),
					entry.destination_path.lastIndexOf('/'),
				)
				return lastSep > 0
					? entry.destination_path.slice(0, lastSep)
					: entry.destination_path
			}),
		),
	).join(', ')
	return `Imported ${count} items into ${installationName}: ${names} (${parentDirs})`
}

export function formatBedrockError(err: unknown): string {
	if (isBedrockErrorPayload(err)) {
		return err.action_hint ? `${err.message} (${err.action_hint})` : err.message
	}
	if (err instanceof Error && err.message) {
		return err.message
	}
	if (typeof err === 'string' && err.trim().length > 0) {
		return err
	}
	return 'An unexpected Bedrock error occurred.'
}
