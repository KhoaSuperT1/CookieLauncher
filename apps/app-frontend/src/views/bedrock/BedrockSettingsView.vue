<script setup lang="ts">
import {
	ArchiveIcon,
	ArrowLeftRightIcon,
	CheckCircleIcon,
	CubeIcon,
	FolderArchiveIcon,
	FolderIcon,
	FolderOpenIcon,
	LayersIcon,
	RefreshCwIcon,
	RotateCounterClockwiseIcon,
	SaveIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'

import { bedrockPickDirectory } from '@/platform/bedrock/ipc'
import {
	type BedrockBackup,
	type BedrockErrorPayload,
	formatBedrockError,
	isBedrockErrorPayload,
} from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

const store = useBedrockStore()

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
		return 'Unknown size'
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

function formatTimestamp(value: string): string {
	const date = new Date(value)
	if (Number.isNaN(date.getTime())) {
		return value
	}
	return date.toLocaleString()
}

function isDeletedInstallation(installationId: string | null): boolean {
	if (!installationId) {
		return false
	}
	return !store.installations.value.some((item) => item.id === installationId)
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
		backupSuccessMessage.value = `Restored "${restoredLabel}" to com.mojang.`
	} else {
		restoreError.value = outcome.error ?? 'Failed to restore backup.'
	}
}

function handleEscapeKey(event: KeyboardEvent) {
	if (event.key === 'Escape' && restoreTarget.value) {
		closeRestoreModal()
	}
}

onMounted(() => {
	window.addEventListener('keydown', handleEscapeKey)
})

onUnmounted(() => {
	window.removeEventListener('keydown', handleEscapeKey)
})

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

