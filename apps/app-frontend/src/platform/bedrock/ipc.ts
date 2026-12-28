import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open as openDialog } from '@tauri-apps/plugin-dialog'

import type {
	BedrockBackup,
	BedrockClearCacheResult,
	BedrockDirectoryKind,
	BedrockDirectoryMigrationPlan,
	BedrockDirectoryMigrationProgressEvent,
	BedrockDirectoryMigrationResult,
	BedrockDownloadProgressEvent,
	BedrockExtractProgressEvent,
	BedrockImportResult,
	BedrockInstallation,
	BedrockLaunchResult,
	BedrockPackageCacheStats,
	BedrockPackageProgressEvent,
	BedrockSettings,
	BedrockSettingsPatch,
	BedrockSystemStatus,
	BedrockTaskFinishedEvent,
	BedrockTaskHandle,
	BedrockVersion,
	CreateInstallationInput,
	UpdateInstallationInput,
} from './types'

export interface BedrockTaskEventHandlers {
	onDownloadProgress: (payload: BedrockDownloadProgressEvent) => void
	onExtractProgress: (payload: BedrockExtractProgressEvent) => void
	onPackageProgress?: (payload: BedrockPackageProgressEvent) => void
	onMigrationProgress?: (payload: BedrockDirectoryMigrationProgressEvent) => void
	onTaskFinished: (payload: BedrockTaskFinishedEvent) => void
}

export function bedrockGetSystemStatus(): Promise<BedrockSystemStatus> {
	return invoke<BedrockSystemStatus>('bedrock_get_system_status')
}

export function bedrockOpenDeveloperSettings(): Promise<void> {
	return invoke<void>('bedrock_open_developer_settings')
}

export function bedrockGetSettings(): Promise<BedrockSettings> {
	return invoke<BedrockSettings>('bedrock_get_settings')
}

export function bedrockUpdateSettings(patch: BedrockSettingsPatch): Promise<BedrockSettings> {
	return invoke<BedrockSettings>('bedrock_update_settings', { patch })
}

export function bedrockListInstallations(): Promise<BedrockInstallation[]> {
	return invoke<BedrockInstallation[]>('bedrock_list_installations')
}

export function bedrockCreateInstallation(
	input: CreateInstallationInput,
): Promise<BedrockInstallation> {
	return invoke<BedrockInstallation>('bedrock_create_installation', { input })
}

export function bedrockUpdateInstallation(
	input: UpdateInstallationInput,
): Promise<BedrockInstallation> {
	return invoke<BedrockInstallation>('bedrock_update_installation', { input })
}

export function bedrockDeleteInstallation(id: string, deleteData: boolean): Promise<void> {
	return invoke<void>('bedrock_delete_installation', { id, deleteData })
}

export function bedrockRefreshVersionCatalog(): Promise<BedrockVersion[]> {
	return invoke<BedrockVersion[]>('bedrock_refresh_version_catalog')
}

export function bedrockListVersions(
	query?: string | null,
	installedOnly?: boolean | null,
): Promise<BedrockVersion[]> {
	return invoke<BedrockVersion[]>('bedrock_list_versions', {
		query: query ?? null,
		installedOnly: installedOnly ?? null,
	})
}

export function bedrockDownloadAndExtractVersion(uuid: string): Promise<BedrockTaskHandle> {
	return invoke<BedrockTaskHandle>('bedrock_download_and_extract_version', { uuid })
}

export function bedrockCancelTask(taskId: string): Promise<void> {
	return invoke<void>('bedrock_cancel_task', { taskId })
}

export function bedrockRemoveVersionFiles(uuid: string): Promise<void> {
	return invoke<void>('bedrock_remove_version_files', { uuid })
}

export function bedrockGetPackageCacheStats(): Promise<BedrockPackageCacheStats> {
	return invoke<BedrockPackageCacheStats>('bedrock_get_package_cache_stats')
}

export function bedrockClearPackageCache(): Promise<BedrockClearCacheResult> {
	return invoke<BedrockClearCacheResult>('bedrock_clear_package_cache')
}

