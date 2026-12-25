<script setup lang="ts">
import {
	ArchiveIcon,
	CheckCircleIcon,
	CpuIcon,
	DatabaseIcon,
	ExternalIcon,
	FolderArchiveIcon,
	FolderIcon,
	FolderOpenIcon,
	MemoryStickIcon,
	MonitorIcon,
	PackageIcon,
	RefreshCwIcon,
	RotateCounterClockwiseIcon,
	SaveIcon,
	ShieldAlertIcon,
	ShieldCheckIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useRoute } from 'vue-router'

import { bedrockPickDirectory } from '@/platform/bedrock/ipc'
import {
	type BedrockBackup,
	type BedrockErrorPayload,
	formatBedrockError,
	isBedrockErrorPayload,
} from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

const store = useBedrockStore()
const route = useRoute()

const activeTab = computed<'general' | 'backups' | 'system'>(() => {
	const tab = route.query.tab
	if (tab === 'backups' || tab === 'system') {
		return tab
	}
	return 'general'
})

const status = computed(() => store.systemStatus.value)

const form = reactive({
	auto_backup_before_switch: true,
	keep_backups_limit: 5,
	max_concurrent_downloads: 2,
	download_buffer_bytes: 131072,
	keep_downloaded_packages: false,
	custom_versions_dir: '',
})

const validationError = ref<string | null>(null)
const savedNotice = ref(false)
const pickingVersionsDir = ref(false)

const backupLabel = ref('')
const backupScope = ref('')
const backupValidationError = ref<string | null>(null)
const backupActionError = ref<BedrockErrorPayload | string | null>(null)
const backupSuccessMessage = ref<string | null>(null)

const restoreTarget = ref<BedrockBackup | null>(null)
const restoreError = ref<BedrockErrorPayload | string | null>(null)

const isRestoring = computed(() => store.restoringBackupId.value !== null)

watch(
	() => store.installations.value,
	(list) => {
		if (backupScope.value && !list.some((item) => item.id === backupScope.value)) {
			backupScope.value = ''
		}
	},
)

function formatBytes(bytes: number): string {
	if (!Number.isFinite(bytes) || bytes < 0) {
		return 'Unknown'
	}
	if (bytes < 1024) {
		return `${bytes} B`
	}
	if (bytes < 1024 ** 2) {
		return `${(bytes / 1024).toFixed(1)} KB`
	}
	if (bytes < 1024 ** 3) {
		return `${(bytes / 1024 ** 2).toFixed(1)} MB`
	}
	return `${(bytes / 1024 ** 3).toFixed(2)} GB`
}

function formatBytesToGb(bytes: number): string {
	if (!Number.isFinite(bytes) || bytes <= 0) {
		return 'Unavailable'
	}
	return `${(bytes / 1024 ** 3).toFixed(1)} GB`
}

function formatTimestamp(value: string): string {
	const date = new Date(value)
	if (Number.isNaN(date.getTime())) {
		return value
	}
	return date.toLocaleString()
}

function resolveInstallationName(installationId: string | null): string {
	if (!installationId) {
		return 'Live com.mojang'
	}
	return (
		store.installations.value.find((item) => item.id === installationId)?.name ??
		'(Deleted installation)'
	)
}

function getErrorCode(value: BedrockErrorPayload | string | null): string | null {
	return isBedrockErrorPayload(value) ? value.code : null
}

function getErrorMessage(value: BedrockErrorPayload | string | null): string | null {
	if (!value) {
		return null
	}
	return isBedrockErrorPayload(value) ? value.message : formatBedrockError(value)
}

function getErrorHint(value: BedrockErrorPayload | string | null): string | null {
	return isBedrockErrorPayload(value) ? (value.action_hint ?? null) : null
}

async function handleCreateBackup() {
	if (store.creatingBackup.value) {
		return
	}
	backupValidationError.value = null
	backupActionError.value = null
	backupSuccessMessage.value = null

	const label = backupLabel.value.trim()
	if (!label) {
		backupValidationError.value = 'Backup label is required.'
		return
	}

	const installationId = backupScope.value.length > 0 ? backupScope.value : null
	const outcome = await store.createBackup(installationId, label)
	if (outcome.backup) {
		backupLabel.value = ''
		backupSuccessMessage.value = `Backup "${outcome.backup.label}" created.`
	} else {
		backupActionError.value = outcome.error ?? 'Failed to create backup.'
	}
}