function matchesSettings(
	target: {
		auto_backup_before_switch: boolean
		keep_backups_limit: number
		max_concurrent_downloads: number
		download_buffer_bytes: number
		keep_downloaded_packages: boolean
		custom_versions_dir: string | null
	},
): boolean {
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
</script>

<template>
	<div class="settings-view">
		<header class="view-header">
			<div class="header-copy">
				<div class="title-row">
					<h1 class="view-title">Content &amp; Settings</h1>
					<span v-if="isDirty" class="bedrock-badge bedrock-badge-gold">Unsaved</span>
				</div>
				<p class="view-subtitle">
					Configure isolated Bedrock storage, download streaming limits, and backup retention.
				</p>
			</div>

			<div class="header-actions">
				<button
					type="button"
					class="bedrock-btn"
					:disabled="!isDirty || store.savingSettings.value"
					@click="resetForm"
				>
					<RotateCounterClockwiseIcon class="btn-icon" />
					<span>Reset</span>
				</button>
				<button
					type="button"
					class="bedrock-btn bedrock-btn-primary"
					:disabled="!store.settings.value || store.savingSettings.value || !isDirty"
					@click="handleSave"
				>
					<SaveIcon class="btn-icon" />
					<span>{{ store.savingSettings.value ? 'Saving...' : 'Save Settings' }}</span>
				</button>
			</div>
		</header>

		<div v-if="savedNotice && !isDirty" class="status-banner status-success" role="status">
			<CheckCircleIcon class="status-icon icon-emerald" />
			<span>Settings saved to <code>bedrock.db</code>.</span>
		</div>

		<div v-if="validationError" class="status-banner status-error" role="alert">
			<TriangleAlertIcon class="status-icon icon-danger" />
			<span>{{ validationError }}</span>
		</div>

		<div v-if="!store.settings.value" class="bedrock-card empty-state">
			<span>
				{{ store.loading.value ? 'Loading Bedrock settings...' : 'Settings are unavailable.' }}
			</span>
		</div>

		<form v-else class="settings-grid" @submit.prevent="handleSave">
			<section class="bedrock-card settings-card">
				<h2 class="section-title">Backups &amp; Safety</h2>

				<label class="toggle-row">
					<div class="toggle-copy">
						<strong>Auto-backup before switching versions</strong>
						<span>Create a com.mojang archive before replacing an active Bedrock package.</span>
					</div>
					<input v-model="form.auto_backup_before_switch" type="checkbox" class="toggle-input" />
				</label>

				<div class="field-group">
					<label for="setting-keep-backups" class="field-label">Keep backups limit (1&ndash;50)</label>
					<input
						id="setting-keep-backups"
						v-model.number="form.keep_backups_limit"
						type="number"
						min="1"
						max="50"
						step="1"
						class="bedrock-input number-input"
					/>
					<span class="field-hint">Maximum number of archived com.mojang backups retained.</span>
				</div>
			</section>

			<section class="bedrock-card settings-card">
				<h2 class="section-title">Downloads &amp; Storage</h2>

				<div class="field-pair">
					<div class="field-group">
						<label for="setting-concurrency" class="field-label">Max concurrent downloads (1&ndash;2)</label>
						<input
							id="setting-concurrency"
							v-model.number="form.max_concurrent_downloads"
							type="number"
							min="1"
							max="2"
							step="1"
							class="bedrock-input number-input"
						/>
						<span class="field-hint">Bounded for 8 GB RAM and stable disk IO.</span>
					</div>

					<div class="field-group">
						<label for="setting-buffer-bytes" class="field-label">Download buffer size</label>
						<select
							id="setting-buffer-bytes"
							v-model.number="form.download_buffer_bytes"
							class="bedrock-select"
						>
							<option :value="65536">64 KB (65536 bytes)</option>
							<option :value="131072">128 KB (131072 bytes)</option>
							<option :value="262144">256 KB (262144 bytes)</option>
						</select>
						<span class="field-hint">Fixed async streaming chunk size.</span>
					</div>
				</div>

				<label class="toggle-row">
					<div class="toggle-copy">
						<strong>Keep downloaded packages</strong>
						<span>Retain downloaded .appx package archives after extraction.</span>
					</div>
					<input v-model="form.keep_downloaded_packages" type="checkbox" class="toggle-input" />
				</label>

				<div class="field-group">
					<label for="setting-custom-dir" class="field-label">
						Custom versions directory <span class="label-optional">(optional)</span>
					</label>
					<div class="input-with-action">
						<input
							id="setting-custom-dir"
							v-model="form.custom_versions_dir"
							type="text"
							class="bedrock-input mono-input"
							placeholder="Leave blank to use default isolated versions folder"
						/>
						<button
							type="button"
							class="bedrock-btn browse-btn"
							:disabled="pickingVersionsDir || store.savingSettings.value"
							@click="handleBrowseVersionsDir"
						>
							<FolderOpenIcon class="btn-icon" aria-hidden="true" />
							<span>{{ pickingVersionsDir ? 'Opening...' : 'Browse...' }}</span>
						</button>
					</div>
					<span class="field-hint">Overrides where extracted Release packages are stored.</span>
				</div>
			</section>
		</form>

		<section class="bedrock-card backups-card">
			<div class="backups-header">
				<div class="backups-title-row">
					<FolderArchiveIcon class="section-icon" />
					<h2 class="section-title">Content &amp; com.mojang Backups</h2>
					<span class="bedrock-badge">{{ store.backups.value.length }}</span>
				</div>
				<button
					type="button"
					class="bedrock-btn compact-btn"
					:disabled="store.loadingBackups.value"
					@click="store.loadBackups()"
				>
					<RefreshCwIcon
						class="btn-icon"
						:class="{ 'is-spinning': store.loadingBackups.value }"
					/>
					<span>Refresh Backups</span>
				</button>
			</div>

			<div class="quick-open-row">
				<button
					type="button"
					class="bedrock-btn compact-btn"
					@click="store.openDataFolder('root')"
				>
					<FolderOpenIcon class="btn-icon" />
					<span>Open Root</span>
				</button>
				<button
					type="button"
					class="bedrock-btn compact-btn"
					@click="store.openDataFolder('com_mojang')"
				>
					<FolderOpenIcon class="btn-icon" />
					<span>Open com.mojang</span>
				</button>
				<button
					type="button"
					class="bedrock-btn compact-btn"
					@click="store.openDataFolder('backups')"
				>
					<FolderOpenIcon class="btn-icon" />
					<span>Open Backups</span>
				</button>
			</div>

			<p class="backups-note">
				Backups for an existing installation restore to that installation's folder; live, active,
				or deleted-installation backups restore directly to the live <code>com.mojang</code>
				directory.
			</p>

			<form class="backup-form" @submit.prevent="handleCreateBackup">
				<div class="backup-field backup-label-field">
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

				<div class="backup-field backup-scope-field">
					<label for="backup-scope-select" class="field-label">Source Scope</label>
					<select
						id="backup-scope-select"
						v-model="backupScope"
						class="bedrock-select"
						:disabled="store.creatingBackup.value"
					>
						<option value="">Current live com.mojang</option>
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
					<RefreshCwIcon v-if="store.creatingBackup.value" class="btn-icon is-spinning" />
					<ArchiveIcon v-else class="btn-icon" />
					<span>{{ store.creatingBackup.value ? 'Creating...' : 'Create Backup' }}</span>
				</button>
			</form>

			<div v-if="backupValidationError" class="status-banner status-error" role="alert">
				<TriangleAlertIcon class="status-icon icon-danger" />
				<span>{{ backupValidationError }}</span>
			</div>

			<div v-if="backupActionError" class="status-banner status-error" role="alert">
				<TriangleAlertIcon class="status-icon icon-danger" />
				<div class="inline-error-copy">
					<strong v-if="getErrorCode(backupActionError)">{{ getErrorCode(backupActionError) }}</strong>
					<span>{{ getErrorMessage(backupActionError) }}</span>
					<span v-if="getErrorHint(backupActionError)" class="inline-error-hint">
						{{ getErrorHint(backupActionError) }}
					</span>
				</div>
			</div>

			<div v-if="backupSuccessMessage" class="status-banner status-success" role="status">
				<CheckCircleIcon class="status-icon icon-emerald" />
				<span class="status-message-flex">{{ backupSuccessMessage }}</span>
				<button
					type="button"
					class="inline-dismiss"
					aria-label="Dismiss backup notice"
					@click="backupSuccessMessage = null"
				>
					<XIcon class="btn-icon" />
				</button>
			</div>

			<div v-if="store.loadingBackups.value && store.backups.value.length === 0" class="backup-empty">
				<span>Loading saved backups...</span>
			</div>

			<div v-else-if="store.backups.value.length === 0" class="backup-empty">
				<FolderArchiveIcon class="backup-empty-icon" />
				<strong>No saved backups yet</strong>
				<span>Create a snapshot above to protect your worlds, resource packs, and behavior packs.</span>
			</div>

			<div v-else class="backups-list">
				<article
					v-for="backup in store.backups.value"
					:key="backup.id"
					class="backup-row"
				>
					<div class="backup-row-main">
						<div class="backup-row-title">
							<strong class="backup-name">{{ backup.label }}</strong>
							<span class="bedrock-badge">{{ formatBytes(backup.size_bytes) }}</span>
						</div>
						<div class="backup-row-meta">
							<span>{{ resolveInstallationName(backup.installation_id) }}</span>
							<span class="meta-sep">&middot;</span>
							<span>{{ formatTimestamp(backup.created_at) }}</span>
						</div>
					</div>
					<button
						type="button"
						class="bedrock-btn compact-btn"
						:disabled="isRestoring"
						@click="openRestoreModal(backup)"
					>
						<RotateCounterClockwiseIcon class="btn-icon" />
						<span>Restore</span>
					</button>
				</article>
			</div>

			<div v-if="store.systemStatus.value" class="root-strip">
				<div class="root-label">
					<FolderIcon class="root-icon" />
					<span>Isolated Root</span>
				</div>
				<code class="root-path">{{ store.systemStatus.value.data_root_path }}</code>
			</div>
		</section>

		<section class="bedrock-card compat-card" aria-labelledby="compat-card-title">
			<div class="compat-header">
				<div class="compat-title-row">
					<LayersIcon class="section-icon" aria-hidden="true" />
					<h2 id="compat-card-title" class="section-title">Edition &amp; Packaging Compatibility</h2>
				</div>
				<span class="bedrock-badge bedrock-badge-emerald">Release only</span>
			</div>

			<dl class="compat-list">
				<div class="compat-row">
					<dt class="compat-term">Active Channel</dt>
					<dd class="compat-desc">
						<span class="bedrock-badge bedrock-badge-emerald">Release only</span>
						<span>Beta &amp; Preview deferred</span>
					</dd>
				</div>

				<div class="compat-row">
					<dt class="compat-term">UWP .appx (&lt;= 1.21.114.x)</dt>
					<dd class="compat-desc">
						<span>Supported via WinRT <code>PackageManager</code></span>
						<code class="compat-path">%LOCALAPPDATA%\Packages\Microsoft.MinecraftUWP_8wekyb3d8bbwe\LocalState\games\com.mojang</code>
					</dd>
				</div>

				<div class="compat-row">
					<dt class="compat-term">GDK .msixvc (&gt;= 1.21.120)</dt>
					<dd class="compat-desc">
						<span>Detected &amp; guarded (adapter pending)</span>
						<code class="compat-path">%APPDATA%\Minecraft Bedrock\users\shared\games\com.mojang\</code>
					</dd>
				</div>
			</dl>

			<div class="compat-actions">
				<RouterLink to="/java" class="bedrock-btn compact-btn">
					<CubeIcon class="btn-icon" aria-hidden="true" />
					<span>Open Java Edition</span>
				</RouterLink>
				<RouterLink to="/?switch=1" class="bedrock-btn compact-btn">
					<ArrowLeftRightIcon class="btn-icon" aria-hidden="true" />
					<span>Edition Selector</span>
				</RouterLink>
			</div>
		</section>

		<div v-if="restoreTarget" class="modal-backdrop" @click.self="closeRestoreModal">
			<div
				class="modal-dialog bedrock-card"
				role="dialog"
				aria-modal="true"
				aria-labelledby="restore-backup-title"
			>
				<div class="modal-header">
					<h2 id="restore-backup-title" class="modal-title">Restore Backup</h2>
					<button
						type="button"
						class="modal-close"
						aria-label="Close modal"
						:disabled="isRestoring"
						@click="closeRestoreModal"
					>
						<XIcon class="btn-icon" />
					</button>
				</div>

				<div class="modal-body">
					<div class="modal-warning">
						<TriangleAlertIcon class="status-icon icon-warning" />
						<span>
							Close Minecraft Bedrock completely before restoring. Continuing performs an atomic
							swap of your current <code>com.mojang</code> contents with this archive.
							<template v-if="isDeletedInstallation(restoreTarget.installation_id)">
								Because this backup came from a deleted installation, it will restore directly to
								the live <code>com.mojang</code> directory.
							</template>
						</span>
					</div>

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
							<span class="summary-label">Archive Size</span>
							<span>{{ formatBytes(restoreTarget.size_bytes) }}</span>
						</div>
						<div class="summary-item">
							<span class="summary-label">Created</span>
							<span>{{ formatTimestamp(restoreTarget.created_at) }}</span>
						</div>
					</div>

					<div v-if="restoreError" class="status-banner status-error" role="alert">
						<TriangleAlertIcon class="status-icon icon-danger" />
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
							<RefreshCwIcon v-if="isRestoring" class="btn-icon is-spinning" />
							<RotateCounterClockwiseIcon v-else class="btn-icon" />
							<span>{{ isRestoring ? 'Restoring...' : 'Confirm Restore' }}</span>
						</button>
					</div>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.settings-view {
	display: flex;
	flex-direction: column;
	gap: 1.25rem;
	max-width: 1120px;
	margin: 0 auto;
}

.view-header {
	display: flex;
	align-items: flex-start;
	justify-content: space-between;
	gap: 1rem;
	flex-wrap: wrap;
}

.header-copy {
	display: flex;
	flex-direction: column;
	gap: 0.25rem;
}

.title-row {
	display: flex;
	align-items: center;
	gap: 0.6rem;
}

.view-title {
	margin: 0;
	font-size: 1.65rem;
	font-weight: 700;
	letter-spacing: -0.02em;
	color: var(--bedrock-text-primary);
}

.view-subtitle {
	margin: 0;
	font-size: 0.9rem;
	color: var(--bedrock-text-secondary);
}

.header-actions {
	display: flex;
	align-items: center;
	gap: 0.6rem;
}

.status-banner {
	display: flex;
	align-items: center;
	gap: 0.6rem;
	padding: 0.8rem 1rem;
	border-radius: 12px;
	font-size: 0.86rem;
}

.status-success {
	background-color: var(--bedrock-accent-soft);
	border: 1px solid rgba(34, 197, 94, 0.36);
	color: #d1fae5;
}

.status-error {
	background-color: var(--bedrock-danger-soft);
	border: 1px solid rgba(239, 68, 68, 0.36);
	color: #fecaca;
}

.status-icon {
	width: 17px;
	height: 17px;
	flex-shrink: 0;
}

.icon-emerald {
	color: var(--bedrock-accent);
}

.icon-danger {
	color: var(--bedrock-danger);
}

.empty-state {
	padding: 2.25rem;
	text-align: center;
	color: var(--bedrock-text-secondary);
	font-size: 0.92rem;
}

.settings-grid {
	display: grid;
	grid-template-columns: 1fr;
	gap: 1rem;
}

.settings-card {
	padding: 1.35rem;
	display: flex;
	flex-direction: column;
	gap: 1.1rem;
}

.section-title {
	margin: 0;
	font-size: 1.05rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.toggle-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	padding: 0.9rem 1rem;
	border-radius: 12px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
	cursor: pointer;
}

.toggle-copy {
	display: flex;
	flex-direction: column;
	gap: 0.2rem;
}

.toggle-copy strong {
	font-size: 0.9rem;
	color: var(--bedrock-text-primary);
}

.toggle-copy span {
	font-size: 0.8rem;
	color: var(--bedrock-text-secondary);
}

.toggle-input {
	width: 18px;
	height: 18px;
	accent-color: var(--bedrock-accent);
	flex-shrink: 0;
	cursor: pointer;
}

.field-pair {
	display: grid;
	grid-template-columns: repeat(2, minmax(0, 1fr));
	gap: 1rem;
}

.field-group {
	display: flex;
	flex-direction: column;
	gap: 0.4rem;
}

.field-label {
	font-size: 0.84rem;
	font-weight: 600;
	color: var(--bedrock-text-primary);
}

.label-optional {
	font-weight: 400;
	color: var(--bedrock-text-secondary);
}

.number-input {
	max-width: 240px;
}

.mono-input {
	font-family: var(--font-mono, monospace);
}

.input-with-action {
	display: flex;
	align-items: center;
	gap: 0.6rem;
}

.input-with-action .bedrock-input {
	flex: 1;
	min-width: 0;
}

.browse-btn {
	min-height: 38px;
	flex-shrink: 0;
}

.backups-note {
	margin: 0;
	font-size: 0.8rem;
	color: var(--bedrock-text-secondary);
}

.backups-note code {
	font-family: var(--font-mono, monospace);
	font-size: 0.78rem;
	color: #e6ddd2;
}

.field-hint {
	font-size: 0.78rem;
	color: var(--bedrock-text-secondary);
}

.backups-card {
	padding: 1.35rem;
	display: flex;
	flex-direction: column;
	gap: 0.95rem;
}

.backups-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	flex-wrap: wrap;
}