export function bedrockLaunchInstallation(installationId: string): Promise<BedrockLaunchResult> {
	return invoke<BedrockLaunchResult>('bedrock_launch_installation', { installationId })
}

export function bedrockListBackups(installationId?: string | null): Promise<BedrockBackup[]> {
	return invoke<BedrockBackup[]>('bedrock_list_backups', {
		installationId: installationId ?? null,
	})
}

export function bedrockCreateComMojangBackup(
	installationId: string | null,
	label: string,
): Promise<BedrockBackup> {
	return invoke<BedrockBackup>('bedrock_create_com_mojang_backup', { installationId, label })
}

export function bedrockRestoreComMojangBackup(backupId: string): Promise<void> {
	return invoke<void>('bedrock_restore_com_mojang_backup', { backupId })
}

export function bedrockOpenDataFolder(target: string): Promise<void> {
	return invoke<void>('bedrock_open_data_folder', { target })
}

export function bedrockPreviewDirectoryMigration(
	kind: BedrockDirectoryKind,
	destinationDir: string | null,
): Promise<BedrockDirectoryMigrationPlan> {
	return invoke<BedrockDirectoryMigrationPlan>('bedrock_preview_directory_migration', {
		kind,
		destinationDir,
	})
}

export function bedrockMigrateDirectory(
	kind: BedrockDirectoryKind,
	destinationDir: string | null,
): Promise<BedrockDirectoryMigrationResult> {
	return invoke<BedrockDirectoryMigrationResult>('bedrock_migrate_directory', {
		kind,
		destinationDir,
	})
}

export function bedrockImportContent(
	installationId: string,
	filePath: string,
): Promise<BedrockImportResult> {
	return invoke<BedrockImportResult>('bedrock_import_content', {
		installationId,
		filePath,
	})
}

export async function bedrockPickContentFile(): Promise<string | null> {
	const selected = await openDialog({
		directory: false,
		multiple: false,
		filters: [
			{
				name: 'Minecraft Bedrock Content',
				extensions: ['mcworld', 'mcpack', 'mcaddon', 'mctemplate'],
			},
		],
	})
	if (typeof selected === 'string') {
		return selected
	}
	if (Array.isArray(selected)) {
		return typeof selected[0] === 'string' ? selected[0] : null
	}
	return null
}

export async function bedrockPickDirectory(defaultPath?: string | null): Promise<string | null> {
	const selected = await openDialog({
		directory: true,
		multiple: false,
		defaultPath: defaultPath ?? undefined,
	})
	if (typeof selected === 'string') {
		return selected
	}
	if (Array.isArray(selected)) {
		return typeof selected[0] === 'string' ? selected[0] : null
	}
	return null
}

export async function bedrockSubscribeTaskEvents(
	handlers: BedrockTaskEventHandlers,
): Promise<() => void> {
	const unlisteners: UnlistenFn[] = []
	try {
		unlisteners.push(
			await listen<BedrockDownloadProgressEvent>('bedrock://download-progress', (event) => {
				handlers.onDownloadProgress(event.payload)
			}),
		)
		unlisteners.push(
			await listen<BedrockExtractProgressEvent>('bedrock://extract-progress', (event) => {
				handlers.onExtractProgress(event.payload)
			}),
		)
		if (handlers.onPackageProgress) {
			const onPackageProgress = handlers.onPackageProgress
			unlisteners.push(
				await listen<BedrockPackageProgressEvent>('bedrock://package-progress', (event) => {
					onPackageProgress(event.payload)
				}),
			)
		}
		if (handlers.onMigrationProgress) {
			const onMigrationProgress = handlers.onMigrationProgress
			unlisteners.push(
				await listen<BedrockDirectoryMigrationProgressEvent>(
					'bedrock://migration-progress',
					(event) => {
						onMigrationProgress(event.payload)
					},
				),
			)
		}
		unlisteners.push(
			await listen<BedrockTaskFinishedEvent>('bedrock://task-finished', (event) => {
				handlers.onTaskFinished(event.payload)
			}),
		)
		return () => {
			for (const unlisten of unlisteners) {
				unlisten()
			}
		}
	} catch (err) {
		for (const unlisten of unlisteners) {
			unlisten()
		}
		throw err
	}
}
