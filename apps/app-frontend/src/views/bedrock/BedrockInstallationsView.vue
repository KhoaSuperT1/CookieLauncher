<script setup lang="ts">
import {
	CheckCircleIcon,
	CheckIcon,
	CopyIcon,
	CubeIcon,
	EditIcon,
	FolderOpenIcon,
	ImportIcon,
	LayersIcon,
	MoreHorizontalIcon,
	PlayIcon,
	PlusIcon,
	SearchIcon,
	TrashIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted, ref } from 'vue'

import {
	type BedrockChannel,
	type BedrockErrorPayload,
	type BedrockInstallation,
	type BedrockVersion,
	formatBedrockError,
	formatBedrockImportSummary,
	formatBedrockVersionDisplayName,
	isBedrockErrorPayload,
} from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

const LATEST_RELEASE_UUID = 'latest-release'
const LATEST_PREVIEW_UUID = 'latest-preview'
const LATEST_BETA_UUID = 'latest-beta'
const SYNTHETIC_VERSION_UUIDS = new Set([
	LATEST_RELEASE_UUID,
	LATEST_PREVIEW_UUID,
	LATEST_BETA_UUID,
])

const store = useBedrockStore()

const searchQuery = ref('')
const sortBy = ref<'latest' | 'name'>('latest')
const showReleases = ref(true)
const showPreviews = ref(true)
const showBetas = ref(true)
const installedOnly = ref(false)
const openMenuId = ref<string | null>(null)
const actionError = ref<BedrockErrorPayload | string | null>(null)
const importSuccessMessage = ref<string | null>(null)
const duplicatingId = ref<string | null>(null)

const showCreateModal = ref(false)
const createName = ref('')
const createDirectoryName = ref('')
const createVersionUuid = ref(LATEST_RELEASE_UUID)
const createVersionSearch = ref('')
const createShowReleases = ref(true)
const createShowPreviews = ref(true)
const createShowBetas = ref(true)
const createInstalledOnly = ref(false)
const createError = ref<BedrockErrorPayload | string | null>(null)
const submittingCreate = ref(false)

const editingTarget = ref<BedrockInstallation | null>(null)
const editName = ref('')
const editVersionUuid = ref(LATEST_RELEASE_UUID)
const editVersionSearch = ref('')
const editShowReleases = ref(true)
const editShowPreviews = ref(true)
const editShowBetas = ref(true)
const editInstalledOnly = ref(false)
const editError = ref<BedrockErrorPayload | string | null>(null)
const submittingEdit = ref(false)

const deleteTarget = ref<BedrockInstallation | null>(null)
const deleteFolderData = ref(false)
const deleteError = ref<BedrockErrorPayload | string | null>(null)
const submittingDelete = ref(false)

const concreteVersions = computed(() =>
	store.versions.value.filter((item) => !SYNTHETIC_VERSION_UUIDS.has(item.uuid)),
)

const isLaunching = computed(() => store.launchingInstallationId.value !== null)
const isBusy = computed(() => isLaunching.value || store.importingContent.value)

const defaultVersionUuid = computed(
	() =>
		store.selectedInstallation.value?.version_uuid ??
		store.installations.value[0]?.version_uuid ??
		LATEST_RELEASE_UUID,
)

interface PickerOption {
	uuid: string
	label: string
	resolvedLabel: string | null
	channel: BedrockChannel
	isInstalled: boolean
	isLatest: boolean
}

function getSyntheticTitle(uuid: string): string | null {
	if (uuid === LATEST_RELEASE_UUID) {
		return 'Latest Release'
	}
	if (uuid === LATEST_PREVIEW_UUID) {
		return 'Latest Preview'
	}
	if (uuid === LATEST_BETA_UUID) {
		return 'Latest Beta'
	}
	return null
}

function getSyntheticChannel(uuid: string): BedrockChannel {
	if (uuid === LATEST_PREVIEW_UUID) {
		return 'preview'
	}
	if (uuid === LATEST_BETA_UUID) {
		return 'beta'
	}
	return 'release'
}

function resolveVersionInfo(versionUuid: string): {
	label: string
	concrete: BedrockVersion | null
	channel: BedrockChannel
	isInstalled: boolean
} {
	const syntheticTitle = getSyntheticTitle(versionUuid)
	const concrete = store.resolveEffectiveVersion(versionUuid)
	const channel = syntheticTitle ? getSyntheticChannel(versionUuid) : (concrete?.channel ?? 'release')
	const label = syntheticTitle
		? concrete
			? `${syntheticTitle} • ${formatBedrockVersionDisplayName(concrete)}`
			: syntheticTitle
		: concrete
			? formatBedrockVersionDisplayName(concrete)
			: 'Release'
	return {
		label,
		concrete,
		channel,
		isInstalled: concrete?.status === 'installed',
	}
}

function isChannelAllowed(
	channel: BedrockChannel,
	releases: boolean,
	previews: boolean,
	betas: boolean,
): boolean {
	if (channel === 'preview') {
		return previews
	}
	if (channel === 'beta') {
		return betas
	}
	return releases
}