.backups-title-row {
	display: flex;
	align-items: center;
	gap: 0.55rem;
}

.section-icon {
	width: 18px;
	height: 18px;
	color: var(--bedrock-gold);
}

.quick-open-row {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	flex-wrap: wrap;
}

.compact-btn {
	min-height: 32px;
	padding: 0 0.72rem;
	font-size: 0.8rem;
}

.backup-form {
	display: grid;
	grid-template-columns: minmax(180px, 1.3fr) minmax(180px, 1fr) auto;
	align-items: end;
	gap: 0.75rem;
	padding: 0.95rem;
	border-radius: 12px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
}

.backup-field {
	display: flex;
	flex-direction: column;
	gap: 0.35rem;
	min-width: 0;
}

.backup-submit {
	min-height: 38px;
}

.inline-error-copy {
	display: flex;
	flex-direction: column;
	gap: 0.18rem;
	min-width: 0;
	flex: 1;
	word-break: break-word;
}

.inline-error-hint {
	color: #f4e4e4;
	font-size: 0.8rem;
}

.status-message-flex {
	flex: 1;
	min-width: 0;
}

.inline-dismiss {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 28px;
	height: 28px;
	border-radius: 8px;
	border: 1px solid rgba(34, 197, 94, 0.32);
	background: transparent;
	color: #86efac;
	cursor: pointer;
	flex-shrink: 0;
}