function openRestoreModal(backup: BedrockBackup) {
	restoreTarget.value = backup
	restoreError.value = null
}

function closeRestoreModal() {
	if (isRestoring.value) {
		return
	}
	restoreTarget.value = null
	restoreError.value = null
}

async function confirmRestore() {
	const target = restoreTarget.value
	if (!target || isRestoring.value) {
		return
	}
	restoreError.value = null
	backupActionError.value = null
	backupSuccessMessage.value = null
	const outcome = await store.restoreBackup(target.id)
	if (outcome.restored) {
		const restoredLabel = target.label
		restoreTarget.value = null
		backupSuccessMessage.value = `Restored "${restoredLabel}".`
	} else {
		restoreError.value = outcome.error ?? 'Failed to restore backup.'
	}
}

function handleEscapeKey(event: KeyboardEvent) {
	if (event.key === 'Escape' && restoreTarget.value) {
		closeRestoreModal()
	}
}

function syncFromStore() {
	const current = store.settings.value
	if (!current) {
		return
	}
	form.auto_backup_before_switch = current.auto_backup_before_switch
	form.keep_backups_limit = current.keep_backups_limit
	form.max_concurrent_downloads = current.max_concurrent_downloads
	form.download_buffer_bytes = current.download_buffer_bytes
	form.keep_downloaded_packages = current.keep_downloaded_packages
	form.custom_versions_dir = current.custom_versions_dir ?? ''
}

function matchesSettings(target: {
	auto_backup_before_switch: boolean
	keep_backups_limit: number
	max_concurrent_downloads: number
	download_buffer_bytes: number
	keep_downloaded_packages: boolean
	custom_versions_dir: string | null
}): boolean {
	const trimmedDir = form.custom_versions_dir.trim()
	const normalizedDir = trimmedDir.length > 0 ? trimmedDir : null
	return (
		form.auto_backup_before_switch === target.auto_backup_before_switch &&
		Number(form.keep_backups_limit) === target.keep_backups_limit &&
		Number(form.max_concurrent_downloads) === target.max_concurrent_downloads &&
		Number(form.download_buffer_bytes) === target.download_buffer_bytes &&
		form.keep_downloaded_packages === target.keep_downloaded_packages &&
		normalizedDir === target.custom_versions_dir
	)
}

watch(
	() => store.settings.value,
	(next, prev) => {
		if (!next) {
			return
		}
		if (!prev || matchesSettings(prev)) {
			syncFromStore()
		}
	},
	{ immediate: true },
)

const isDirty = computed(() => {
	const current = store.settings.value
	if (!current) {
		return false
	}
	return !matchesSettings(current)
})

function resetForm() {
	syncFromStore()
	validationError.value = null
	savedNotice.value = false
}

async function handleBrowseVersionsDir() {
	if (pickingVersionsDir.value) {
		return
	}
	pickingVersionsDir.value = true
	validationError.value = null
	try {
		const selected = await bedrockPickDirectory(form.custom_versions_dir.trim() || null)
		if (selected) {
			form.custom_versions_dir = selected
			savedNotice.value = false
		}
	} catch (err) {
		validationError.value = formatBedrockError(err)
	} finally {
		pickingVersionsDir.value = false
	}
}

async function handleSave() {
	if (!store.settings.value || store.savingSettings.value) {
		return
	}
	savedNotice.value = false
	validationError.value = null

	const backupsLimit = Number(form.keep_backups_limit)
	if (!Number.isInteger(backupsLimit) || backupsLimit < 1 || backupsLimit > 50) {
		validationError.value = 'Keep backups limit must be a whole number between 1 and 50.'
		return
	}

	const maxDownloads = Number(form.max_concurrent_downloads)
	if (!Number.isInteger(maxDownloads) || maxDownloads < 1 || maxDownloads > 2) {
		validationError.value = 'Max concurrent downloads must be 1 or 2.'
		return
	}

	const bufferBytes = Number(form.download_buffer_bytes)
	if (![65536, 131072, 262144].includes(bufferBytes)) {
		validationError.value = 'Download buffer size must be 64 KB, 128 KB, or 256 KB.'
		return
	}

	const customDir = form.custom_versions_dir.trim()
	const updated = await store.saveSettings({
		auto_backup_before_switch: form.auto_backup_before_switch,
		keep_backups_limit: backupsLimit,
		max_concurrent_downloads: maxDownloads,
		download_buffer_bytes: bufferBytes,
		keep_downloaded_packages: form.keep_downloaded_packages,
		custom_versions_dir: customDir.length > 0 ? customDir : null,
	})

	if (updated) {
		savedNotice.value = true
	}
}