function buildPickerOptions(
	selectedUuid: string,
	query: string,
	releases: boolean,
	previews: boolean,
	betas: boolean,
	onlyInstalled: boolean,
): PickerOption[] {
	const all: PickerOption[] = []
	const seen = new Set<string>()
	const syntheticEntries: Array<{ uuid: string; title: string; channel: BedrockChannel }> = [
		{ uuid: LATEST_RELEASE_UUID, title: 'Latest Release', channel: 'release' },
		{ uuid: LATEST_PREVIEW_UUID, title: 'Latest Preview', channel: 'preview' },
		{ uuid: LATEST_BETA_UUID, title: 'Latest Beta', channel: 'beta' },
	]

	for (const entry of syntheticEntries) {
		const target = store.resolveEffectiveVersion(entry.uuid)
		all.push({
			uuid: entry.uuid,
			label: entry.title,
			resolvedLabel: target ? formatBedrockVersionDisplayName(target) : null,
			channel: entry.channel,
			isInstalled: target?.status === 'installed',
			isLatest: true,
		})
		seen.add(entry.uuid)
	}

	for (const version of concreteVersions.value) {
		if (seen.has(version.uuid)) {
			continue
		}
		seen.add(version.uuid)
		all.push({
			uuid: version.uuid,
			label: formatBedrockVersionDisplayName(version),
			resolvedLabel: null,
			channel: version.channel,
			isInstalled: version.status === 'installed',
			isLatest: false,
		})
	}

	if (selectedUuid && !seen.has(selectedUuid)) {
		all.push({
			uuid: selectedUuid,
			label: 'Saved version',
			resolvedLabel: null,
			channel: 'release',
			isInstalled: false,
			isLatest: false,
		})
	}

	const needle = query.trim().toLowerCase()
	return all.filter((opt) => {
		if (!isChannelAllowed(opt.channel, releases, previews, betas)) {
			return false
		}
		if (onlyInstalled && !opt.isInstalled) {
			return false
		}
		if (needle.length === 0) {
			return true
		}
		return (
			opt.label.toLowerCase().includes(needle) ||
			(opt.resolvedLabel?.toLowerCase().includes(needle) ?? false) ||
			opt.channel.toLowerCase().includes(needle)
		)
	})
}

const createPickerOptions = computed(() =>
	buildPickerOptions(
		createVersionUuid.value,
		createVersionSearch.value,
		createShowReleases.value,
		createShowPreviews.value,
		createShowBetas.value,
		createInstalledOnly.value,
	),
)

const editPickerOptions = computed(() =>
	buildPickerOptions(
		editVersionUuid.value,
		editVersionSearch.value,
		editShowReleases.value,
		editShowPreviews.value,
		editShowBetas.value,
		editInstalledOnly.value,
	),
)

const filteredInstallations = computed(() => {
	const needle = searchQuery.value.trim().toLowerCase()
	const list = store.installations.value.filter((item) => {
		const info = resolveVersionInfo(item.version_uuid)
		if (!isChannelAllowed(info.channel, showReleases.value, showPreviews.value, showBetas.value)) {
			return false
		}
		if (installedOnly.value && !info.isInstalled) {
			return false
		}
		if (needle.length === 0) {
			return true
		}
		return (
			item.name.toLowerCase().includes(needle) ||
			info.label.toLowerCase().includes(needle) ||
			item.directory_name.toLowerCase().includes(needle)
		)
	})

	return [...list].sort((a, b) => {
		if (sortBy.value === 'name') {
			return a.name.localeCompare(b.name)
		}
		const aTime = a.last_played_at ? Date.parse(a.last_played_at) : 0
		const bTime = b.last_played_at ? Date.parse(b.last_played_at) : 0
		if (bTime !== aTime) {
			return bTime - aTime
		}
		return a.name.localeCompare(b.name)
	})
})

const hasActiveFilters = computed(
	() =>
		searchQuery.value.trim().length > 0 ||
		!showReleases.value ||
		!showPreviews.value ||
		!showBetas.value ||
		installedOnly.value,
)

function formatChannelLabel(channel: BedrockChannel): string {
	if (channel === 'preview') {
		return 'Preview'
	}
	if (channel === 'beta') {
		return 'Beta'
	}
	return 'Release'
}

function formatErrorCode(value: BedrockErrorPayload | string | null): string | null {
	return isBedrockErrorPayload(value) ? value.code : null
}

function formatErrorText(value: BedrockErrorPayload | string | null): string | null {
	return value ? formatBedrockError(value) : null
}

function resetFilters() {
	searchQuery.value = ''
	showReleases.value = true
	showPreviews.value = true
	showBetas.value = true
	installedOnly.value = false
}

function toggleMoreMenu(id: string) {
	openMenuId.value = openMenuId.value === id ? null : id
}

function handleDocumentPointerDown(event: PointerEvent) {
	if (!openMenuId.value) {
		return
	}
	const target = event.target as Element | null
	if (target && !target.closest('.more-menu-wrap')) {
		openMenuId.value = null
	}
}

async function handlePlay(item: BedrockInstallation) {
	if (isBusy.value) {
		return
	}
	openMenuId.value = null
	actionError.value = null
	importSuccessMessage.value = null
	const outcome = await store.playInstallation(item.id)
	if (outcome.error) {
		actionError.value = outcome.error
	}
}

function handleOpenFolder(item: BedrockInstallation) {
	openMenuId.value = null
	void store.openDataFolder(`installation:${item.id}`)
}