.inline-dismiss:hover {
	background-color: rgba(34, 197, 94, 0.16);
}

.backup-empty {
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: center;
	text-align: center;
	gap: 0.35rem;
	padding: 1.75rem 1.25rem;
	border-radius: 12px;
	background-color: var(--bedrock-bg);
	border: 1px dashed var(--bedrock-border);
	font-size: 0.86rem;
	color: var(--bedrock-text-secondary);
}

.backup-empty strong {
	color: var(--bedrock-text-primary);
	font-size: 0.94rem;
}

.backup-empty-icon {
	width: 24px;
	height: 24px;
	color: var(--bedrock-gold);
}

.backups-list {
	display: flex;
	flex-direction: column;
	gap: 0.65rem;
}

.backup-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	padding: 0.85rem 1rem;
	border-radius: 12px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
	flex-wrap: wrap;
}

.backup-row-main {
	display: flex;
	flex-direction: column;
	gap: 0.25rem;
	min-width: 0;
	flex: 1;
}

.backup-row-title {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	flex-wrap: wrap;
}

.backup-name {
	font-size: 0.92rem;
	color: var(--bedrock-text-primary);
}

.backup-row-meta {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-wrap: wrap;
	font-size: 0.78rem;
	color: var(--bedrock-text-secondary);
}