onMounted(() => {
	window.addEventListener('keydown', handleEscapeKey)
})

onUnmounted(() => {
	window.removeEventListener('keydown', handleEscapeKey)
})
</script>

<template>
	<div class="settings-page">
		<template v-if="activeTab === 'general'">
			<div class="tab-header">
				<div class="title-row">
					<h2 class="tab-title">General</h2>
					<span v-if="isDirty" class="bedrock-badge bedrock-badge-amber">Unsaved</span>
				</div>

				<div class="header-actions">
					<button
						type="button"
						class="bedrock-btn"
						:disabled="!isDirty || store.savingSettings.value"
						@click="resetForm"
					>
						<RotateCounterClockwiseIcon class="btn-icon" aria-hidden="true" />
						<span>Reset</span>
					</button>
					<button
						type="button"
						class="bedrock-btn bedrock-btn-primary"
						:disabled="!store.settings.value || store.savingSettings.value || !isDirty"
						@click="handleSave"
					>
						<SaveIcon class="btn-icon" aria-hidden="true" />
						<span>{{ store.savingSettings.value ? 'Saving...' : 'Save' }}</span>
					</button>
				</div>
			</div>

			<div v-if="savedNotice && !isDirty" class="status-banner status-amber" role="status">
				<CheckCircleIcon class="status-icon icon-amber" aria-hidden="true" />
				<span>Settings saved.</span>
			</div>

			<div v-if="validationError" class="status-banner status-error" role="alert">
				<TriangleAlertIcon class="status-icon icon-danger" aria-hidden="true" />
				<span>{{ validationError }}</span>
			</div>

			<div v-if="!store.settings.value" class="bedrock-card empty-state">
				<span>
					{{ store.loading.value ? 'Loading settings...' : 'Settings unavailable.' }}
				</span>
			</div>

			<form v-else class="settings-stack" @submit.prevent="handleSave">
				<section class="bedrock-card settings-card">
					<div class="field-group">
						<label for="setting-custom-dir" class="field-label">Custom versions directory</label>
						<div class="input-with-action">
							<input
								id="setting-custom-dir"
								v-model="form.custom_versions_dir"
								type="text"
								class="bedrock-input mono-input"
								placeholder="Default versions folder"
							/>
							<button
								type="button"
								class="bedrock-btn"
								:disabled="pickingVersionsDir || store.savingSettings.value"
								@click="handleBrowseVersionsDir"
							>
								<FolderOpenIcon class="btn-icon" aria-hidden="true" />
								<span>{{ pickingVersionsDir ? 'Opening...' : 'Browse...' }}</span>
							</button>
						</div>
					</div>

					<div class="toggle-row" @click="form.keep_downloaded_packages = !form.keep_downloaded_packages">
						<strong class="toggle-title">Keep downloaded packages</strong>
						<button
							type="button"
							role="switch"
							:aria-checked="form.keep_downloaded_packages"
							aria-label="Keep downloaded packages"
							class="bedrock-switch"
							:class="{ 'is-checked': form.keep_downloaded_packages }"
							@click.stop="form.keep_downloaded_packages = !form.keep_downloaded_packages"
						>
							<span class="bedrock-switch-thumb" aria-hidden="true"></span>
						</button>
					</div>

					<div class="toggle-row" @click="form.auto_backup_before_switch = !form.auto_backup_before_switch">
						<strong class="toggle-title">Auto-backup before switching versions</strong>
						<button
							type="button"
							role="switch"
							:aria-checked="form.auto_backup_before_switch"
							aria-label="Auto-backup before switching versions"
							class="bedrock-switch"
							:class="{ 'is-checked': form.auto_backup_before_switch }"
							@click.stop="form.auto_backup_before_switch = !form.auto_backup_before_switch"
						>
							<span class="bedrock-switch-thumb" aria-hidden="true"></span>
						</button>
					</div>

					<div class="field-grid">
						<div class="field-group">
							<label for="setting-concurrency" class="field-label">Max concurrent downloads</label>
							<input
								id="setting-concurrency"
								v-model.number="form.max_concurrent_downloads"
								type="number"
								min="1"
								max="2"
								step="1"
								class="bedrock-input"
							/>
						</div>

						<div class="field-group">
							<label for="setting-keep-backups" class="field-label">Keep backups limit</label>
							<input
								id="setting-keep-backups"
								v-model.number="form.keep_backups_limit"
								type="number"
								min="1"
								max="50"
								step="1"
								class="bedrock-input"
							/>
						</div>

						<div class="field-group">
							<label for="setting-buffer-bytes" class="field-label">Download buffer size</label>
							<select
								id="setting-buffer-bytes"
								v-model.number="form.download_buffer_bytes"
								class="bedrock-select"
							>
								<option :value="65536">64 KB</option>
								<option :value="131072">128 KB</option>
								<option :value="262144">256 KB</option>
							</select>
						</div>
					</div>
				</section>
			</form>
		</template>

		<template v-else-if="activeTab === 'backups'">
			<div class="tab-header">
				<div class="title-row">
					<h2 class="tab-title">Backups &amp; Data</h2>
					<span class="bedrock-badge">{{ store.backups.value.length }}</span>
				</div>

				<div class="header-actions">
					<button
						type="button"
						class="bedrock-btn"
						:disabled="store.loadingBackups.value"
						@click="store.loadBackups()"
					>
						<RefreshCwIcon
							class="btn-icon"
							:class="{ 'bedrock-spin': store.loadingBackups.value }"
							aria-hidden="true"
						/>
						<span>Refresh</span>
					</button>
				</div>
			</div>

			<section class="bedrock-card settings-card">
				<div class="quick-open-row">
					<button type="button" class="bedrock-btn" @click="store.openDataFolder('root')">
						<FolderOpenIcon class="btn-icon" aria-hidden="true" />
						<span>Open Root</span>
					</button>
					<button type="button" class="bedrock-btn" @click="store.openDataFolder('com_mojang')">
						<FolderOpenIcon class="btn-icon" aria-hidden="true" />
						<span>Open com.mojang</span>
					</button>
					<button type="button" class="bedrock-btn" @click="store.openDataFolder('backups')">
						<FolderOpenIcon class="btn-icon" aria-hidden="true" />
						<span>Open Backups</span>
					</button>
				</div>

				<form class="backup-form" @submit.prevent="handleCreateBackup">
					<div class="field-group backup-grow">
						<label for="backup-label-input" class="field-label">Backup Label</label>
						<input
							id="backup-label-input"
							v-model="backupLabel"
							type="text"
							maxlength="120"
							class="bedrock-input"
							placeholder="Manual backup"
							:disabled="store.creatingBackup.value"
						/>
					</div>

					<div class="field-group backup-scope">
						<label for="backup-scope-select" class="field-label">Source Scope</label>
						<select
							id="backup-scope-select"
							v-model="backupScope"
							class="bedrock-select"
							:disabled="store.creatingBackup.value"
						>
							<option value="">Live com.mojang</option>
							<option
								v-for="item in store.installations.value"
								:key="item.id"
								:value="item.id"
							>
								{{ item.name }}
							</option>
						</select>
					</div>

					<button
						type="submit"
						class="bedrock-btn bedrock-btn-primary backup-submit"
						:disabled="store.creatingBackup.value"
					>
						<RefreshCwIcon
							v-if="store.creatingBackup.value"
							class="btn-icon bedrock-spin"
							aria-hidden="true"
						/>
						<ArchiveIcon v-else class="btn-icon" aria-hidden="true" />
						<span>{{ store.creatingBackup.value ? 'Creating...' : 'Create Backup' }}</span>
					</button>
				</form>

				<div v-if="backupValidationError" class="status-banner status-error" role="alert">
					<TriangleAlertIcon class="status-icon icon-danger" aria-hidden="true" />
					<span>{{ backupValidationError }}</span>
				</div>

				<div v-if="backupActionError" class="status-banner status-error" role="alert">
					<TriangleAlertIcon class="status-icon icon-danger" aria-hidden="true" />
					<div class="inline-error-copy">
						<strong v-if="getErrorCode(backupActionError)">{{ getErrorCode(backupActionError) }}</strong>
						<span>{{ getErrorMessage(backupActionError) }}</span>
						<span v-if="getErrorHint(backupActionError)" class="inline-error-hint">
							{{ getErrorHint(backupActionError) }}
						</span>
					</div>
				</div>

				<div v-if="backupSuccessMessage" class="status-banner status-amber" role="status">
					<CheckCircleIcon class="status-icon icon-amber" aria-hidden="true" />
					<span class="status-message-flex">{{ backupSuccessMessage }}</span>
					<button
						type="button"
						class="inline-dismiss"
						aria-label="Dismiss backup notice"
						@click="backupSuccessMessage = null"
					>
						<XIcon class="btn-icon" aria-hidden="true" />
					</button>
				</div>

				<div
					v-if="store.loadingBackups.value && store.backups.value.length === 0"
					class="backup-empty"
				>
					<span>Loading backups...</span>
				</div>

				<div v-else-if="store.backups.value.length === 0" class="backup-empty">
					<FolderArchiveIcon class="backup-empty-icon" aria-hidden="true" />
					<strong>No saved backups yet</strong>
				</div>

				<div v-else class="backups-list">
					<article v-for="backup in store.backups.value" :key="backup.id" class="backup-row">
						<div class="backup-row-main">
							<div class="backup-row-title">
								<strong class="backup-name">{{ backup.label }}</strong>
								<span class="bedrock-badge">{{ formatBytes(backup.size_bytes) }}</span>
							</div>
							<div class="backup-row-meta">
								<span>{{ resolveInstallationName(backup.installation_id) }}</span>
								<span class="meta-sep" aria-hidden="true">&middot;</span>
								<span>{{ formatTimestamp(backup.created_at) }}</span>
							</div>
						</div>
						<button
							type="button"
							class="bedrock-btn"
							:disabled="isRestoring"
							@click="openRestoreModal(backup)"
						>
							<RotateCounterClockwiseIcon class="btn-icon" aria-hidden="true" />
							<span>Restore</span>
						</button>
					</article>
				</div>
			</section>
		</template>

		<template v-else>
			<div class="tab-header">
				<h2 class="tab-title">System</h2>

				<div class="header-actions">
					<button
						type="button"
						class="bedrock-btn"
						:disabled="store.refreshingStatus.value || store.loading.value"
						@click="store.refreshSystemStatus()"
					>
						<RefreshCwIcon
							class="btn-icon"
							:class="{ 'bedrock-spin': store.refreshingStatus.value || store.loading.value }"
							aria-hidden="true"
						/>
						<span>Refresh</span>
					</button>
				</div>
			</div>

			<div v-if="store.loading.value && !status" class="bedrock-card empty-state">
				<span>Loading system status...</span>
			</div>

			<div v-else-if="!status" class="bedrock-card empty-state">
				<span>System status unavailable.</span>
			</div>

			<template v-else>
				<section class="diagnostics-grid">
					<div class="bedrock-card metric-tile">
						<div class="metric-head">
							<MonitorIcon class="metric-icon" aria-hidden="true" />
							<span class="metric-label">Windows</span>
						</div>
						<strong class="metric-value">{{ status.windows_version }}</strong>
					</div>

					<div class="bedrock-card metric-tile">
						<div class="metric-head">
							<ShieldCheckIcon
								v-if="status.developer_mode_enabled"
								class="metric-icon icon-amber"
								aria-hidden="true"
							/>
							<ShieldAlertIcon v-else class="metric-icon icon-amber" aria-hidden="true" />
							<span class="metric-label">Developer Mode</span>
						</div>
						<span
							class="bedrock-badge metric-badge"
							:class="status.developer_mode_enabled ? 'bedrock-badge-amber' : ''"
						>
							{{ status.developer_mode_enabled ? 'Enabled' : 'Disabled' }}
						</span>
						<button
							v-if="!status.developer_mode_enabled"
							type="button"
							class="bedrock-btn bedrock-btn-warning metric-action"
							@click="store.openDeveloperSettings()"
						>
							<ExternalIcon class="btn-icon" aria-hidden="true" />
							<span>Open Settings</span>
						</button>
					</div>

					<div class="bedrock-card metric-tile">
						<div class="metric-head">
							<CpuIcon class="metric-icon" aria-hidden="true" />
							<span class="metric-label">Gaming Services</span>
						</div>
						<span
							class="bedrock-badge metric-badge"
							:class="status.gaming_services_installed === true ? 'bedrock-badge-amber' : ''"
						>
							{{
								status.gaming_services_installed === true
									? 'Detected'
									: status.gaming_services_installed === false
										? 'Not detected'
										: 'Unknown'
							}}
						</span>
					</div>

					<div class="bedrock-card metric-tile">
						<div class="metric-head">
							<PackageIcon class="metric-icon" aria-hidden="true" />
							<span class="metric-label">Minecraft Bedrock</span>
						</div>
						<strong class="metric-value">
							{{
								status.uwp_package_installed
									? (status.installed_display_version ?? status.installed_package_version ?? 'Installed')
									: 'Not detected'
							}}
						</strong>
						<span v-if="status.uwp_query_warning" class="metric-warning" role="status">
							{{ status.uwp_query_warning }}
						</span>
					</div>

					<div class="bedrock-card metric-tile">
						<div class="metric-head">
							<PackageIcon class="metric-icon" aria-hidden="true" />
							<span class="metric-label">Preview</span>
						</div>
						<span
							class="bedrock-badge metric-badge"
							:class="status.preview_package_installed === true ? 'bedrock-badge-amber' : ''"
						>
							{{
								status.preview_package_installed === true
									? 'Installed'
									: status.preview_package_installed === false
										? 'Not detected'
										: 'Unknown'
							}}
						</span>
					</div>

					<div class="bedrock-card metric-tile">
						<div class="metric-head">
							<CheckCircleIcon class="metric-icon icon-amber" aria-hidden="true" />
							<span class="metric-label">Game Process</span>
						</div>
						<span
							class="bedrock-badge metric-badge"
							:class="status.bedrock_running ? 'bedrock-badge-amber' : ''"
						>
							{{ status.bedrock_running ? 'Running' : 'Not running' }}
						</span>
					</div>

					<div class="bedrock-card metric-tile">
						<div class="metric-head">
							<DatabaseIcon class="metric-icon" aria-hidden="true" />
							<span class="metric-label">Free Disk</span>
						</div>
						<strong class="metric-value">{{ formatBytesToGb(status.free_disk_bytes) }}</strong>
					</div>

					<div class="bedrock-card metric-tile">
						<div class="metric-head">
							<MemoryStickIcon class="metric-icon" aria-hidden="true" />
							<span class="metric-label">Total RAM</span>
						</div>
						<strong class="metric-value">{{ formatBytesToGb(status.total_ram_bytes) }}</strong>
					</div>
				</section>

				<section class="bedrock-card settings-card">
					<div class="root-row">
						<div class="root-label">
							<FolderIcon class="section-icon" aria-hidden="true" />
							<strong>Data Root</strong>
						</div>
						<code class="root-path">{{ status.data_root_path }}</code>
					</div>

					<div class="quick-open-row">
						<button type="button" class="bedrock-btn" @click="store.openDataFolder('root')">
							<FolderOpenIcon class="btn-icon" aria-hidden="true" />
							<span>Open Root</span>
						</button>
						<button type="button" class="bedrock-btn" @click="store.openDataFolder('com_mojang')">
							<FolderOpenIcon class="btn-icon" aria-hidden="true" />
							<span>Open com.mojang</span>
						</button>
						<button type="button" class="bedrock-btn" @click="store.openDataFolder('backups')">
							<FolderOpenIcon class="btn-icon" aria-hidden="true" />
							<span>Open Backups</span>
						</button>
					</div>
				</section>
			</template>
		</template>

		<div v-if="restoreTarget" class="modal-backdrop" @click.self="closeRestoreModal">
			<div
				class="modal-dialog bedrock-card"
				role="dialog"
				aria-modal="true"
				aria-labelledby="restore-backup-title"
			>
				<div class="modal-header">
					<h3 id="restore-backup-title" class="modal-title">Restore Backup</h3>
					<button
						type="button"
						class="modal-close"
						aria-label="Close modal"
						:disabled="isRestoring"
						@click="closeRestoreModal"
					>
						<XIcon class="btn-icon" aria-hidden="true" />
					</button>
				</div>

				<div class="modal-body">
					<div class="restore-summary">
						<div class="summary-item">
							<span class="summary-label">Backup</span>
							<strong>{{ restoreTarget.label }}</strong>
						</div>
						<div class="summary-item">
							<span class="summary-label">Scope</span>
							<span>{{ resolveInstallationName(restoreTarget.installation_id) }}</span>
						</div>
						<div class="summary-item">
							<span class="summary-label">Size</span>
							<span>{{ formatBytes(restoreTarget.size_bytes) }}</span>
						</div>
						<div class="summary-item">
							<span class="summary-label">Created</span>
							<span>{{ formatTimestamp(restoreTarget.created_at) }}</span>
						</div>
					</div>

					<div v-if="restoreError" class="status-banner status-error" role="alert">
						<TriangleAlertIcon class="status-icon icon-danger" aria-hidden="true" />
						<div class="inline-error-copy">
							<strong v-if="getErrorCode(restoreError)">{{ getErrorCode(restoreError) }}</strong>
							<span>{{ getErrorMessage(restoreError) }}</span>
							<span v-if="getErrorHint(restoreError)" class="inline-error-hint">
								{{ getErrorHint(restoreError) }}
							</span>
						</div>
					</div>

					<div class="modal-actions">
						<button
							type="button"
							class="bedrock-btn"
							:disabled="isRestoring"
							@click="closeRestoreModal"
						>
							Cancel
						</button>
						<button
							type="button"
							class="bedrock-btn bedrock-btn-warning"
							:disabled="isRestoring"
							@click="confirmRestore"
						>
							<RefreshCwIcon
								v-if="isRestoring"
								class="btn-icon bedrock-spin"
								aria-hidden="true"
							/>
							<RotateCounterClockwiseIcon v-else class="btn-icon" aria-hidden="true" />
							<span>{{ isRestoring ? 'Restoring...' : 'Restore' }}</span>
						</button>
					</div>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.settings-page {
	display: flex;
	flex-direction: column;
	gap: 1.05rem;
	max-width: 1060px;
	width: 100%;
	margin: 0 auto;
	padding: 1.25rem 1.5rem 1.75rem;
}