async function handleImportContent(item: BedrockInstallation) {
	if (isBusy.value) {
		return
	}
	openMenuId.value = null
	actionError.value = null
	importSuccessMessage.value = null
	const outcome = await store.pickAndImportContent(item.id)
	if (outcome.cancelled) {
		return
	}
	if (outcome.result) {
		importSuccessMessage.value = formatBedrockImportSummary(outcome.result, item.name)
	} else {
		actionError.value = outcome.error ?? 'Failed to import content.'
	}
}

async function handleDuplicate(item: BedrockInstallation) {
	if (duplicatingId.value !== null) {
		return
	}
	openMenuId.value = null
	actionError.value = null
	duplicatingId.value = item.id
	try {
		const outcome = await store.createInstallation({
			name: `${item.name} Copy`,
			version_uuid: item.version_uuid,
		})
		if (!outcome.installation) {
			actionError.value = outcome.error ?? 'Failed to duplicate installation.'
		}
	} finally {
		duplicatingId.value = null
	}
}

function openCreateModal() {
	openMenuId.value = null
	createName.value = ''
	createDirectoryName.value = ''
	createVersionUuid.value = defaultVersionUuid.value
	createVersionSearch.value = ''
	createShowReleases.value = true
	createShowPreviews.value = true
	createShowBetas.value = true
	createInstalledOnly.value = false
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
	openMenuId.value = null
	editingTarget.value = installation
	editName.value = installation.name
	editVersionUuid.value = installation.version_uuid
	editVersionSearch.value = ''
	editShowReleases.value = true
	editShowPreviews.value = true
	editShowBetas.value = true
	editInstalledOnly.value = false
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
	openMenuId.value = null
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
	if (openMenuId.value) {
		openMenuId.value = null
	} else if (showCreateModal.value) {
		closeCreateModal()
	} else if (editingTarget.value) {
		closeEditModal()
	} else if (deleteTarget.value) {
		closeDeleteModal()
	}
}

onMounted(() => {
	window.addEventListener('keydown', handleEscapeKey)
	document.addEventListener('pointerdown', handleDocumentPointerDown)
})

onUnmounted(() => {
	window.removeEventListener('keydown', handleEscapeKey)
	document.removeEventListener('pointerdown', handleDocumentPointerDown)
})
</script>