.meta-sep {
	color: #5e5348;
}

.status-banner code,
.modal-warning code {
	font-family: var(--font-mono, monospace);
	font-size: 0.82rem;
	color: #e6ddd2;
}

.root-strip {
	display: flex;
	align-items: center;
	gap: 0.75rem;
	padding: 0.75rem 0.95rem;
	border-radius: 10px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
	flex-wrap: wrap;
}

.root-label {
	display: inline-flex;
	align-items: center;
	gap: 0.4rem;
	font-size: 0.78rem;
	font-weight: 700;
	color: var(--bedrock-text-secondary);
	white-space: nowrap;
}

.root-icon {
	width: 15px;
	height: 15px;
}

.root-path {
	font-family: var(--font-mono, monospace);
	font-size: 0.82rem;
	color: #e6ddd2;
	word-break: break-all;
}

.compat-card {
	padding: 1.35rem;
	display: flex;
	flex-direction: column;
	gap: 0.95rem;
}

.compat-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	flex-wrap: wrap;
}

.compat-title-row {
	display: flex;
	align-items: center;
	gap: 0.55rem;
}

.compat-list {
	margin: 0;
	display: flex;
	flex-direction: column;
	gap: 0.65rem;
}

.compat-row {
	display: grid;
	grid-template-columns: minmax(190px, 240px) minmax(0, 1fr);
	gap: 0.5rem 1rem;
	align-items: start;
	padding: 0.8rem 0.95rem;
	border-radius: 10px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
}

