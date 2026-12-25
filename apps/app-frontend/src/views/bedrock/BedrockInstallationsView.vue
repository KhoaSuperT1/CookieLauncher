<script setup lang="ts">
import {
	CheckCircleIcon,
	EditIcon,
	FolderIcon,
	LayersIcon,
	PlusIcon,
	TrashIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted, ref } from 'vue'

import {
	type BedrockErrorPayload,
	type BedrockInstallation,
	formatBedrockError,
	isBedrockErrorPayload,
} from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

const LATEST_RELEASE_UUID = 'latest-release'

const store = useBedrockStore()

const showCreateModal = ref(false)
const createName = ref('')
const createDirectoryName = ref('')
const createVersionUuid = ref(LATEST_RELEASE_UUID)
const createError = ref<BedrockErrorPayload | string | null>(null)
const submittingCreate = ref(false)

const editingTarget = ref<BedrockInstallation | null>(null)
const editName = ref('')
const editVersionUuid = ref(LATEST_RELEASE_UUID)
const editError = ref<BedrockErrorPayload | string | null>(null)
const submittingEdit = ref(false)

const deleteTarget = ref<BedrockInstallation | null>(null)
const deleteFolderData = ref(false)
const deleteError = ref<BedrockErrorPayload | string | null>(null)
const submittingDelete = ref(false)

const defaultVersionUuid = computed(
	() =>
		store.selectedInstallation.value?.version_uuid ??
		store.installations.value[0]?.version_uuid ??
		LATEST_RELEASE_UUID,
)

const versionNameMap = computed(() => {
	const map = new Map<string, string>()
	for (const version of store.versions.value) {
		map.set(version.uuid, version.version_name)
	}
	return map
})

interface VersionOption {
	uuid: string
	label: string
}

function buildVersionOptions(selectedUuid: string): VersionOption[] {
	const options: VersionOption[] = []
	const seen = new Set<string>()
	const latestConcrete = store.versions.value.find((item) => item.uuid !== LATEST_RELEASE_UUID)
	const latestParts: string[] = ['Latest Release']
	if (latestConcrete?.status === 'installed') {
		latestParts.push('[Installed]')
	}
	if (latestConcrete?.package_format === 'gdk_msixvc') {
		latestParts.push('[GDK .msixvc - pending]')
	}
	options.push({
		uuid: LATEST_RELEASE_UUID,
		label: latestParts.join(' '),
	})
	seen.add(LATEST_RELEASE_UUID)

	for (const version of store.versions.value) {
		if (seen.has(version.uuid)) {
			continue
		}
		seen.add(version.uuid)
		const parts: string[] = [version.version_name]
		if (version.status === 'installed') {
			parts.push('[Installed]')
		}
		if (version.package_format === 'gdk_msixvc') {
			parts.push('[GDK .msixvc - pending]')
		}
		options.push({
			uuid: version.uuid,
			label: parts.join(' '),
		})
	}

	if (selectedUuid && !seen.has(selectedUuid)) {
		options.push({
			uuid: selectedUuid,
			label: selectedUuid,
		})
	}

	return options
}

const createVersionOptions = computed(() => buildVersionOptions(createVersionUuid.value))
const editVersionOptions = computed(() => buildVersionOptions(editVersionUuid.value))

function isGdkVersion(versionUuid: string): boolean {
	if (versionUuid === LATEST_RELEASE_UUID) {
		const latestConcrete = store.versions.value.find((item) => item.uuid !== LATEST_RELEASE_UUID)
		return latestConcrete?.package_format === 'gdk_msixvc'
	}
	return (
		store.versions.value.find((item) => item.uuid === versionUuid)?.package_format === 'gdk_msixvc'
	)
}

function resolveVersionLabel(versionUuid: string): string {
	return versionNameMap.value.get(versionUuid) ?? versionUuid
}

function formatTimestamp(value: string | null): string {
	if (!value) {
		return 'Never played'
	}
	const date = new Date(value)
	if (Number.isNaN(date.getTime())) {
		return value
	}
	return date.toLocaleString()
}

function formatErrorCode(value: BedrockErrorPayload | string | null): string | null {
	return isBedrockErrorPayload(value) ? value.code : null
}

function formatErrorText(value: BedrockErrorPayload | string | null): string | null {
	return value ? formatBedrockError(value) : null
}