<template>
	<div class="installations-page">
		<section class="filter-toolbar" aria-label="Installation filters">
			<div class="toolbar-col">
				<label for="installations-search" class="toolbar-label">Search</label>
				<div class="search-wrap">
					<SearchIcon class="search-icon" aria-hidden="true" />
					<input
						id="installations-search"
						v-model="searchQuery"
						type="search"
						class="bedrock-input search-input"
						placeholder="Search installations..."
					/>
					<button
						v-if="searchQuery.length > 0"
						type="button"
						class="search-clear"
						aria-label="Clear search"
						@click="searchQuery = ''"
					>
						<XIcon class="btn-icon" aria-hidden="true" />
					</button>
				</div>
			</div>

			<div class="toolbar-divider" aria-hidden="true"></div>

			<div class="toolbar-col">
				<label for="installations-sort" class="toolbar-label">Sort By</label>
				<select id="installations-sort" v-model="sortBy" class="bedrock-select">
					<option value="latest">Latest Played</option>
					<option value="name">Name</option>
				</select>
			</div>

			<div class="toolbar-divider" aria-hidden="true"></div>

			<div class="toolbar-col">
				<span class="toolbar-label">Filters</span>
				<div class="chip-strip" role="group" aria-label="Filter installations">
					<button
						type="button"
						class="bedrock-filter-chip"
						:class="{ 'is-active': showReleases }"
						:aria-pressed="showReleases"
						@click="showReleases = !showReleases"
					>
						Releases
					</button>
					<button
						type="button"
						class="bedrock-filter-chip"
						:class="{ 'is-active': showPreviews }"
						:aria-pressed="showPreviews"
						@click="showPreviews = !showPreviews"
					>
						Previews
					</button>
					<button
						type="button"
						class="bedrock-filter-chip"
						:class="{ 'is-active': showBetas }"
						:aria-pressed="showBetas"
						@click="showBetas = !showBetas"
					>
						Betas
					</button>
					<button
						type="button"
						class="bedrock-filter-chip"
						:class="{ 'is-active': installedOnly }"
						:aria-pressed="installedOnly"
						@click="installedOnly = !installedOnly"
					>
						Installed
					</button>
				</div>
			</div>
		</section>

		<div class="list-workspace">
			<div class="action-strip">
				<button type="button" class="bedrock-btn bedrock-btn-primary" @click="openCreateModal">
					<PlusIcon class="btn-icon" aria-hidden="true" />
					<span>New installation</span>
				</button>
			</div>

			<div v-if="actionError" class="inline-banner" role="alert">
				<TriangleAlertIcon class="banner-icon" aria-hidden="true" />
				<div class="banner-copy">
					<strong v-if="formatErrorCode(actionError)">{{ formatErrorCode(actionError) }}</strong>
					<span>{{ formatErrorText(actionError) }}</span>
				</div>
				<button
					type="button"
					class="banner-close"
					aria-label="Dismiss error"
					@click="actionError = null"
				>
					<XIcon class="btn-icon" aria-hidden="true" />
				</button>
			</div>

			<div v-if="importSuccessMessage" class="inline-banner is-success" role="status">
				<CheckCircleIcon class="banner-icon" aria-hidden="true" />
				<div class="banner-copy">
					<span>{{ importSuccessMessage }}</span>
				</div>
				<button
					type="button"
					class="banner-close"
					aria-label="Dismiss message"
					@click="importSuccessMessage = null"
				>
					<XIcon class="btn-icon" aria-hidden="true" />
				</button>
			</div>

			<div
				v-if="store.loading.value && store.installations.value.length === 0"
				class="bedrock-card empty-panel"
			>
				<LayersIcon class="empty-icon" aria-hidden="true" />
				<p class="empty-title">Loading installations...</p>
			</div>

			<div v-else-if="filteredInstallations.length === 0" class="bedrock-card empty-panel">
				<LayersIcon class="empty-icon" aria-hidden="true" />
				<h2 class="empty-title">
					{{ hasActiveFilters ? 'No matching installations' : 'No installations yet' }}
				</h2>
				<button v-if="hasActiveFilters" type="button" class="bedrock-btn" @click="resetFilters">
					<span>Reset filters</span>
				</button>
				<button
					v-else
					type="button"
					class="bedrock-btn bedrock-btn-primary"
					@click="openCreateModal"
				>
					<PlusIcon class="btn-icon" aria-hidden="true" />
					<span>New installation</span>
				</button>
			</div>

			<div v-else class="bedrock-card rows-frame">
				<article
					v-for="item in filteredInstallations"
					:key="item.id"
					class="installation-row"
					:class="{
						'is-selected': store.selectedInstallationId.value === item.id,
						'is-menu-open': openMenuId === item.id,
					}"
				>
					<button
						type="button"
						class="row-main-btn"
						@click="store.selectInstallation(item.id)"
					>
						<span
							class="row-icon-tile"
							:class="{ 'is-installed': resolveVersionInfo(item.version_uuid).isInstalled }"
							aria-hidden="true"
						>
							<CubeIcon class="row-cube-icon" />
						</span>

						<div class="row-copy">
							<div class="row-title-line">
								<span class="row-name">{{ item.name }}</span>
								<span
									v-if="resolveVersionInfo(item.version_uuid).channel !== 'release'"
									class="bedrock-badge bedrock-badge-channel"
								>
									{{ formatChannelLabel(resolveVersionInfo(item.version_uuid).channel) }}
								</span>
								<span
									v-if="store.importingInstallationId.value === item.id"
									class="bedrock-badge bedrock-badge-amber"
								>
									Importing...
								</span>
								<span
									v-if="store.selectedInstallationId.value === item.id"
									class="bedrock-badge bedrock-badge-amber"
								>
									Active
								</span>
							</div>

							<div class="row-meta-line">
								<span class="row-version">{{ resolveVersionInfo(item.version_uuid).label }}</span>
								<template v-if="resolveVersionInfo(item.version_uuid).isInstalled">
									<span class="row-sep" aria-hidden="true">&middot;</span>
									<span class="row-status">
										<span class="bedrock-dot bedrock-dot-amber" aria-hidden="true"></span>
										<span>Installed</span>
									</span>
								</template>
								<span class="row-sep" aria-hidden="true">&middot;</span>
								<code class="row-dir">{{ item.directory_name }}</code>
							</div>
						</div>
					</button>

					<div class="row-actions">
						<button
							type="button"
							class="bedrock-btn bedrock-btn-primary"
							:disabled="isBusy"
							:aria-label="`Play ${item.name}`"
							@click="handlePlay(item)"
						>
							<PlayIcon class="btn-icon" aria-hidden="true" />
							<span>Play</span>
						</button>

						<button
							type="button"
							class="bedrock-btn bedrock-btn-icon"
							:aria-label="`Open folder for ${item.name}`"
							title="Open installation folder"
							@click="handleOpenFolder(item)"
						>
							<FolderOpenIcon class="btn-icon" aria-hidden="true" />
						</button>

						<div class="more-menu-wrap">
							<button
								type="button"
								class="bedrock-btn bedrock-btn-icon"
								:aria-expanded="openMenuId === item.id"
								aria-haspopup="menu"
								:aria-label="`More actions for ${item.name}`"
								@click="toggleMoreMenu(item.id)"
							>
								<MoreHorizontalIcon class="btn-icon" aria-hidden="true" />
							</button>

							<div v-if="openMenuId === item.id" class="more-popover" role="menu">
								<button
									type="button"
									role="menuitem"
									class="menu-item"
									:disabled="isBusy"
									@click="handleImportContent(item)"
								>
									<ImportIcon class="btn-icon" aria-hidden="true" />
									<span>{{ store.importingInstallationId.value === item.id ? 'Importing...' : 'Import World / Pack' }}</span>
								</button>
								<button
									type="button"
									role="menuitem"
									class="menu-item"
									:disabled="isBusy"
									@click="openEditModal(item)"
								>
									<EditIcon class="btn-icon" aria-hidden="true" />
									<span>Edit</span>
								</button>
								<button
									type="button"
									role="menuitem"
									class="menu-item"
									:disabled="isBusy || duplicatingId === item.id"
									@click="handleDuplicate(item)"
								>
									<CopyIcon class="btn-icon" aria-hidden="true" />
									<span>Duplicate</span>
								</button>
								<div class="menu-divider"></div>
								<button
									type="button"
									role="menuitem"
									class="menu-item is-danger"
									:disabled="isBusy"
									@click="openDeleteModal(item)"
								>
									<TrashIcon class="btn-icon" aria-hidden="true" />
									<span>Delete</span>
								</button>
							</div>
						</div>
					</div>
				</article>
			</div>
		</div>

		<div v-if="showCreateModal" class="modal-backdrop" @click.self="closeCreateModal">
			<div
				class="modal-dialog bedrock-card"
				role="dialog"
				aria-modal="true"
				aria-labelledby="create-title"
			>
				<div class="modal-header">
					<h2 id="create-title" class="modal-title">Create Installation</h2>
					<button
						type="button"
						class="modal-close"
						aria-label="Close modal"
						@click="closeCreateModal"
					>
						<XIcon class="btn-icon" aria-hidden="true" />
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
						<span class="field-label">Version</span>
						<div class="picker-search-wrap">
							<SearchIcon class="picker-search-icon" aria-hidden="true" />
							<input
								v-model="createVersionSearch"
								type="search"
								class="bedrock-input picker-search-input"
								placeholder="Search versions..."
								aria-label="Search versions"
							/>
						</div>
						<div class="chip-strip" role="group" aria-label="Filter versions">
							<button
								type="button"
								class="bedrock-filter-chip"
								:class="{ 'is-active': createShowReleases }"
								:aria-pressed="createShowReleases"
								@click="createShowReleases = !createShowReleases"
							>
								Releases
							</button>
							<button
								type="button"
								class="bedrock-filter-chip"
								:class="{ 'is-active': createShowPreviews }"
								:aria-pressed="createShowPreviews"
								@click="createShowPreviews = !createShowPreviews"
							>
								Previews
							</button>
							<button
								type="button"
								class="bedrock-filter-chip"
								:class="{ 'is-active': createShowBetas }"
								:aria-pressed="createShowBetas"
								@click="createShowBetas = !createShowBetas"
							>
								Betas
							</button>
							<button
								type="button"
								class="bedrock-filter-chip"
								:class="{ 'is-active': createInstalledOnly }"
								:aria-pressed="createInstalledOnly"
								@click="createInstalledOnly = !createInstalledOnly"
							>
								Installed
							</button>
						</div>

						<div class="version-picker-list" role="listbox" aria-label="Bedrock versions">
							<div v-if="createPickerOptions.length === 0" class="picker-empty">
								No matching versions
							</div>
							<button
								v-for="opt in createPickerOptions"
								:key="opt.uuid"
								type="button"
								role="option"
								:aria-selected="createVersionUuid === opt.uuid"
								class="picker-option"
								:class="{ 'is-selected': createVersionUuid === opt.uuid }"
								@click="createVersionUuid = opt.uuid"
							>
								<span class="picker-option-title">{{ opt.label }}</span>
								<span class="picker-option-meta">
									<span v-if="opt.isLatest && opt.resolvedLabel" class="picker-resolved">
										{{ opt.resolvedLabel }}
									</span>
									<span
										v-if="!opt.isLatest && opt.channel !== 'release'"
										class="bedrock-badge bedrock-badge-channel"
									>
										{{ formatChannelLabel(opt.channel) }}
									</span>
									<span v-if="opt.isInstalled" class="bedrock-badge bedrock-badge-amber">
										Installed
									</span>
									<CheckIcon
										v-if="createVersionUuid === opt.uuid"
										class="picker-check"
										aria-hidden="true"
									/>
								</span>
							</button>
						</div>
					</div>

					<div class="field-group">
						<label for="create-install-dir" class="field-label">
							Directory Name <span class="label-optional">(optional)</span>
						</label>
						<input
							id="create-install-dir"
							v-model="createDirectoryName"
							type="text"
							class="bedrock-input mono-input"
							placeholder="survival-world"
						/>
					</div>

					<div v-if="createError" class="inline-banner is-compact" role="alert">
						<TriangleAlertIcon class="banner-icon" aria-hidden="true" />
						<div class="banner-copy">
							<strong v-if="formatErrorCode(createError)">{{ formatErrorCode(createError) }}</strong>
							<span>{{ formatErrorText(createError) }}</span>
						</div>
					</div>

					<div class="modal-actions">
						<button
							type="button"
							class="bedrock-btn"
							:disabled="submittingCreate"
							@click="closeCreateModal"
						>
							Cancel
						</button>
						<button
							type="submit"
							class="bedrock-btn bedrock-btn-primary"
							:disabled="submittingCreate"
						>
							<span>{{ submittingCreate ? 'Creating...' : 'Create' }}</span>
						</button>
					</div>
				</form>
			</div>
		</div>

		<div v-if="editingTarget" class="modal-backdrop" @click.self="closeEditModal">
			<div
				class="modal-dialog bedrock-card"
				role="dialog"
				aria-modal="true"
				aria-labelledby="edit-title"
			>
				<div class="modal-header">
					<h2 id="edit-title" class="modal-title">Edit Installation</h2>
					<button
						type="button"
						class="modal-close"
						aria-label="Close modal"
						@click="closeEditModal"
					>
						<XIcon class="btn-icon" aria-hidden="true" />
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
						<span class="field-label">Version</span>
						<div class="picker-search-wrap">
							<SearchIcon class="picker-search-icon" aria-hidden="true" />
							<input
								v-model="editVersionSearch"
								type="search"
								class="bedrock-input picker-search-input"
								placeholder="Search versions..."
								aria-label="Search versions"
							/>
						</div>
						<div class="chip-strip" role="group" aria-label="Filter versions">
							<button
								type="button"
								class="bedrock-filter-chip"
								:class="{ 'is-active': editShowReleases }"
								:aria-pressed="editShowReleases"
								@click="editShowReleases = !editShowReleases"
							>
								Releases
							</button>
							<button
								type="button"
								class="bedrock-filter-chip"
								:class="{ 'is-active': editShowPreviews }"
								:aria-pressed="editShowPreviews"
								@click="editShowPreviews = !editShowPreviews"
							>
								Previews
							</button>
							<button
								type="button"
								class="bedrock-filter-chip"
								:class="{ 'is-active': editShowBetas }"
								:aria-pressed="editShowBetas"
								@click="editShowBetas = !editShowBetas"
							>
								Betas
							</button>
							<button
								type="button"
								class="bedrock-filter-chip"
								:class="{ 'is-active': editInstalledOnly }"
								:aria-pressed="editInstalledOnly"
								@click="editInstalledOnly = !editInstalledOnly"
							>
								Installed
							</button>
						</div>

						<div class="version-picker-list" role="listbox" aria-label="Bedrock versions">
							<div v-if="editPickerOptions.length === 0" class="picker-empty">
								No matching versions
							</div>
							<button
								v-for="opt in editPickerOptions"
								:key="opt.uuid"
								type="button"
								role="option"
								:aria-selected="editVersionUuid === opt.uuid"
								class="picker-option"
								:class="{ 'is-selected': editVersionUuid === opt.uuid }"
								@click="editVersionUuid = opt.uuid"
							>
								<span class="picker-option-title">{{ opt.label }}</span>
								<span class="picker-option-meta">
									<span v-if="opt.isLatest && opt.resolvedLabel" class="picker-resolved">
										{{ opt.resolvedLabel }}
									</span>
									<span
										v-if="!opt.isLatest && opt.channel !== 'release'"
										class="bedrock-badge bedrock-badge-channel"
									>
										{{ formatChannelLabel(opt.channel) }}
									</span>
									<span v-if="opt.isInstalled" class="bedrock-badge bedrock-badge-amber">
										Installed
									</span>
									<CheckIcon
										v-if="editVersionUuid === opt.uuid"
										class="picker-check"
										aria-hidden="true"
									/>
								</span>
							</button>
						</div>
					</div>

					<div class="field-group">
						<span class="field-label">Directory Name</span>
						<div class="readonly-field">
							<code>{{ editingTarget.directory_name }}</code>
						</div>
					</div>

					<div v-if="editError" class="inline-banner is-compact" role="alert">
						<TriangleAlertIcon class="banner-icon" aria-hidden="true" />
						<div class="banner-copy">
							<strong v-if="formatErrorCode(editError)">{{ formatErrorCode(editError) }}</strong>
							<span>{{ formatErrorText(editError) }}</span>
						</div>
					</div>

					<div class="modal-actions">
						<button
							type="button"
							class="bedrock-btn"
							:disabled="submittingEdit"
							@click="closeEditModal"
						>
							Cancel
						</button>
						<button
							type="submit"
							class="bedrock-btn bedrock-btn-primary"
							:disabled="submittingEdit"
						>
							<span>{{ submittingEdit ? 'Saving...' : 'Save Changes' }}</span>
						</button>
					</div>
				</form>
			</div>
		</div>

		<div v-if="deleteTarget" class="modal-backdrop" @click.self="closeDeleteModal">
			<div
				class="modal-dialog modal-sm bedrock-card"
				role="dialog"
				aria-modal="true"
				aria-labelledby="delete-title"
			>
				<div class="modal-header">
					<h2 id="delete-title" class="modal-title">Delete Installation</h2>
					<button
						type="button"
						class="modal-close"
						aria-label="Close modal"
						@click="closeDeleteModal"
					>
						<XIcon class="btn-icon" aria-hidden="true" />
					</button>
				</div>

				<div class="modal-form">
					<p class="delete-copy">
						Delete <strong>{{ deleteTarget.name }}</strong>?
					</p>

					<div class="switch-row" @click="deleteFolderData = !deleteFolderData">
						<span class="switch-copy">
							Delete folder data (<code>{{ deleteTarget.directory_name }}</code>)
						</span>
						<button
							type="button"
							role="switch"
							:aria-checked="deleteFolderData"
							aria-label="Delete folder data"
							class="bedrock-switch"
							:class="{ 'is-checked': deleteFolderData }"
							@click.stop="deleteFolderData = !deleteFolderData"
						>
							<span class="bedrock-switch-thumb" aria-hidden="true"></span>
						</button>
					</div>

					<div v-if="deleteError" class="inline-banner is-compact" role="alert">
						<TriangleAlertIcon class="banner-icon" aria-hidden="true" />
						<div class="banner-copy">
							<strong v-if="formatErrorCode(deleteError)">{{ formatErrorCode(deleteError) }}</strong>
							<span>{{ formatErrorText(deleteError) }}</span>
						</div>
					</div>

					<div class="modal-actions">
						<button
							type="button"
							class="bedrock-btn"
							:disabled="submittingDelete"
							@click="closeDeleteModal"
						>
							Cancel
						</button>
						<button
							type="button"
							class="bedrock-btn bedrock-btn-danger"
							:disabled="submittingDelete"
							@click="confirmDelete"
						>
							<TrashIcon class="btn-icon" aria-hidden="true" />
							<span>{{ submittingDelete ? 'Deleting...' : 'Delete' }}</span>
						</button>
					</div>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.installations-page {
	display: flex;
	flex-direction: column;
	flex: 1;
	min-height: 0;
}