.compat-term {
	font-size: 0.84rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.compat-desc {
	margin: 0;
	display: flex;
	flex-direction: column;
	gap: 0.3rem;
	min-width: 0;
	font-size: 0.83rem;
	color: var(--bedrock-text-secondary);
}

.compat-desc code {
	font-family: var(--font-mono, monospace);
	font-size: 0.79rem;
	color: #e6ddd2;
}

.compat-path {
	word-break: break-all;
}

.compat-actions {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	flex-wrap: wrap;
}

.modal-backdrop {
	position: fixed;
	inset: 0;
	z-index: 80;
	display: flex;
	align-items: center;
	justify-content: center;
	padding: 1.5rem;
	background-color: rgba(10, 9, 8, 0.72);
	backdrop-filter: blur(4px);
}

.modal-dialog {
	width: 100%;
	max-width: 480px;
	padding: 1.35rem;
	background-color: var(--bedrock-surface);
	box-shadow: 0 24px 60px rgba(0, 0, 0, 0.45);
}

.modal-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	margin-bottom: 1rem;
}

.modal-title {
	margin: 0;
	font-size: 1.15rem;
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

.modal-close:hover:not(:disabled) {
	color: var(--bedrock-text-primary);
	border-color: #4a4037;
}

.modal-close:disabled {
	opacity: 0.55;
	cursor: not-allowed;
}

.modal-body {
	display: flex;
	flex-direction: column;
	gap: 1rem;
}

.modal-warning {
	display: flex;
	align-items: flex-start;
	gap: 0.65rem;
	padding: 0.85rem 0.95rem;
	border-radius: 10px;
	background-color: var(--bedrock-warning-soft);
	border: 1px solid rgba(245, 158, 11, 0.36);
	font-size: 0.84rem;
	line-height: 1.45;
	color: var(--bedrock-text-secondary);
}

.icon-warning {
	color: var(--bedrock-warning);
}

.restore-summary {
	display: grid;
	grid-template-columns: repeat(2, minmax(0, 1fr));
	gap: 0.7rem;
	padding: 0.85rem 0.95rem;
	border-radius: 10px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
}

.summary-item {
	display: flex;
	flex-direction: column;
	gap: 0.15rem;
	font-size: 0.84rem;
	color: var(--bedrock-text-secondary);
	min-width: 0;
	word-break: break-word;
}

.summary-item strong {
	color: var(--bedrock-text-primary);
}

.summary-label {
	font-size: 0.7rem;
	font-weight: 700;
	text-transform: uppercase;
	letter-spacing: 0.04em;
	color: #9e9185;
}

.modal-actions {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 0.6rem;
}

.btn-icon {
	width: 15px;
	height: 15px;
}

.is-spinning {
	animation: settings-spin 0.9s linear infinite;
}

@keyframes settings-spin {
	from {
		transform: rotate(0deg);
	}
	to {
		transform: rotate(360deg);
	}
}

@media (max-width: 780px) {
	.field-pair,
	.backup-form,
	.restore-summary,
	.compat-row {
		grid-template-columns: 1fr;
	}
}
</style>