.tab-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	flex-wrap: wrap;
}

.title-row {
	display: flex;
	align-items: center;
	gap: 0.55rem;
}

.tab-title {
	margin: 0;
	font-size: 1.35rem;
	font-weight: 700;
	letter-spacing: -0.02em;
	color: var(--bedrock-text-primary);
}

.header-actions {
	display: flex;
	align-items: center;
	gap: 0.5rem;
}

.settings-stack {
	display: flex;
	flex-direction: column;
	gap: 1rem;
}

.settings-card {
	display: flex;
	flex-direction: column;
	gap: 1rem;
	padding: 1.2rem 1.3rem;
}

.section-icon {
	width: 17px;
	height: 17px;
	color: var(--bedrock-brand);
	flex-shrink: 0;
}

.field-grid {
	display: grid;
	grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
	gap: 0.95rem;
}

.field-group {
	display: flex;
	flex-direction: column;
	gap: 0.38rem;
}

.field-label {
	font-size: 0.78rem;
	font-weight: 600;
	color: var(--bedrock-text-default);
}

.mono-input {
	font-family: var(--font-mono, monospace);
}

.input-with-action {
	display: flex;
	align-items: center;
	gap: 0.5rem;
}

.toggle-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	padding: 0.85rem 1rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-soft);
	cursor: pointer;
	transition: background-color 150ms ease;
}