.filter-toolbar {
	display: grid;
	grid-template-columns: minmax(200px, 1fr) 1px minmax(150px, 0.45fr) 1px auto;
	align-items: center;
	min-height: 82px;
	padding: 0.75rem 1.5rem;
	gap: 1rem;
	background-color: var(--bedrock-header);
	backdrop-filter: blur(12px);
	border-bottom: 1px solid var(--bedrock-border);
	flex-shrink: 0;
}

.toolbar-col {
	display: flex;
	flex-direction: column;
	gap: 0.4rem;
	min-width: 0;
}

.toolbar-label {
	font-size: 0.7rem;
	font-weight: 700;
	letter-spacing: 0.05em;
	text-transform: uppercase;
	color: var(--bedrock-text-secondary);
}

.toolbar-divider {
	width: 1px;
	height: 44px;
	background-color: var(--bedrock-border);
}

.search-wrap {
	position: relative;
	display: flex;
	align-items: center;
}

.search-icon {
	position: absolute;
	left: 11px;
	width: 15px;
	height: 15px;
	color: var(--bedrock-text-secondary);
	pointer-events: none;
}

.search-input {
	padding-left: 34px;
	padding-right: 32px;
}

.search-clear {
	position: absolute;
	right: 6px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 24px;
	height: 24px;
	border: none;
	border-radius: 6px;
	background: transparent;
	color: var(--bedrock-text-secondary);
	cursor: pointer;
}