function openCreateModal() {
	createName.value = ''
	createDirectoryName.value = ''
	createVersionUuid.value = defaultVersionUuid.value
	createError.value = null
	store.clearError()
	showCreateModal.value = true
}

function closeCreateModal() {
	if (submittingCreate.value) {
		return
	}
	showCreateModal.value = false
	createError.value = null
}

async function submitCreate() {
	const name = createName.value.trim()
	if (!name) {
		createError.value = 'Installation name is required.'
		return
	}
	const customDir = createDirectoryName.value.trim()
	submittingCreate.value = true
	createError.value = null
	try {
		const result = await store.createInstallation({
			name,
			version_uuid: createVersionUuid.value,
			directory_name: customDir.length > 0 ? customDir : null,
		})
		if (result.installation) {
			showCreateModal.value = false
			store.clearError()
		} else {
			createError.value = result.error ?? 'Failed to create installation.'
		}
	} finally {
		submittingCreate.value = false
	}
}

function openEditModal(installation: BedrockInstallation) {
	editingTarget.value = installation
	editName.value = installation.name
	editVersionUuid.value = installation.version_uuid
	editError.value = null
	store.clearError()
}

function closeEditModal() {
	if (submittingEdit.value) {
		return
	}
	editingTarget.value = null
	editError.value = null
}

async function submitEdit() {
	if (!editingTarget.value) {
		return
	}
	const name = editName.value.trim()
	if (!name) {
		editError.value = 'Installation name is required.'
		return
	}
	submittingEdit.value = true
	editError.value = null
	try {
		const result = await store.updateInstallation({
			id: editingTarget.value.id,
			name,
			version_uuid: editVersionUuid.value,
		})
		if (result.installation) {
			editingTarget.value = null
			store.clearError()
		} else {
			editError.value = result.error ?? 'Failed to update installation.'
		}
	} finally {
		submittingEdit.value = false
	}
}

function openDeleteModal(installation: BedrockInstallation) {
	deleteTarget.value = installation
	deleteFolderData.value = false
	deleteError.value = null
	store.clearError()
}

function closeDeleteModal() {
	if (submittingDelete.value) {
		return
	}
	deleteTarget.value = null
	deleteFolderData.value = false
	deleteError.value = null
}

async function confirmDelete() {
	if (!deleteTarget.value) {
		return
	}
	submittingDelete.value = true
	deleteError.value = null
	try {
		const result = await store.deleteInstallation(deleteTarget.value.id, deleteFolderData.value)
		if (result.deleted) {
			deleteTarget.value = null
			deleteFolderData.value = false
			store.clearError()
		} else {
			deleteError.value = result.error ?? 'Failed to delete installation.'
		}
	} finally {
		submittingDelete.value = false
	}
}