.toggle-row:hover {
	background-color: var(--bedrock-surface-elevated);
}

.toggle-title {
	font-size: 0.86rem;
	color: var(--bedrock-text-primary);
}

.quick-open-row {
	display: flex;
	align-items: center;
	gap: 0.5rem;
	flex-wrap: wrap;
}

.backup-form {
	display: flex;
	align-items: flex-end;
	gap: 0.7rem;
	flex-wrap: wrap;
}

.backup-grow {
	flex: 1;
	min-width: 200px;
}

.backup-scope {
	min-width: 200px;
}

.backup-submit {
	min-height: 38px;
}

.backup-empty {
	display: flex;
	flex-direction: column;
	align-items: center;
	text-align: center;
	gap: 0.45rem;
	padding: 2rem 1rem;
	border-radius: 10px;
	border: 1px dashed var(--bedrock-border-strong);
	color: var(--bedrock-text-secondary);
	font-size: 0.84rem;
}

.backup-empty-icon {
	width: 28px;
	height: 28px;
	color: var(--bedrock-text-secondary);
}

.backups-list {
	display: flex;
	flex-direction: column;
	border: 1px solid var(--bedrock-border);
	border-radius: 10px;
	overflow: hidden;
}

.backup-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	padding: 0.78rem 0.95rem;
	background-color: var(--bedrock-surface-soft);
	border-bottom: 1px solid var(--bedrock-border);
}