.search-clear:hover {
	color: var(--bedrock-text-primary);
}

.chip-strip {
	display: flex;
	align-items: center;
	gap: 0.4rem;
	flex-wrap: wrap;
}

.list-workspace {
	display: flex;
	flex-direction: column;
	gap: 1rem;
	padding: 1.25rem 1.5rem 1.75rem;
	max-width: 1120px;
	width: 100%;
	margin: 0 auto;
}

.action-strip {
	display: flex;
	align-items: center;
	justify-content: flex-start;
}

.inline-banner {
	display: flex;
	align-items: center;
	gap: 0.65rem;
	padding: 0.7rem 0.9rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-danger-border);
	background-color: var(--bedrock-danger-soft);
	color: var(--bedrock-danger-text);
	font-size: 0.8rem;
}

.inline-banner.is-compact {
	padding: 0.6rem 0.75rem;
}

.inline-banner.is-success {
	border-color: var(--bedrock-brand-border);
	background-color: var(--bedrock-brand-soft);
	color: var(--bedrock-brand-hover);
}

.inline-banner.is-success .banner-close {
	color: var(--bedrock-brand-hover);
}

.banner-icon {
	width: 15px;
	height: 15px;
	flex-shrink: 0;
}

.banner-copy {
	display: flex;
	flex-direction: column;
	gap: 0.1rem;
	flex: 1;
	min-width: 0;
}