function handleEscapeKey(event: KeyboardEvent) {
	if (event.key !== 'Escape') {
		return
	}
	if (showCreateModal.value) {
		closeCreateModal()
	} else if (editingTarget.value) {
		closeEditModal()
	} else if (deleteTarget.value) {
		closeDeleteModal()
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
	<div class="installations-view">
		<header class="view-header">
			<div class="header-copy">
				<div class="title-row">
					<h1 class="view-title">Installations</h1>
					<span class="bedrock-badge">{{ store.installations.value.length }}</span>
				</div>
				<p class="view-subtitle">
					Isolated Bedrock profiles stored in <code>bedrock.db</code> with separate directory names.
				</p>
			</div>
			<button type="button" class="bedrock-btn bedrock-btn-primary" @click="openCreateModal">
				<PlusIcon class="btn-icon" />
				<span>New Installation</span>
			</button>
		</header>

		<div v-if="store.loading.value && store.installations.value.length === 0" class="bedrock-card empty-state">
			<LayersIcon class="empty-icon" />
			<p class="empty-title">Loading installations...</p>
		</div>

		<div v-else-if="store.installations.value.length === 0" class="bedrock-card empty-state">
			<LayersIcon class="empty-icon" />
			<h2 class="empty-title">No Bedrock installations yet</h2>
			<p class="empty-desc">
				Create your first isolated Release installation to prepare its data folder and settings.
			</p>
			<button type="button" class="bedrock-btn bedrock-btn-primary" @click="openCreateModal">
				<PlusIcon class="btn-icon" />
				<span>Create Installation</span>
			</button>
		</div>

		<div v-else class="installations-list">
			<article
				v-for="item in store.installations.value"
				:key="item.id"
				class="bedrock-card installation-card"
				:class="{ 'is-active': store.selectedInstallationId.value === item.id }"
			>
				<div class="card-main">
					<div class="card-title-row">
						<h2 class="card-name">{{ item.name }}</h2>
						<span
							v-if="store.selectedInstallationId.value === item.id"
							class="bedrock-badge bedrock-badge-emerald"
						>
							<CheckCircleIcon class="chip-icon" />
							Active
						</span>
						<span class="bedrock-badge">{{ resolveVersionLabel(item.version_uuid) }}</span>
						<span
							v-if="isGdkVersion(item.version_uuid)"
							class="bedrock-badge bedrock-badge-gold"
						>
							GDK .msixvc
						</span>
					</div>
					<div class="card-meta-row">
						<span class="meta-item">
							<FolderIcon class="meta-icon" />
							<code>{{ item.directory_name }}</code>
						</span>
						<span class="meta-divider">&middot;</span>
						<span class="meta-item">Last played: {{ formatTimestamp(item.last_played_at) }}</span>
						<span class="meta-divider">&middot;</span>
						<span class="meta-item">Created: {{ formatTimestamp(item.created_at) }}</span>
					</div>
				</div>

				<div class="card-actions">
					<button
						type="button"
						class="bedrock-btn"
						:class="{ 'bedrock-btn-primary': store.selectedInstallationId.value === item.id }"
						:disabled="store.selectedInstallationId.value === item.id"
						@click="store.selectInstallation(item.id)"
					>
						<span>{{ store.selectedInstallationId.value === item.id ? 'Selected' : 'Select' }}</span>
					</button>
					<button type="button" class="bedrock-btn" @click="openEditModal(item)">
						<EditIcon class="btn-icon" />
						<span>Edit</span>
					</button>
					<button type="button" class="bedrock-btn bedrock-btn-danger" @click="openDeleteModal(item)">
						<TrashIcon class="btn-icon" />
						<span>Delete</span>
					</button>
				</div>
			</article>
		</div>

		<div v-if="showCreateModal" class="modal-backdrop" @click.self="closeCreateModal">
			<div class="modal-dialog bedrock-card" role="dialog" aria-modal="true" aria-labelledby="create-title">
				<div class="modal-header">
					<h2 id="create-title" class="modal-title">Create Installation</h2>
					<button type="button" class="modal-close" aria-label="Close modal" @click="closeCreateModal">
						<XIcon class="btn-icon" />
					</button>
				</div>

				<form class="modal-form" @submit.prevent="submitCreate">
					<div class="field-group">
						<label for="create-install-name" class="field-label">Installation Name</label>
						<input
							id="create-install-name"
							v-model="createName"
							type="text"
							class="bedrock-input"
							placeholder="Survival World"
							required
							autofocus
						/>
					</div>

					<div class="field-group">
						<label for="create-install-dir" class="field-label">
							Custom Directory Name <span class="label-optional">(optional)</span>
						</label>
						<input
							id="create-install-dir"
							v-model="createDirectoryName"
							type="text"
							class="bedrock-input font-mono-input"
							placeholder="survival-release"
						/>
						<span class="field-hint">
							ASCII-safe folder segment only. Leave blank to auto-generate from name.
						</span>
					</div>

					<div class="field-group">
						<label for="create-install-version" class="field-label">Release Version</label>
						<select
							id="create-install-version"
							v-model="createVersionUuid"
							class="bedrock-select"
						>
							<option
								v-for="opt in createVersionOptions"
								:key="opt.uuid"
								:value="opt.uuid"
							>
								{{ opt.label }}
							</option>
						</select>
					</div>

					<div v-if="createError" class="inline-error" role="alert">
						<TriangleAlertIcon class="error-icon" />
						<div class="error-copy">
							<strong v-if="formatErrorCode(createError)">{{ formatErrorCode(createError) }}</strong>
							<span>{{ formatErrorText(createError) }}</span>
						</div>
					</div>

					<div class="modal-actions">
						<button type="button" class="bedrock-btn" :disabled="submittingCreate" @click="closeCreateModal">
							Cancel
						</button>
						<button type="submit" class="bedrock-btn bedrock-btn-primary" :disabled="submittingCreate">
							<span>{{ submittingCreate ? 'Creating...' : 'Create' }}</span>
						</button>
					</div>
				</form>
			</div>
		</div>

		<div v-if="editingTarget" class="modal-backdrop" @click.self="closeEditModal">
			<div class="modal-dialog bedrock-card" role="dialog" aria-modal="true" aria-labelledby="edit-title">
				<div class="modal-header">
					<h2 id="edit-title" class="modal-title">Edit Installation</h2>
					<button type="button" class="modal-close" aria-label="Close modal" @click="closeEditModal">
						<XIcon class="btn-icon" />
					</button>
				</div>

				<form class="modal-form" @submit.prevent="submitEdit">
					<div class="field-group">
						<label for="edit-install-name" class="field-label">Installation Name</label>
						<input
							id="edit-install-name"
							v-model="editName"
							type="text"
							class="bedrock-input"
							required
							autofocus
						/>
					</div>

					<div class="field-group">
						<label for="edit-install-version" class="field-label">Release Version</label>
						<select
							id="edit-install-version"
							v-model="editVersionUuid"
							class="bedrock-select"
						>
							<option
								v-for="opt in editVersionOptions"
								:key="opt.uuid"
								:value="opt.uuid"
							>
								{{ opt.label }}
							</option>
						</select>
					</div>

					<div class="field-group">
						<span class="field-label">Directory Name</span>
						<div class="readonly-field">
							<code>{{ editingTarget.directory_name }}</code>
						</div>
					</div>

					<div v-if="editError" class="inline-error" role="alert">
						<TriangleAlertIcon class="error-icon" />
						<div class="error-copy">
							<strong v-if="formatErrorCode(editError)">{{ formatErrorCode(editError) }}</strong>
							<span>{{ formatErrorText(editError) }}</span>
						</div>
					</div>

					<div class="modal-actions">
						<button type="button" class="bedrock-btn" :disabled="submittingEdit" @click="closeEditModal">
							Cancel
						</button>
						<button type="submit" class="bedrock-btn bedrock-btn-primary" :disabled="submittingEdit">
							<span>{{ submittingEdit ? 'Saving...' : 'Save Changes' }}</span>
						</button>
					</div>
				</form>
			</div>
		</div>

		<div v-if="deleteTarget" class="modal-backdrop" @click.self="closeDeleteModal">
			<div class="modal-dialog bedrock-card" role="dialog" aria-modal="true" aria-labelledby="delete-title">
				<div class="modal-header">
					<h2 id="delete-title" class="modal-title">Delete Installation</h2>
					<button type="button" class="modal-close" aria-label="Close modal" @click="closeDeleteModal">
						<XIcon class="btn-icon" />
					</button>
				</div>

				<div class="modal-form">
					<p class="delete-copy">
						Remove <strong>{{ deleteTarget.name }}</strong> from your Bedrock installations list?
					</p>

					<label class="checkbox-row">
						<input v-model="deleteFolderData" type="checkbox" class="checkbox-input" />
						<span>
							Also delete installation folder data (<code>{{ deleteTarget.directory_name }}</code>)
						</span>
					</label>

					<div v-if="deleteFolderData" class="inline-warning">
						<TriangleAlertIcon class="error-icon warning-icon" />
						<span>Deleting folder data permanently removes files stored under this installation directory.</span>
					</div>

					<div v-if="deleteError" class="inline-error" role="alert">
						<TriangleAlertIcon class="error-icon" />
						<div class="error-copy">
							<strong v-if="formatErrorCode(deleteError)">{{ formatErrorCode(deleteError) }}</strong>
							<span>{{ formatErrorText(deleteError) }}</span>
						</div>
					</div>

					<div class="modal-actions">
						<button type="button" class="bedrock-btn" :disabled="submittingDelete" @click="closeDeleteModal">
							Cancel
						</button>
						<button
							type="button"
							class="bedrock-btn bedrock-btn-danger"
							:disabled="submittingDelete"
							@click="confirmDelete"
						>
							<TrashIcon class="btn-icon" />
							<span>{{ submittingDelete ? 'Deleting...' : 'Delete' }}</span>
						</button>
					</div>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.installations-view {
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

.view-subtitle code,
.meta-item code,
.readonly-field code,
.checkbox-row code {
	font-family: var(--font-mono, monospace);
	font-size: 0.82rem;
	color: #e6ddd2;
}

.empty-state {
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: center;
	text-align: center;
	gap: 0.65rem;
	padding: 3rem 1.5rem;
}

.empty-icon {
	width: 34px;
	height: 34px;
	color: var(--bedrock-accent);
}

.empty-title {
	margin: 0;
	font-size: 1.15rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.empty-desc {
	margin: 0 0 0.5rem;
	max-width: 420px;
	font-size: 0.9rem;
	color: var(--bedrock-text-secondary);
}

.installations-list {
	display: flex;
	flex-direction: column;
	gap: 0.85rem;
}

.installation-card {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1.25rem;
	padding: 1.15rem 1.25rem;
	flex-wrap: wrap;
	transition: border-color 0.15s ease;
}

.installation-card.is-active {
	border-color: rgba(34, 197, 94, 0.45);
	background-color: #1f221d;
}

.card-main {
	display: flex;
	flex-direction: column;
	gap: 0.45rem;
	min-width: 0;
	flex: 1;
}

.card-title-row {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	flex-wrap: wrap;
}

.card-name {
	margin: 0;
	font-size: 1.08rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.card-meta-row {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	flex-wrap: wrap;
	font-size: 0.8rem;
	color: var(--bedrock-text-secondary);
}

.meta-item {
	display: inline-flex;
	align-items: center;
	gap: 0.35rem;
}

.meta-icon,
.chip-icon {
	width: 14px;
	height: 14px;
}

.meta-divider {
	color: #5e5348;
}

.card-actions {
	display: flex;
	align-items: center;
	gap: 0.5rem;
	flex-shrink: 0;
}

.btn-icon {
	width: 15px;
	height: 15px;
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
	margin-bottom: 1.15rem;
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

.modal-close:hover {
	color: var(--bedrock-text-primary);
	border-color: #4a4037;
}

.modal-form {
	display: flex;
	flex-direction: column;
	gap: 1rem;
}

.field-group {
	display: flex;
	flex-direction: column;
	gap: 0.4rem;
}

.field-label {
	font-size: 0.82rem;
	font-weight: 600;
	color: var(--bedrock-text-primary);
}

.label-optional {
	font-weight: 400;
	color: var(--bedrock-text-secondary);
}

.font-mono-input {
	font-family: var(--font-mono, monospace);
}

.field-hint {
	font-size: 0.76rem;
	color: var(--bedrock-text-secondary);
}

.readonly-field {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	min-height: 38px;
	padding: 0 0.75rem;
	border-radius: 10px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
}

.delete-copy {
	margin: 0;
	font-size: 0.92rem;
	line-height: 1.5;
	color: var(--bedrock-text-secondary);
}

.delete-copy strong {
	color: var(--bedrock-text-primary);
}

.checkbox-row {
	display: flex;
	align-items: flex-start;
	gap: 0.6rem;
	padding: 0.75rem;
	border-radius: 10px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
	font-size: 0.86rem;
	color: var(--bedrock-text-primary);
	cursor: pointer;
}

.checkbox-input {
	margin-top: 0.15rem;
	accent-color: var(--bedrock-danger);
}

.inline-error,
.inline-warning {
	display: flex;
	align-items: flex-start;
	gap: 0.6rem;
	padding: 0.75rem 0.85rem;
	border-radius: 10px;
	font-size: 0.82rem;
}

.inline-error {
	background-color: var(--bedrock-danger-soft);
	border: 1px solid rgba(239, 68, 68, 0.36);
	color: #fecaca;
}

.inline-warning {
	background-color: var(--bedrock-warning-soft);
	border: 1px solid rgba(245, 158, 11, 0.36);
	color: #fde68a;
}

.error-icon {
	width: 16px;
	height: 16px;
	color: var(--bedrock-danger);
	flex-shrink: 0;
	margin-top: 0.1rem;
}

.warning-icon {
	color: var(--bedrock-warning);
}

.error-copy {
	display: flex;
	flex-direction: column;
	gap: 0.12rem;
	word-break: break-word;
}

.modal-actions {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 0.6rem;
	margin-top: 0.25rem;
}
</style>