.backup-row:last-child {
	border-bottom: none;
}

.backup-row-main {
	display: flex;
	flex-direction: column;
	gap: 0.2rem;
	min-width: 0;
}

.backup-row-title {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-wrap: wrap;
}

.backup-name {
	font-size: 0.88rem;
	color: var(--bedrock-text-primary);
}

.backup-row-meta {
	display: flex;
	align-items: center;
	gap: 0.4rem;
	font-size: 0.76rem;
	color: var(--bedrock-text-secondary);
}

.meta-sep {
	color: var(--bedrock-text-secondary);
}

.diagnostics-grid {
	display: grid;
	grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
	gap: 0.85rem;
}

.metric-tile {
	display: flex;
	flex-direction: column;
	align-items: flex-start;
	gap: 0.5rem;
	padding: 1rem 1.05rem;
}

.metric-head {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	color: var(--bedrock-text-secondary);
}

.metric-icon {
	width: 16px;
	height: 16px;
	flex-shrink: 0;
}

.metric-label {
	font-size: 0.72rem;
	font-weight: 700;
	text-transform: uppercase;
	letter-spacing: 0.04em;
}

.metric-value {
	font-size: 1.05rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.metric-badge {
	align-self: flex-start;
}

.metric-warning {
	font-size: 0.74rem;
	color: var(--bedrock-brand-hover);
}

.metric-action {
	margin-top: 0.15rem;
}

.root-row {
	display: flex;
	flex-direction: column;
	gap: 0.4rem;
}

.root-label {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	font-size: 0.86rem;
	color: var(--bedrock-text-primary);
}

.root-path {
	font-family: var(--font-mono, monospace);
	font-size: 0.78rem;
	padding: 0.55rem 0.75rem;
	border-radius: 10px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
	color: var(--bedrock-text-secondary);
	word-break: break-all;
}

.status-banner {
	display: flex;
	align-items: flex-start;
	gap: 0.55rem;
	padding: 0.7rem 0.9rem;
	border-radius: 10px;
	font-size: 0.82rem;
}

.status-amber {
	border: 1px solid var(--bedrock-brand-border);
	background-color: var(--bedrock-brand-soft);
	color: var(--bedrock-brand-hover);
}

.status-error {
	border: 1px solid var(--bedrock-danger-border);
	background-color: var(--bedrock-danger-soft);
	color: var(--bedrock-danger-text);
}

.status-icon {
	width: 16px;
	height: 16px;
	margin-top: 1px;
	flex-shrink: 0;
}

.icon-amber {
	color: var(--bedrock-brand-hover);
}

.icon-danger {
	color: var(--bedrock-danger-text);
}

.status-message-flex {
	flex: 1;
}

.inline-dismiss {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 24px;
	height: 24px;
	border: none;
	border-radius: 6px;
	background: transparent;
	color: currentColor;
	cursor: pointer;
}

.inline-error-copy {
	display: flex;
	flex-direction: column;
	gap: 0.14rem;
}

.inline-error-hint {
	color: var(--bedrock-brand-hover);
	font-size: 0.76rem;
}

.empty-state {
	display: flex;
	align-items: center;
	justify-content: center;
	padding: 2.5rem 1.25rem;
	font-size: 0.88rem;
	color: var(--bedrock-text-secondary);
}

.btn-icon {
	width: 14px;
	height: 14px;
	flex-shrink: 0;
}

.modal-backdrop {
	position: fixed;
	inset: 0;
	z-index: 80;
	display: flex;
	align-items: center;
	justify-content: center;
	padding: 1.25rem;
	background-color: rgba(10, 8, 6, 0.78);
}

.modal-dialog {
	width: 100%;
	max-width: 480px;
	padding: 1.35rem;
	box-shadow: var(--bedrock-shadow-modal);
}

.modal-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	margin-bottom: 0.95rem;
}

.modal-title {
	margin: 0;
	font-size: 1.1rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.modal-close {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 32px;
	height: 32px;
	border-radius: 8px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-secondary);
	cursor: pointer;
}

.modal-body {
	display: flex;
	flex-direction: column;
	gap: 0.95rem;
}

.restore-summary {
	display: grid;
	grid-template-columns: repeat(2, minmax(0, 1fr));
	gap: 0.65rem;
	padding: 0.85rem 0.95rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-soft);
}

.summary-item {
	display: flex;
	flex-direction: column;
	gap: 0.14rem;
	font-size: 0.8rem;
	color: var(--bedrock-text-primary);
}

.summary-label {
	font-size: 0.7rem;
	font-weight: 700;
	text-transform: uppercase;
	letter-spacing: 0.04em;
	color: var(--bedrock-text-secondary);
}

.modal-actions {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 0.55rem;
}
</style>