.banner-close {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 26px;
	height: 26px;
	border: none;
	border-radius: 6px;
	background: transparent;
	color: var(--bedrock-danger-text);
	cursor: pointer;
}

.empty-panel {
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: center;
	text-align: center;
	gap: 0.75rem;
	padding: 3rem 1.5rem;
}

.empty-icon {
	width: 34px;
	height: 34px;
	color: var(--bedrock-brand);
}

.empty-title {
	margin: 0;
	font-size: 1.04rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.rows-frame {
	display: flex;
	flex-direction: column;
	overflow: visible;
}

.installation-row {
	position: relative;
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	padding: 0.8rem 1rem;
	border-bottom: 1px solid var(--bedrock-border);
	transition: background-color 150ms ease;
}

.installation-row:first-child {
	border-radius: 13px 13px 0 0;
}

.installation-row:last-child {
	border-bottom: none;
	border-radius: 0 0 13px 13px;
}

.installation-row:only-child {
	border-radius: 13px;
}

.installation-row:hover,
.installation-row:focus-within,
.installation-row.is-menu-open {
	background-color: var(--bedrock-surface-soft);
}

.installation-row.is-selected {
	background-color: var(--bedrock-surface-elevated);
}

.row-main-btn {
	display: flex;
	align-items: center;
	gap: 0.85rem;
	flex: 1;
	min-width: 0;
	padding: 0.1rem 0;
	border: none;
	background: transparent;
	color: inherit;
	text-align: left;
	cursor: pointer;
}

.row-icon-tile {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 40px;
	height: 40px;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-secondary);
	flex-shrink: 0;
}

.row-icon-tile.is-installed {
	border-color: var(--bedrock-brand-border);
	background-color: var(--bedrock-brand-soft);
	color: var(--bedrock-brand-hover);
}

.row-cube-icon {
	width: 20px;
	height: 20px;
}

.row-copy {
	display: flex;
	flex-direction: column;
	gap: 0.25rem;
	min-width: 0;
	flex: 1;
}

.row-title-line {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-wrap: wrap;
}

