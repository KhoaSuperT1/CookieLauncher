<script setup lang="ts">
import {
	CubeIcon,
	DownloadIcon,
	FolderOpenIcon,
	PackageIcon,
	PlayIcon,
	RefreshCwIcon,
	SearchIcon,
	StopCircleIcon,
	TrashIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'

import {
	type BedrockActiveTaskState,
	type BedrockErrorPayload,
	type BedrockVersion,
	formatBedrockError,
	formatBedrockVersionDisplayName,
	isBedrockErrorPayload,
} from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

const PAGE_SIZE = 50
const SYNTHETIC_VERSION_UUIDS = new Set(['latest-release', 'latest-preview', 'latest-beta'])

const store = useBedrockStore()

const searchQuery = ref('')
const showReleases = ref(true)
const showPreviews = ref(true)
const showBetas = ref(true)
const installedOnly = ref(false)
const visibleLimit = ref(PAGE_SIZE)
const startingDownloadUuid = ref<string | null>(null)
const cancellingTaskId = ref<string | null>(null)
const actionError = ref<BedrockErrorPayload | string | null>(null)
const playingVersionUuid = ref<string | null>(null)

const removeTarget = ref<BedrockVersion | null>(null)
const removeError = ref<BedrockErrorPayload | string | null>(null)

function isSyntheticVersion(version: BedrockVersion): boolean {
	return SYNTHETIC_VERSION_UUIDS.has(version.uuid)
}

function resolveEffectiveVersion(version: BedrockVersion): BedrockVersion | null {
	if (isSyntheticVersion(version)) {
		return store.resolveEffectiveVersion(version.uuid)
	}
	return version
}

const filteredVersions = computed(() => {
	const needle = searchQuery.value.trim().toLowerCase()
	return store.versions.value.filter((item) => {
		const effective = resolveEffectiveVersion(item)
		const channel = isSyntheticVersion(item) ? item.channel : (effective?.channel ?? item.channel)
		if (channel === 'release' && !showReleases.value) {
			return false
		}
		if (channel === 'preview' && !showPreviews.value) {
			return false
		}
		if (channel === 'beta' && !showBetas.value) {
			return false
		}
		if (installedOnly.value && effective?.status !== 'installed') {
			return false
		}
		if (needle.length === 0) {
			return true
		}
		const displayName = formatBedrockVersionDisplayName(item).toLowerCase()
		const effectiveDisplay = effective ? formatBedrockVersionDisplayName(effective).toLowerCase() : ''
		return (
			displayName.includes(needle) ||
			effectiveDisplay.includes(needle) ||
			item.version_name.toLowerCase().includes(needle) ||
			(effective?.version_name.toLowerCase().includes(needle) ?? false)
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
		searchQuery.value.trim().length > 0 ||
		!showReleases.value ||
		!showPreviews.value ||
		!showBetas.value ||
		installedOnly.value,
)

const isRemovingSelected = computed(
	() => removeTarget.value !== null && store.isRemovingVersion(removeTarget.value.uuid),
)

watch([searchQuery, showReleases, showPreviews, showBetas, installedOnly], () => {
	visibleLimit.value = PAGE_SIZE
})

function formatBytes(bytes: number): string {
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

function getVisibleSize(version: BedrockVersion): string | null {
	if (isSyntheticVersion(version)) {
		return null
	}
	const size = resolveEffectiveVersion(version)?.package_size_bytes
	if (size === null || size === undefined || !Number.isFinite(size) || size <= 0) {
		return null
	}
	return formatBytes(size)
}

function formatSpeed(bps: number): string {
	if (!Number.isFinite(bps) || bps <= 0) {
		return '0 KB/s'
	}
	const mbPerSec = bps / (1024 * 1024)
	if (mbPerSec >= 1) {
		return `${mbPerSec.toFixed(mbPerSec >= 10 ? 1 : 2)} MB/s`
	}
	return `${(bps / 1024).toFixed(0)} KB/s`
}

function getEffectiveFormat(version: BedrockVersion) {
	return resolveEffectiveVersion(version)?.package_format ?? version.package_format
}

function getEffectiveStatus(version: BedrockVersion) {
	return resolveEffectiveVersion(version)?.status ?? version.status
}

function getActiveTask(uuid: string): BedrockActiveTaskState | null {
	const direct = store.activeTasks.value[uuid]
	if (direct) {
		return direct
	}
	if (SYNTHETIC_VERSION_UUIDS.has(uuid)) {
		const effective = store.resolveEffectiveVersion(uuid)
		if (effective) {
			return store.activeTasks.value[effective.uuid] ?? null
		}
	}
	return null
}

function isVersionBusy(version: BedrockVersion): boolean {
	const status = getEffectiveStatus(version)
	return (
		getActiveTask(version.uuid) !== null || status === 'downloading' || status === 'extracting'
	)
}

function getStatusLabel(version: BedrockVersion): string | null {
	const status = getEffectiveStatus(version)
	const task = getActiveTask(version.uuid)
	if (task) {
		return task.mode === 'extracting' ? 'Extracting' : 'Downloading'
	}
	switch (status) {
		case 'downloading':
			return 'Downloading'
		case 'extracting':
			return 'Extracting'
		case 'installed':
			return 'Installed'
		case 'failed':
			return 'Failed'
		default:
			return null
	}
}

function getStatusBadgeClass(version: BedrockVersion): string {
	if (getEffectiveStatus(version) === 'failed' && !getActiveTask(version.uuid)) {
		return 'bedrock-badge bedrock-badge-danger'
	}
	return 'bedrock-badge bedrock-badge-amber'
}

function getChannelLabel(channel: BedrockVersion['channel']): string {
	if (channel === 'preview') {
		return 'Preview'
	}
	if (channel === 'beta') {
		return 'Beta'
	}
	return 'Release'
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
			return `Extracting ${task.processed_entries} / ${task.total_entries} files`
		}
		return `Extracting ${task.processed_entries} files`
	}
	if (task.total_bytes !== null && task.total_bytes > 0) {
		return `Downloading ${formatBytes(task.downloaded_bytes)} / ${formatBytes(task.total_bytes)} • ${formatSpeed(task.speed_bps)}`
	}
	return `Downloading ${formatBytes(task.downloaded_bytes)} • ${formatSpeed(task.speed_bps)}`
}

function isRegisteredWindowsGdkPackage(version: BedrockVersion): boolean {
	if (version.package_format !== 'gdk_msixvc') {
		return false
	}
	if (version.install_dir?.toLowerCase().includes('windowsapps')) {
		return true
	}
	const status = store.systemStatus.value
	if (!status) {
		return false
	}
	const matchesReleaseStore =
		version.channel === 'release' &&
		status.uwp_package_installed &&
		(Boolean(
			version.package_full_name &&
				status.installed_package_full_name &&
				version.package_full_name.toLowerCase() === status.installed_package_full_name.toLowerCase(),
		) ||
			version.version_name === status.installed_display_version ||
			version.version_name === status.installed_package_version)
	if (matchesReleaseStore) {
		return true
	}
	return (
		version.channel === 'preview' &&
		status.preview_package_installed === true &&
		version.status === 'installed' &&
		Boolean(version.install_dir?.toLowerCase().includes('microsoft.minecraftwindowsbeta'))
	)
}

function canDownloadVersion(version: BedrockVersion): boolean {
	if (isVersionBusy(version)) {
		return false
	}
	const effective = resolveEffectiveVersion(version)
	if (!effective) {
		return false
	}
	return effective.status !== 'installed'
}

function canPlayVersion(version: BedrockVersion): boolean {
	if (isVersionBusy(version) || store.launchingInstallationId.value !== null) {
		return false
	}
	const effective = resolveEffectiveVersion(version)
	if (!effective) {
		return false
	}
	if (isSyntheticVersion(version)) {
		return true
	}
	return effective.status === 'installed'
}

function canRemoveVersion(version: BedrockVersion): boolean {
	return (
		version.status === 'installed' &&
		!isSyntheticVersion(version) &&
		!isVersionBusy(version) &&
		!isRegisteredWindowsGdkPackage(version)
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
	showReleases.value = true
	showPreviews.value = true
	showBetas.value = true
	installedOnly.value = false
}

async function handleRefreshCatalog() {
	actionError.value = null
	await store.refreshVersionCatalog()
}

async function handleDownload(version: BedrockVersion) {
	if (startingDownloadUuid.value === version.uuid) {
		return
	}
	actionError.value = null
	startingDownloadUuid.value = version.uuid
	try {
		const effective = resolveEffectiveVersion(version)
		if (!effective) {
			return
		}
		const outcome = await store.downloadAndExtractVersion(effective.uuid)
		if (outcome.error) {
			actionError.value = outcome.error
		}
	} finally {
		if (startingDownloadUuid.value === version.uuid) {
			startingDownloadUuid.value = null
		}
	}
}

async function handlePlay(version: BedrockVersion) {
	if (playingVersionUuid.value !== null || store.launchingInstallationId.value !== null) {
		return
	}
	actionError.value = null
	playingVersionUuid.value = version.uuid
	try {
		let targetInst = store.installations.value.find((item) => item.version_uuid === version.uuid)
		if (!targetInst) {
			const created = await store.createInstallation({
				name: formatBedrockVersionDisplayName(version),
				version_uuid: version.uuid,
			})
			if (!created.installation) {
				actionError.value = created.error ?? 'Failed to prepare installation for launch.'
				return
			}
			targetInst = created.installation
		}
		const outcome = await store.playInstallation(targetInst.id)
		if (outcome.error) {
			actionError.value = outcome.error
		}
	} finally {
		playingVersionUuid.value = null
	}
}

function handleOpenFolder() {
	void store.openDataFolder('root')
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
	<div class="versions-page">
		<section class="versions-hero">
			<div class="hero-content">
				<div class="hero-top">
					<h2 class="hero-title">Versions</h2>

					<button
						type="button"
						class="bedrock-btn bedrock-btn-primary refresh-btn"
						:disabled="store.refreshingVersions.value"
						@click="handleRefreshCatalog"
					>
						<RefreshCwIcon
							class="btn-icon"
							:class="{ 'bedrock-spin': store.refreshingVersions.value }"
							aria-hidden="true"
						/>
						<span>{{ store.refreshingVersions.value ? 'Refreshing...' : 'Refresh' }}</span>
					</button>
				</div>

				<div class="hero-controls">
					<div class="search-wrap">
						<SearchIcon class="search-icon" aria-hidden="true" />
						<input
							v-model="searchQuery"
							type="search"
							class="bedrock-input search-input"
							placeholder="Search versions..."
							aria-label="Search versions"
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

					<div class="chip-strip" role="group" aria-label="Filter versions">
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
			</div>
		</section>

		<div class="versions-body">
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

			<div
				v-if="store.loading.value && store.versions.value.length === 0"
				class="bedrock-card empty-state"
			>
				<PackageIcon class="empty-icon" aria-hidden="true" />
				<p class="empty-title">Loading versions...</p>
			</div>

			<div v-else-if="filteredVersions.length === 0" class="bedrock-card empty-state">
				<PackageIcon class="empty-icon" aria-hidden="true" />
				<h3 class="empty-title">
					{{ hasActiveFilters ? 'No matching versions' : 'No versions yet' }}
				</h3>
				<button v-if="hasActiveFilters" type="button" class="bedrock-btn" @click="clearFilters">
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
						:class="{ 'bedrock-spin': store.refreshingVersions.value }"
						aria-hidden="true"
					/>
					<span>Refresh</span>
				</button>
			</div>

			<template v-else>
				<div class="bedrock-card versions-frame">
					<article
						v-for="version in displayedVersions"
						:key="version.uuid"
						class="version-row"
						:class="{
							'is-installed': getEffectiveStatus(version) === 'installed',
							'is-busy': isVersionBusy(version),
						}"
					>
						<div class="row-top">
							<div class="row-main">
								<span
									class="version-icon-tile"
									:class="{ 'is-installed': getEffectiveStatus(version) === 'installed' }"
									aria-hidden="true"
								>
									<CubeIcon class="version-cube-icon" />
								</span>

								<div class="version-copy">
									<div class="version-title-row">
										<h3 class="version-name">{{ formatBedrockVersionDisplayName(version) }}</h3>
										<span
											v-if="version.channel !== 'release'"
											class="bedrock-badge bedrock-badge-channel"
										>
											{{ getChannelLabel(version.channel) }}
										</span>
										<span v-if="getStatusLabel(version)" :class="getStatusBadgeClass(version)">
											{{ getStatusLabel(version) }}
										</span>
										<span v-if="getVisibleSize(version)" class="version-size">
											{{ getVisibleSize(version) }}
										</span>
									</div>
								</div>
							</div>

							<div class="row-actions">
								<button
									v-if="getActiveTask(version.uuid)"
									type="button"
									class="bedrock-btn bedrock-btn-danger"
									:disabled="cancellingTaskId === getActiveTask(version.uuid)?.task_id"
									@click="handleCancel(getActiveTask(version.uuid)!)"
								>
									<StopCircleIcon class="btn-icon" aria-hidden="true" />
									<span>
										{{
											cancellingTaskId === getActiveTask(version.uuid)?.task_id
												? 'Cancelling...'
												: 'Cancel'
										}}
									</span>
								</button>

								<template v-else>
									<button
										v-if="canPlayVersion(version)"
										type="button"
										class="bedrock-btn bedrock-btn-primary"
										:disabled="playingVersionUuid !== null"
										@click="handlePlay(version)"
									>
										<PlayIcon class="btn-icon" aria-hidden="true" />
										<span>Play</span>
									</button>

									<button
										v-if="canDownloadVersion(version)"
										type="button"
										class="bedrock-btn bedrock-btn-primary"
										:disabled="startingDownloadUuid === version.uuid"
										@click="handleDownload(version)"
									>
										<DownloadIcon class="btn-icon" aria-hidden="true" />
										<span>
											{{
												startingDownloadUuid === version.uuid
													? 'Starting...'
													: getEffectiveFormat(version) === 'gdk_msixvc'
														? 'Install'
														: 'Download'
											}}
										</span>
									</button>

									<span v-if="isRegisteredWindowsGdkPackage(version)" class="bedrock-badge">
										Managed by Windows
									</span>

									<button
										v-if="getEffectiveStatus(version) === 'installed'"
										type="button"
										class="bedrock-btn bedrock-btn-icon"
										aria-label="Open Bedrock data folder"
										title="Open Bedrock data folder"
										@click="handleOpenFolder"
									>
										<FolderOpenIcon class="btn-icon" aria-hidden="true" />
									</button>

									<button
										v-if="canRemoveVersion(version)"
										type="button"
										class="bedrock-btn bedrock-btn-danger"
										:disabled="store.isRemovingVersion(version.uuid)"
										@click="openRemoveModal(version)"
									>
										<TrashIcon class="btn-icon" aria-hidden="true" />
										<span>Remove</span>
									</button>
								</template>
							</div>
						</div>

						<div v-if="isVersionBusy(version)" class="row-progress">
							<div class="progress-meta">
								<span>{{ getProgressText(version) }}</span>
								<span v-if="getProgressPercent(version) !== null" class="progress-num">
									{{ getProgressPercent(version) }}%
								</span>
							</div>
							<div class="progress-track">
								<div
									v-if="getProgressPercent(version) !== null"
									class="progress-fill"
									:style="{ width: `${getProgressPercent(version)}%` }"
								></div>
								<div v-else class="progress-fill is-indeterminate"></div>
							</div>
						</div>
					</article>
				</div>

				<footer v-if="hasMoreVersions" class="versions-footer">
					<button type="button" class="bedrock-btn" @click="showMore">
						<span>Show more ({{ remainingVersionCount }})</span>
					</button>
				</footer>
			</template>
		</div>

		<div v-if="removeTarget" class="modal-backdrop" @click.self="closeRemoveModal">
			<div
				class="modal-dialog bedrock-card"
				role="dialog"
				aria-modal="true"
				aria-labelledby="remove-version-title"
			>
				<div class="modal-header">
					<h3 id="remove-version-title" class="modal-title">Remove Version</h3>
					<button
						type="button"
						class="modal-close"
						aria-label="Close modal"
						:disabled="isRemovingSelected"
						@click="closeRemoveModal"
					>
						<XIcon class="btn-icon" aria-hidden="true" />
					</button>
				</div>

				<div class="modal-body">
					<p class="modal-copy">
						Remove local files for <strong>{{ formatBedrockVersionDisplayName(removeTarget) }}</strong>?
					</p>

					<div v-if="removeError" class="inline-banner" role="alert">
						<TriangleAlertIcon class="banner-icon" aria-hidden="true" />
						<div class="banner-copy">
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
							<TrashIcon class="btn-icon" aria-hidden="true" />
							<span>{{ isRemovingSelected ? 'Removing...' : 'Remove' }}</span>
						</button>
					</div>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.versions-page {
	display: flex;
	flex-direction: column;
	flex: 1;
	min-height: 0;
}

.versions-hero {
	position: relative;
	border-bottom: 1px solid var(--bedrock-border);
	background:
		radial-gradient(520px 170px at 86% 18%, rgba(245, 158, 11, 0.14), transparent 72%),
		linear-gradient(180deg, rgba(24, 19, 15, 0.82) 0%, rgba(20, 16, 13, 0.76) 100%);
	backdrop-filter: blur(12px);
	flex-shrink: 0;
}

.hero-content {
	display: flex;
	flex-direction: column;
	gap: 0.9rem;
	max-width: 1120px;
	width: 100%;
	margin: 0 auto;
	padding: 1.15rem 1.5rem;
}

.hero-top {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	flex-wrap: wrap;
}

.hero-title {
	margin: 0;
	font-size: 1.45rem;
	font-weight: 700;
	letter-spacing: -0.02em;
	color: var(--bedrock-text-primary);
}

.refresh-btn {
	min-width: 112px;
}

.hero-controls {
	display: flex;
	align-items: center;
	gap: 0.9rem;
	flex-wrap: wrap;
}

.search-wrap {
	position: relative;
	flex: 1;
	min-width: 220px;
	max-width: 340px;
}

.search-icon {
	position: absolute;
	left: 11px;
	top: 50%;
	transform: translateY(-50%);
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
	top: 50%;
	transform: translateY(-50%);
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

.chip-strip {
	display: flex;
	align-items: center;
	gap: 0.4rem;
	flex-wrap: wrap;
}

.versions-body {
	display: flex;
	flex-direction: column;
	gap: 1rem;
	max-width: 1120px;
	width: 100%;
	margin: 0 auto;
	padding: 1.25rem 1.5rem 1.75rem;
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

.empty-state {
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

.versions-frame {
	display: flex;
	flex-direction: column;
	overflow: hidden;
}

.version-row {
	display: flex;
	flex-direction: column;
	gap: 0.6rem;
	padding: 10px 14px;
	border-bottom: 1px solid var(--bedrock-border);
	transition: background-color 140ms ease;
}

.version-row:last-child {
	border-bottom: none;
}

.version-row:hover {
	background-color: var(--bedrock-surface-soft);
}

.version-row.is-installed {
	background-color: var(--bedrock-surface-elevated);
}

.version-row.is-busy {
	background-color: var(--bedrock-surface-soft);
}

.row-top {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	flex-wrap: wrap;
}

.row-main {
	display: flex;
	align-items: center;
	gap: 0.8rem;
	min-width: 0;
	flex: 1;
}

.version-icon-tile {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 36px;
	height: 36px;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-secondary);
	flex-shrink: 0;
}

.version-icon-tile.is-installed {
	border-color: var(--bedrock-brand-border);
	background-color: var(--bedrock-brand-soft);
	color: var(--bedrock-brand-hover);
}

.version-cube-icon {
	width: 18px;
	height: 18px;
}

.version-copy {
	display: flex;
	align-items: center;
	min-width: 0;
	flex: 1;
}

.version-title-row {
	display: flex;
	align-items: center;
	gap: 0.5rem;
	flex-wrap: wrap;
}

.version-name {
	margin: 0;
	font-size: 0.94rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.version-size {
	font-size: 0.76rem;
	color: var(--bedrock-text-secondary);
	font-variant-numeric: tabular-nums;
}

.row-actions {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-shrink: 0;
}

.row-progress {
	display: flex;
	flex-direction: column;
	gap: 0.32rem;
	padding-left: 48px;
}

.progress-meta {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	font-size: 0.76rem;
	color: var(--bedrock-text-default);
}

.progress-num {
	color: var(--bedrock-brand-hover);
	font-variant-numeric: tabular-nums;
	font-weight: 700;
}

.progress-track {
	position: relative;
	height: 6px;
	border-radius: 9999px;
	background-color: var(--bedrock-surface-elevated);
	overflow: hidden;
}

.progress-fill {
	height: 100%;
	background: linear-gradient(to right, #d97706 0%, #f59e0b 100%);
	border-radius: 9999px;
	transition: width 180ms ease;
}

.progress-fill.is-indeterminate {
	width: 32%;
	animation: bedrock-indeterminate 1.4s ease-in-out infinite;
}

.versions-footer {
	display: flex;
	align-items: center;
	justify-content: flex-end;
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
	max-width: 440px;
	padding: 1.35rem;
	box-shadow: var(--bedrock-shadow-modal);
}

.modal-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	margin-bottom: 0.9rem;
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

.modal-copy {
	margin: 0;
	font-size: 0.88rem;
	color: var(--bedrock-text-secondary);
	line-height: 1.5;
}

.modal-copy strong {
	color: var(--bedrock-text-primary);
}

.modal-actions {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 0.55rem;
}
</style>
