<script setup lang="ts">
import {
	CheckCircleIcon,
	DownloadIcon,
	PackageIcon,
	RefreshCwIcon,
	SearchIcon,
	StopCircleIcon,
	TagIcon,
	TrashIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'

import {
	type BedrockActiveTaskState,
	type BedrockErrorPayload,
	type BedrockPackageFormat,
	type BedrockVersion,
	formatBedrockError,
	isBedrockErrorPayload,
} from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

const PAGE_SIZE = 40
const LATEST_RELEASE_UUID = 'latest-release'

const store = useBedrockStore()

const searchQuery = ref('')
const installedOnly = ref(false)
const formatFilter = ref<'all' | BedrockPackageFormat>('all')
const visibleLimit = ref(PAGE_SIZE)
const startingDownloadUuid = ref<string | null>(null)
const cancellingTaskId = ref<string | null>(null)

const removeTarget = ref<BedrockVersion | null>(null)
const removeError = ref<BedrockErrorPayload | string | null>(null)

const concreteVersions = computed(() =>
	store.versions.value.filter((item) => item.uuid !== LATEST_RELEASE_UUID),
)

const hasConcreteVersions = computed(() => concreteVersions.value.length > 0)

const latestConcreteVersion = computed<BedrockVersion | null>(
	() => concreteVersions.value[0] ?? null,
)

function resolveEffectiveVersion(version: BedrockVersion): BedrockVersion {
	if (version.uuid === LATEST_RELEASE_UUID && latestConcreteVersion.value) {
		return latestConcreteVersion.value
	}
	return version
}

const totalReleaseCount = computed(() => concreteVersions.value.length)

const installedCount = computed(
	() => concreteVersions.value.filter((item) => item.status === 'installed').length,
)

const uwpCount = computed(
	() => concreteVersions.value.filter((item) => item.package_format === 'uwp_appx').length,
)

const gdkCount = computed(
	() => concreteVersions.value.filter((item) => item.package_format === 'gdk_msixvc').length,
)

const formatOptions: Array<{ value: 'all' | BedrockPackageFormat; label: string }> = [
	{ value: 'all', label: 'All Formats' },
	{ value: 'uwp_appx', label: 'UWP .appx' },
	{ value: 'gdk_msixvc', label: 'GDK .msixvc' },
]

const filteredVersions = computed(() => {
	const needle = searchQuery.value.trim().toLowerCase()
	return store.versions.value.filter((item) => {
		const effective = resolveEffectiveVersion(item)
		if (installedOnly.value && effective.status !== 'installed') {
			return false
		}
		if (formatFilter.value !== 'all' && effective.package_format !== formatFilter.value) {
			return false
		}
		if (needle.length === 0) {
			return true
		}
		return (
			item.version_name.toLowerCase().includes(needle) ||
			item.uuid.toLowerCase().includes(needle) ||
			effective.version_name.toLowerCase().includes(needle)
		)
	})
})

const displayedVersions = computed(() => filteredVersions.value.slice(0, visibleLimit.value))

const hasMoreVersions = computed(
	() => displayedVersions.value.length < filteredVersions.value.length,
)

const remainingVersionCount = computed(
	() => filteredVersions.value.length - displayedVersions.value.length,
)

const hasActiveFilters = computed(
	() =>
		searchQuery.value.trim().length > 0 || installedOnly.value || formatFilter.value !== 'all',
)

const isRemovingSelected = computed(
	() =>
		removeTarget.value !== null && store.isRemovingVersion(removeTarget.value.uuid),
)

watch([searchQuery, installedOnly, formatFilter], () => {
	visibleLimit.value = PAGE_SIZE
})

function formatBytes(bytes: number | null): string {
	if (bytes === null || !Number.isFinite(bytes) || bytes < 0) {
		return 'Size unknown'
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

function formatSpeed(bps: number): string {
	if (!Number.isFinite(bps) || bps <= 0) {
		return '0 MB/s'
	}
	const mbPerSec = bps / (1024 * 1024)
	if (mbPerSec >= 1) {
		return `${mbPerSec.toFixed(mbPerSec >= 10 ? 1 : 2)} MB/s`
	}
	const kbPerSec = bps / 1024
	return `${kbPerSec.toFixed(0)} KB/s`
}

function formatFormatLabel(version: BedrockVersion): string {
	return version.package_format === 'gdk_msixvc' ? 'GDK .msixvc' : 'UWP .appx'
}

function getActiveTask(uuid: string): BedrockActiveTaskState | null {
	const direct = store.activeTasks.value[uuid]
	if (direct) {
		return direct
	}
	if (uuid === LATEST_RELEASE_UUID && latestConcreteVersion.value) {
		return store.activeTasks.value[latestConcreteVersion.value.uuid] ?? null
	}
	return null
}

function isVersionBusy(version: BedrockVersion): boolean {
	const effective = resolveEffectiveVersion(version)
	return (
		getActiveTask(version.uuid) !== null ||
		effective.status === 'downloading' ||
		effective.status === 'extracting'
	)
}

function getStatusLabel(version: BedrockVersion): string {
	const effective = resolveEffectiveVersion(version)
	const task = getActiveTask(version.uuid)
	if (task) {
		return task.mode === 'extracting' ? 'Extracting' : 'Downloading'
	}
	switch (effective.status) {
		case 'downloading':
			return 'Downloading'
		case 'extracting':
			return 'Extracting'
		case 'installed':
			return 'Installed'
		case 'failed':
			return 'Failed'
		default:
			return 'Remote'
	}
}

function getStatusBadgeClass(version: BedrockVersion): string {
	const effective = resolveEffectiveVersion(version)
	const task = getActiveTask(version.uuid)
	if (task || effective.status === 'downloading' || effective.status === 'extracting') {
		return 'bedrock-badge bedrock-badge-gold'
	}
	if (effective.status === 'installed') {
		return 'bedrock-badge bedrock-badge-emerald'
	}
	if (effective.status === 'failed') {
		return 'bedrock-badge bedrock-badge-danger'
	}
	return 'bedrock-badge'
}

function getProgressPercent(version: BedrockVersion): number | null {
	const task = getActiveTask(version.uuid)
	if (!task) {
		return null
	}
	if (task.mode === 'downloading' && task.total_bytes !== null && task.total_bytes > 0) {
		return Math.min(100, Math.max(0, Math.round((task.downloaded_bytes / task.total_bytes) * 100)))
	}
	if (task.mode === 'extracting' && task.total_entries > 0) {
		return Math.min(100, Math.max(0, Math.round((task.processed_entries / task.total_entries) * 100)))
	}
	return null
}

function getProgressText(version: BedrockVersion): string {
	const task = getActiveTask(version.uuid)
	if (!task) {
		return version.status === 'extracting' ? 'Extracting' : 'Downloading'
	}
	if (task.mode === 'resolving') {
		return 'Resolving URL'
	}
	if (task.mode === 'verifying') {
		return 'Verifying'
	}
	if (task.mode === 'extracting') {
		if (task.total_entries > 0) {
			return `Extracting entry ${task.processed_entries} / ${task.total_entries}`
		}
		return `Extracting entry ${task.processed_entries}`
	}
	if (task.total_bytes !== null && task.total_bytes > 0) {
		return `Downloading ${formatBytes(task.downloaded_bytes)} / ${formatBytes(task.total_bytes)} (${formatSpeed(task.speed_bps)})`
	}
	return `Downloading ${formatBytes(task.downloaded_bytes)} (${formatSpeed(task.speed_bps)})`
}

function canDownloadVersion(version: BedrockVersion): boolean {
	if (isVersionBusy(version)) {
		return false
	}
	if (version.uuid === LATEST_RELEASE_UUID && !hasConcreteVersions.value) {
		return false
	}
	const effective = resolveEffectiveVersion(version)
	if (effective.status !== 'remote' && effective.status !== 'failed') {
		return false
	}
	if (effective.package_format !== 'uwp_appx') {
		return false
	}
	return true
}

function canRemoveVersion(version: BedrockVersion): boolean {
	return (
		version.status === 'installed' &&
		version.uuid !== LATEST_RELEASE_UUID &&
		!isVersionBusy(version)
	)
}

function formatErrorCode(value: BedrockErrorPayload | string | null): string | null {
	return isBedrockErrorPayload(value) ? value.code : null
}

function formatErrorText(value: BedrockErrorPayload | string | null): string | null {
	return value ? formatBedrockError(value) : null
}

function showMore() {
	visibleLimit.value += PAGE_SIZE
}

function clearFilters() {
	searchQuery.value = ''
	installedOnly.value = false
	formatFilter.value = 'all'
}

async function handleRefreshCatalog() {
	await store.refreshVersionCatalog()
}

async function handleDownload(version: BedrockVersion) {
	if (startingDownloadUuid.value === version.uuid) {
		return
	}
	startingDownloadUuid.value = version.uuid
	try {
		await store.downloadAndExtractVersion(version.uuid)
	} finally {
		if (startingDownloadUuid.value === version.uuid) {
			startingDownloadUuid.value = null
		}
	}
}

async function handleCancel(task: BedrockActiveTaskState) {
	if (cancellingTaskId.value === task.task_id) {
		return
	}
	cancellingTaskId.value = task.task_id
	try {
		await store.cancelTask(task.task_id)
	} finally {
		if (cancellingTaskId.value === task.task_id) {
			cancellingTaskId.value = null
		}
	}
}

function openRemoveModal(version: BedrockVersion) {
	removeTarget.value = version
	removeError.value = null
}

function closeRemoveModal() {
	if (isRemovingSelected.value) {
		return
	}
	removeTarget.value = null
	removeError.value = null
}

async function confirmRemoveFiles() {
	if (!removeTarget.value) {
		return
	}
	removeError.value = null
	const result = await store.removeVersionFiles(removeTarget.value.uuid)
	if (result.removed) {
		removeTarget.value = null
		removeError.value = null
	} else {
		removeError.value = result.error ?? 'Failed to remove version files.'
	}
}

function handleEscapeKey(event: KeyboardEvent) {
	if (event.key === 'Escape' && removeTarget.value) {
		closeRemoveModal()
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
	<div class="versions-view">
		<header class="view-header">
			<div class="header-copy">
				<div class="title-row">
					<h1 class="view-title">Versions</h1>
					<span class="bedrock-badge bedrock-badge-emerald">Release Track</span>
				</div>
				<p class="view-subtitle">
					Legacy UWP Release catalog from <code>mc-w10-versiondb</code> cached in <code>bedrock.db</code> (separate GDK 1.21.120+ feed planned post-Phase-4).
				</p>
				<div class="summary-stats">
					<span class="stat-pill">
						<TagIcon class="stat-icon" />
						<span>{{ totalReleaseCount }} Release</span>
					</span>
					<span class="stat-pill stat-pill-emerald">
						<CheckCircleIcon class="stat-icon" />
						<span>{{ installedCount }} Installed</span>
					</span>
					<span v-if="uwpCount > 0" class="stat-pill">
						<PackageIcon class="stat-icon" />
						<span>{{ uwpCount }} UWP .appx</span>
					</span>
					<span v-if="gdkCount > 0" class="stat-pill stat-pill-gold">
						<TriangleAlertIcon class="stat-icon" />
						<span>{{ gdkCount }} GDK .msixvc</span>
					</span>
					<span v-if="store.activeTaskCount.value > 0" class="stat-pill stat-pill-gold">
						<DownloadIcon class="stat-icon" />
						<span>{{ store.activeTaskCount.value }} Active</span>
					</span>
				</div>
			</div>

			<button
				type="button"
				class="bedrock-btn bedrock-btn-primary"
				:disabled="store.refreshingVersions.value"
				@click="handleRefreshCatalog"
			>
				<RefreshCwIcon
					class="btn-icon"
					:class="{ 'is-spinning': store.refreshingVersions.value }"
				/>
				<span>{{ store.refreshingVersions.value ? 'Refreshing...' : 'Refresh Catalog' }}</span>
			</button>
		</header>

		<section class="bedrock-card filter-bar">
			<div class="search-field">
				<SearchIcon class="search-icon" />
				<input
					v-model="searchQuery"
					type="search"
					class="bedrock-input search-input"
					placeholder="Search Release versions..."
					aria-label="Search Release versions"
				/>
				<button
					v-if="searchQuery.length > 0"
					type="button"
					class="search-clear"
					aria-label="Clear search"
					@click="searchQuery = ''"
				>
					<XIcon class="btn-icon" />
				</button>
			</div>

			<div class="format-filter" role="group" aria-label="Filter by package format">
				<button
					v-for="option in formatOptions"
					:key="option.value"
					type="button"
					class="format-segment-btn"
					:class="{ 'is-active': formatFilter === option.value }"
					:aria-pressed="formatFilter === option.value"
					@click="formatFilter = option.value"
				>
					{{ option.label }}
				</button>
			</div>

			<label class="installed-toggle">
				<input v-model="installedOnly" type="checkbox" class="toggle-checkbox" />
				<span>Installed Only</span>
			</label>
		</section>

		<aside
			v-if="gdkCount > 0"
			class="format-notice"
			role="note"
			aria-label="GDK package format compatibility notice"
		>
			<TriangleAlertIcon class="notice-icon" />
			<p class="notice-copy">
				<strong>{{ gdkCount }} GDK .msixvc {{ gdkCount === 1 ? 'build' : 'builds' }} detected.</strong>
				1.21.120+ GDK .msixvc builds are automatically detected and guarded until the post-Phase-4 GDK
				adapter, while UWP .appx builds are ready to download and play.
			</p>
		</aside>

		<div v-if="store.loading.value && store.versions.value.length === 0" class="bedrock-card empty-state">
			<PackageIcon class="empty-icon" />
			<p class="empty-title">Loading Release catalog...</p>
		</div>

		<div v-else-if="filteredVersions.length === 0" class="bedrock-card empty-state">
			<PackageIcon class="empty-icon" />
			<h2 class="empty-title">
				{{ hasActiveFilters ? 'No matching Release builds' : 'No cached Release builds yet' }}
			</h2>
			<p class="empty-desc">
				{{
					hasActiveFilters
						? 'Adjust your search query, package format filter, or Installed Only toggle to see more Release versions.'
						: 'Click Refresh Catalog to sync official Microsoft.MinecraftUWP Release versions.'
				}}
			</p>
			<button
				v-if="hasActiveFilters"
				type="button"
				class="bedrock-btn"
				@click="clearFilters"
			>
				<span>Clear Filters</span>
			</button>
			<button
				v-else
				type="button"
				class="bedrock-btn bedrock-btn-primary"
				:disabled="store.refreshingVersions.value"
				@click="handleRefreshCatalog"
			>
				<RefreshCwIcon
					class="btn-icon"
					:class="{ 'is-spinning': store.refreshingVersions.value }"
				/>
				<span>Refresh Catalog</span>
			</button>
		</div>

		<section v-else class="versions-list-wrap">
			<div class="versions-list">
				<article
					v-for="version in displayedVersions"
					:key="version.uuid"
					class="bedrock-card version-row"
					:class="{
						'is-installed': version.status === 'installed',
						'is-busy': isVersionBusy(version),
					}"
				>
					<div class="version-top">
						<div class="version-main">
							<span class="version-icon-wrap" :class="{ 'is-installed': version.status === 'installed' }">
								<PackageIcon class="version-icon" />
							</span>

							<div class="version-copy">
								<div class="version-title-row">
									<h2 class="version-name">{{ version.version_name }}</h2>
									<span class="bedrock-badge bedrock-badge-emerald">Release</span>
									<span class="bedrock-badge">{{ formatFormatLabel(resolveEffectiveVersion(version)) }}</span>
									<span :class="getStatusBadgeClass(version)">
										{{ getStatusLabel(version) }}
									</span>
									<span
										v-if="resolveEffectiveVersion(version).package_format === 'gdk_msixvc'"
										class="bedrock-badge bedrock-badge-gold"
									>
										GDK pending
									</span>
								</div>

								<div class="version-meta-row">
									<span class="meta-item">{{ formatBytes(resolveEffectiveVersion(version).package_size_bytes) }}</span>
									<template v-if="version.uuid === LATEST_RELEASE_UUID">
										<span class="meta-divider">&middot;</span>
										<span class="meta-item">
											{{
												latestConcreteVersion
													? `Resolves to ${latestConcreteVersion.version_name} (${formatFormatLabel(latestConcreteVersion)}).`
													: 'Refresh catalog to load concrete Release builds.'
											}}
										</span>
									</template>
									<template v-else>
										<span class="meta-divider">&middot;</span>
										<code class="meta-code">{{ version.uuid }}</code>
									</template>
								</div>
							</div>
						</div>

						<div class="version-actions">
							<template v-if="getActiveTask(version.uuid)">
								<button
									type="button"
									class="bedrock-btn bedrock-btn-danger"
									:disabled="cancellingTaskId === getActiveTask(version.uuid)?.task_id"
									@click="handleCancel(getActiveTask(version.uuid)!)"
								>
									<StopCircleIcon class="btn-icon" />
									<span>
										{{
											cancellingTaskId === getActiveTask(version.uuid)?.task_id
												? 'Cancelling...'
												: 'Cancel'
										}}
									</span>
								</button>
							</template>

							<template v-else-if="resolveEffectiveVersion(version).package_format === 'gdk_msixvc'">
								<button
									type="button"
									class="bedrock-btn"
									disabled
									:aria-label="`Download unavailable for ${resolveEffectiveVersion(version).version_name} until GDK adapter`"
									title="GDK .msixvc adapter pending post-Phase-4"
								>
									<DownloadIcon class="btn-icon" aria-hidden="true" />
									<span>Download</span>
								</button>
							</template>

							<template v-else-if="canDownloadVersion(version)">
								<button
									type="button"
									class="bedrock-btn bedrock-btn-primary"
									:disabled="startingDownloadUuid === version.uuid"
									@click="handleDownload(version)"
								>
									<DownloadIcon class="btn-icon" />
									<span>{{ startingDownloadUuid === version.uuid ? 'Starting...' : 'Download' }}</span>
								</button>
							</template>

							<template v-else-if="canRemoveVersion(version)">
								<button
									type="button"
									class="bedrock-btn bedrock-btn-danger"
									:disabled="store.isRemovingVersion(version.uuid)"
									@click="openRemoveModal(version)"
								>
									<TrashIcon class="btn-icon" />
									<span>Remove Files</span>
								</button>
							</template>
						</div>
					</div>

					<div v-if="isVersionBusy(version)" class="progress-panel">
						<div class="progress-header">
							<span class="progress-phase">{{ getProgressText(version) }}</span>
							<span v-if="getProgressPercent(version) !== null" class="progress-percent">
								{{ getProgressPercent(version) }}%
							</span>
						</div>
						<div class="progress-track">
							<div
								v-if="getProgressPercent(version) !== null"
								class="progress-fill"
								:style="{ width: `${getProgressPercent(version)}%` }"
							></div>
							<div v-else class="progress-fill progress-fill-indeterminate"></div>
						</div>
					</div>
				</article>
			</div>

			<footer class="list-footer">
				<span class="footer-count">
					Showing {{ displayedVersions.length }} of {{ filteredVersions.length }} Release
					{{ filteredVersions.length === 1 ? 'build' : 'builds' }}
				</span>
				<button
					v-if="hasMoreVersions"
					type="button"
					class="bedrock-btn"
					@click="showMore"
				>
					<span>Show more ({{ remainingVersionCount }} left)</span>
				</button>
			</footer>
		</section>

		<div v-if="removeTarget" class="modal-backdrop" @click.self="closeRemoveModal">
			<div class="modal-dialog bedrock-card" role="dialog" aria-modal="true" aria-labelledby="remove-version-title">
				<div class="modal-header">
					<h2 id="remove-version-title" class="modal-title">Remove Version Files</h2>
					<button
						type="button"
						class="modal-close"
						aria-label="Close modal"
						:disabled="isRemovingSelected"
						@click="closeRemoveModal"
					>
						<XIcon class="btn-icon" />
					</button>
				</div>

				<div class="modal-body">
					<p class="modal-copy">
						Delete extracted package files for <strong>{{ removeTarget.version_name }}</strong> from local storage?
						<template v-if="store.settings.value?.keep_downloaded_packages">
							Your cached <code>.appx</code> archive in <code>downloads/</code> will be kept (Keep downloaded packages is enabled).
						</template>
						<template v-else>
							The cached <code>.appx</code> archive in <code>downloads/</code> will also be removed (Keep downloaded packages is disabled).
						</template>
						Your installation records and world data will remain untouched, and you can re-download this Release later.
					</p>

					<div v-if="removeError" class="inline-error" role="alert">
						<TriangleAlertIcon class="error-icon" />
						<div class="error-copy">
							<strong v-if="formatErrorCode(removeError)">{{ formatErrorCode(removeError) }}</strong>
							<span>{{ formatErrorText(removeError) }}</span>
						</div>
					</div>

					<div class="modal-actions">
						<button
							type="button"
							class="bedrock-btn"
							:disabled="isRemovingSelected"
							@click="closeRemoveModal"
						>
							Cancel
						</button>
						<button
							type="button"
							class="bedrock-btn bedrock-btn-danger"
							:disabled="isRemovingSelected"
							@click="confirmRemoveFiles"
						>
							<TrashIcon class="btn-icon" />
							<span>{{ isRemovingSelected ? 'Removing...' : 'Remove Files' }}</span>
						</button>
					</div>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.versions-view {
	display: flex;
	flex-direction: column;
	gap: 1.15rem;
	width: 100%;
	min-width: 0;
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
	gap: 0.35rem;
}

.title-row {
	display: flex;
	align-items: center;
	gap: 0.65rem;
	flex-wrap: wrap;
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
.meta-code {
	font-family: var(--font-mono, monospace);
	font-size: 0.8rem;
	color: #dfd4c7;
	word-break: break-all;
}

.summary-stats {
	display: flex;
	align-items: center;
	gap: 0.5rem;
	flex-wrap: wrap;
	margin-top: 0.15rem;
}

.stat-pill {
	display: inline-flex;
	align-items: center;
	gap: 0.35rem;
	padding: 0.22rem 0.6rem;
	border-radius: 999px;
	font-size: 0.78rem;
	font-weight: 600;
	color: var(--bedrock-text-secondary);
	background-color: var(--bedrock-surface);
	border: 1px solid var(--bedrock-border);
}

.stat-pill-emerald {
	color: #86efac;
	background-color: var(--bedrock-accent-soft);
	border-color: rgba(34, 197, 94, 0.32);
}

.stat-pill-gold {
	color: #fcd34d;
	background-color: var(--bedrock-gold-soft);
	border-color: rgba(245, 158, 11, 0.34);
}

.stat-icon {
	width: 13px;
	height: 13px;
	flex-shrink: 0;
}

.filter-bar {
	display: flex;
	align-items: center;
	gap: 0.75rem;
	padding: 0.8rem 1rem;
	flex-wrap: wrap;
}

.search-field {
	position: relative;
	display: flex;
	align-items: center;
	flex: 1 1 210px;
	min-width: 180px;
}

.format-filter {
	display: inline-flex;
	align-items: center;
	padding: 0.2rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-bg);
	gap: 0.2rem;
	flex-shrink: 0;
}

.format-segment-btn {
	position: relative;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	min-height: 32px;
	padding: 0 0.72rem;
	border-radius: 7px;
	border: 1px solid transparent;
	background: transparent;
	color: var(--bedrock-text-secondary);
	font-size: 0.8rem;
	font-weight: 600;
	white-space: nowrap;
	cursor: pointer;
	transition:
		background-color 0.15s ease,
		color 0.15s ease,
		border-color 0.15s ease;
}

.format-segment-btn:hover {
	color: var(--bedrock-text-primary);
	background-color: var(--bedrock-surface);
}

.format-segment-btn.is-active {
	color: #d1fae5;
	background-color: var(--bedrock-accent-soft);
	border-color: rgba(34, 197, 94, 0.35);
}

.format-segment-btn:focus-visible {
	z-index: 1;
	outline: 2px solid var(--bedrock-accent);
	outline-offset: 2px;
}

.format-notice {
	display: flex;
	align-items: flex-start;
	gap: 0.65rem;
	padding: 0.75rem 1rem;
	border-radius: 12px;
	background-color: var(--bedrock-gold-soft);
	border: 1px solid rgba(245, 158, 11, 0.34);
	color: var(--bedrock-text-secondary);
	font-size: 0.84rem;
	line-height: 1.45;
}

.notice-icon {
	width: 17px;
	height: 17px;
	color: var(--bedrock-warning);
	flex-shrink: 0;
	margin-top: 0.1rem;
}

.notice-copy {
	margin: 0;
	min-width: 0;
}

.notice-copy strong {
	color: #fcd34d;
	margin-right: 0.35rem;
}

.search-icon {
	position: absolute;
	left: 0.75rem;
	width: 15px;
	height: 15px;
	color: #8f8276;
	pointer-events: none;
}

.search-input {
	padding-left: 2.25rem;
	padding-right: 2.25rem;
}

.search-clear {
	position: absolute;
	right: 0.45rem;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 26px;
	height: 26px;
	border-radius: 7px;
	border: none;
	background: transparent;
	color: var(--bedrock-text-secondary);
	cursor: pointer;
}

.search-clear:hover {
	color: var(--bedrock-text-primary);
	background-color: var(--bedrock-surface-elevated);
}

.installed-toggle {
	display: inline-flex;
	align-items: center;
	gap: 0.5rem;
	min-height: 38px;
	padding: 0 0.85rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-bg);
	color: var(--bedrock-text-primary);
	font-size: 0.86rem;
	font-weight: 600;
	cursor: pointer;
	user-select: none;
	flex-shrink: 0;
	white-space: nowrap;
}

.installed-toggle:has(.toggle-checkbox:focus-visible) {
	outline: 2px solid var(--bedrock-accent);
	outline-offset: 2px;
}

.installed-toggle:hover {
	border-color: #4a4037;
}

.toggle-checkbox {
	accent-color: var(--bedrock-accent);
	width: 15px;
	height: 15px;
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
	margin: 0 0 0.35rem;
	max-width: 440px;
	font-size: 0.9rem;
	color: var(--bedrock-text-secondary);
}

.versions-list-wrap {
	display: flex;
	flex-direction: column;
	gap: 0.9rem;
}

.versions-list {
	display: flex;
	flex-direction: column;
	gap: 0.65rem;
}

.version-row {
	display: flex;
	flex-direction: column;
	gap: 0.8rem;
	padding: 0.95rem 1.15rem;
	transition: border-color 0.15s ease;
}

.version-row.is-installed {
	border-color: rgba(34, 197, 94, 0.36);
}

.version-row.is-busy {
	border-color: rgba(245, 158, 11, 0.42);
}

.version-top {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	flex-wrap: wrap;
}

.version-main {
	display: flex;
	align-items: center;
	gap: 0.85rem;
	min-width: 0;
	flex: 1;
}

.version-icon-wrap {
	width: 40px;
	height: 40px;
	border-radius: 10px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	background-color: var(--bedrock-surface-elevated);
	border: 1px solid var(--bedrock-border);
	color: var(--bedrock-text-secondary);
	flex-shrink: 0;
}

.version-icon-wrap.is-installed {
	background-color: var(--bedrock-accent-soft);
	border-color: rgba(34, 197, 94, 0.34);
	color: #86efac;
}

.version-icon {
	width: 19px;
	height: 19px;
}

.version-copy {
	display: flex;
	flex-direction: column;
	gap: 0.28rem;
	min-width: 0;
}

.version-title-row {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-wrap: wrap;
}

.version-name {
	margin: 0;
	font-size: 1.02rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.version-meta-row {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-wrap: wrap;
	font-size: 0.8rem;
	color: var(--bedrock-text-secondary);
}

.meta-item {
	white-space: nowrap;
}

.meta-divider {
	color: #5e5348;
}

.version-actions {
	display: flex;
	align-items: center;
	gap: 0.5rem;
	flex-shrink: 0;
}

.progress-panel {
	display: flex;
	flex-direction: column;
	gap: 0.4rem;
	padding-top: 0.7rem;
	border-top: 1px solid var(--bedrock-border);
}

.progress-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	font-size: 0.8rem;
}

.progress-phase {
	color: var(--bedrock-text-secondary);
	word-break: break-word;
}

.progress-percent {
	font-weight: 700;
	color: #fcd34d;
	flex-shrink: 0;
}

.progress-track {
	position: relative;
	height: 8px;
	width: 100%;
	border-radius: 999px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
	overflow: hidden;
}

.progress-fill {
	height: 100%;
	border-radius: 999px;
	background-color: var(--bedrock-accent);
	transition: width 0.15s ease;
}

.progress-fill-indeterminate {
	width: 38%;
	background-color: var(--bedrock-gold);
	animation: bedrock-indeterminate 1.25s ease-in-out infinite;
}

@keyframes bedrock-indeterminate {
	0% {
		transform: translateX(-110%);
	}
	100% {
		transform: translateX(300%);
	}
}

.list-footer {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	flex-wrap: wrap;
	padding: 0.35rem 0.15rem 0;
}

.footer-count {
	font-size: 0.84rem;
	color: var(--bedrock-text-secondary);
}

.btn-icon {
	width: 15px;
	height: 15px;
	flex-shrink: 0;
}

.is-spinning {
	animation: bedrock-spin 0.9s linear infinite;
}

@keyframes bedrock-spin {
	from {
		transform: rotate(0deg);
	}
	to {
		transform: rotate(360deg);
	}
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
	max-width: 460px;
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
	opacity: 0.5;
	cursor: not-allowed;
}

.modal-body {
	display: flex;
	flex-direction: column;
	gap: 1rem;
}

.modal-copy {
	margin: 0;
	font-size: 0.9rem;
	line-height: 1.55;
	color: var(--bedrock-text-secondary);
}

.modal-copy strong {
	color: var(--bedrock-text-primary);
}

.modal-copy code {
	font-family: var(--font-mono, monospace);
	font-size: 0.84rem;
	color: #e6ddd2;
}

.inline-error {
	display: flex;
	align-items: flex-start;
	gap: 0.6rem;
	padding: 0.75rem 0.85rem;
	border-radius: 10px;
	font-size: 0.82rem;
	background-color: var(--bedrock-danger-soft);
	border: 1px solid rgba(239, 68, 68, 0.36);
	color: #fecaca;
}

.error-icon {
	width: 16px;
	height: 16px;
	color: var(--bedrock-danger);
	flex-shrink: 0;
	margin-top: 0.1rem;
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
}
</style>