.row-name {
	font-size: 0.94rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.row-meta-line {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-wrap: wrap;
	font-size: 0.78rem;
	color: var(--bedrock-text-secondary);
}

.row-version {
	font-weight: 600;
	color: var(--bedrock-text-default);
}

.row-sep {
	color: var(--bedrock-text-secondary);
}

.row-status {
	display: inline-flex;
	align-items: center;
	gap: 0.32rem;
}

.row-dir {
	font-family: var(--font-mono, monospace);
	font-size: 0.74rem;
	color: var(--bedrock-text-secondary);
}

.row-actions {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-shrink: 0;
}

.more-menu-wrap {
	position: relative;
}

.more-popover {
	position: absolute;
	top: calc(100% + 6px);
	right: 0;
	z-index: 40;
	min-width: 196px;
	padding: 0.35rem;
	border-radius: 12px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface);
	box-shadow: var(--bedrock-shadow-popover);
}

.menu-item {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	width: 100%;
	padding: 0.52rem 0.65rem;
	border: none;
	border-radius: 8px;
	background: transparent;
	color: var(--bedrock-text-default);
	font-size: 0.82rem;
	font-weight: 600;
	text-align: left;
	cursor: pointer;
	transition: background-color 140ms ease;
}

.menu-item:hover:not(:disabled) {
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-primary);
}

.menu-item:disabled {
	opacity: 0.5;
	cursor: not-allowed;
}

.menu-item.is-danger {
	color: var(--bedrock-danger-text);
}

.menu-item.is-danger:hover:not(:disabled) {
	background-color: var(--bedrock-danger-soft);
}

.menu-divider {
	height: 1px;
	margin: 0.25rem 0.2rem;
	background-color: var(--bedrock-border);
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
	max-width: 580px;
	max-height: calc(100vh - 2.5rem);
	display: flex;
	flex-direction: column;
	padding: 1.35rem;
	box-shadow: var(--bedrock-shadow-modal);
	overflow-y: auto;
}

.modal-dialog.modal-sm {
	max-width: 460px;
}

.modal-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	margin-bottom: 1.05rem;
}

.modal-title {
	margin: 0;
	font-size: 1.12rem;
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
	transition:
		background-color 150ms ease,
		color 150ms ease;
}

.modal-close:hover {
	background-color: var(--bedrock-border);
	color: var(--bedrock-text-primary);
}

.modal-form {
	display: flex;
	flex-direction: column;
	gap: 1rem;
}

.field-group {
	display: flex;
	flex-direction: column;
	gap: 0.45rem;
}

.field-label {
	font-size: 0.78rem;
	font-weight: 600;
	color: var(--bedrock-text-default);
}

.label-optional {
	font-weight: 500;
	color: var(--bedrock-text-secondary);
}

.mono-input {
	font-family: var(--font-mono, monospace);
}

.picker-search-wrap {
	position: relative;
}

.picker-search-icon {
	position: absolute;
	left: 11px;
	top: 50%;
	transform: translateY(-50%);
	width: 15px;
	height: 15px;
	color: var(--bedrock-text-secondary);
	pointer-events: none;
}

.picker-search-input {
	padding-left: 34px;
}

.version-picker-list {
	max-height: 292px;
	overflow-y: auto;
	border: 1px solid var(--bedrock-border);
	border-radius: 10px;
	background-color: var(--bedrock-bg);
}

.picker-empty {
	padding: 1.5rem 1rem;
	text-align: center;
	font-size: 0.82rem;
	color: var(--bedrock-text-secondary);
}

.picker-option {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	width: 100%;
	min-height: 40px;
	padding: 10px 12px;
	border: none;
	border-bottom: 1px solid var(--bedrock-border);
	background: transparent;
	color: var(--bedrock-text-primary);
	text-align: left;
	cursor: pointer;
	transition: background-color 140ms ease;
}

.picker-option:last-child {
	border-bottom: none;
}

.picker-option:hover {
	background-color: var(--bedrock-surface-soft);
}

.picker-option.is-selected {
	background-color: var(--bedrock-surface-elevated);
}

.picker-option-title {
	font-size: 0.86rem;
	font-weight: 600;
	color: var(--bedrock-text-primary);
	white-space: nowrap;
}

.picker-option-meta {
	display: flex;
	align-items: center;
	gap: 0.4rem;
	flex-shrink: 0;
}

.picker-resolved {
	font-size: 0.78rem;
	font-weight: 500;
	color: var(--bedrock-text-secondary);
	white-space: nowrap;
}

.picker-check {
	width: 15px;
	height: 15px;
	color: var(--bedrock-brand);
	flex-shrink: 0;
}

.readonly-field {
	padding: 0.6rem 0.8rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-bg);
	font-family: var(--font-mono, monospace);
	font-size: 0.8rem;
	color: var(--bedrock-text-secondary);
}

.delete-copy {
	margin: 0;
	font-size: 0.88rem;
	color: var(--bedrock-text-secondary);
	line-height: 1.5;
}

.delete-copy strong {
	color: var(--bedrock-text-primary);
}

.switch-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.85rem;
	padding: 0.75rem 0.9rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-elevated);
	cursor: pointer;
}

.switch-copy {
	font-size: 0.82rem;
	color: var(--bedrock-text-default);
}

.switch-copy code {
	font-family: var(--font-mono, monospace);
	font-size: 0.78rem;
	color: var(--bedrock-brand-hover);
}

.modal-actions {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 0.55rem;
	padding-top: 0.25rem;
}

@media (max-width: 1020px) {
	.filter-toolbar {
		grid-template-columns: 1fr;
		gap: 0.7rem;
	}

	.toolbar-divider {
		display: none;
	}
}
</style>
