<script setup lang="ts">
import {
	CheckCircleIcon,
	CpuIcon,
	DatabaseIcon,
	ExternalIcon,
	FolderIcon,
	FolderOpenIcon,
	LayersIcon,
	MemoryStickIcon,
	MonitorIcon,
	PackageIcon,
	PlayIcon,
	RefreshCwIcon,
	ShieldAlertIcon,
	ShieldCheckIcon,
	TagIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'

import {
	type BedrockErrorPayload,
	type BedrockPackageStage,
	type BedrockVersion,
	formatBedrockError,
	isBedrockErrorPayload,
} from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

const LATEST_RELEASE_UUID = 'latest-release'

const STAGE_LABELS: Record<BedrockPackageStage, string> = {
	backing_up: 'Backing up com.mojang...',
	removing_old: 'Removing previous package...',
	registering: 'Registering package...',
	syncing_data: 'Syncing profile data...',
	launching: 'Launching Minecraft...',
	running: 'Running',
}

const store = useBedrockStore()
const launchError = ref<BedrockErrorPayload | string | null>(null)
const dismissedLaunchKey = ref<string | null>(null)

const activeInstallation = computed(() => store.selectedInstallation.value)
const status = computed(() => store.systemStatus.value)
const isLaunching = computed(() => store.launchingInstallationId.value !== null)

const latestConcreteVersion = computed<BedrockVersion | null>(
	() => store.versions.value.find((item) => item.uuid !== LATEST_RELEASE_UUID) ?? null,
)

function resolveVersionInfo(versionUuid: string): {
	label: string
	concrete: BedrockVersion | null
	isInstalled: boolean
	isGdk: boolean
} {
	if (versionUuid === LATEST_RELEASE_UUID) {
		const latest = latestConcreteVersion.value
		return {
			label: latest ? `Latest Release (${latest.version_name})` : 'Latest Release',
			concrete: latest,
			isInstalled: latest?.status === 'installed',
			isGdk: latest?.package_format === 'gdk_msixvc',
		}
	}
	const exact = store.versions.value.find((item) => item.uuid === versionUuid) ?? null
	return {
		label: exact ? exact.version_name : versionUuid,
		concrete: exact,
		isInstalled: exact?.status === 'installed',
		isGdk: exact?.package_format === 'gdk_msixvc',
	}
}

const activeVersionInfo = computed(() =>
	activeInstallation.value ? resolveVersionInfo(activeInstallation.value.version_uuid) : null,
)

const launchingInstallationName = computed(() => {
	const id = store.launchingInstallationId.value
	if (!id) {
		return null
	}
	return store.installations.value.find((item) => item.id === id)?.name ?? id
})

const progressStageLabel = computed(() => {
	const stage = store.packageProgress.value?.stage
	if (!stage) {
		return 'Preparing launch...'
	}
	return STAGE_LABELS[stage]
})

const progressPercent = computed(() => {
	const raw = store.packageProgress.value?.percent ?? 0
	if (!Number.isFinite(raw)) {
		return 0
	}
	return Math.max(0, Math.min(100, raw))
})

const launchErrorCode = computed(() =>
	isBedrockErrorPayload(launchError.value) ? launchError.value.code : null,
)

const launchErrorMessage = computed(() => {
	if (!launchError.value) {
		return null
	}
	return isBedrockErrorPayload(launchError.value)
		? launchError.value.message
		: formatBedrockError(launchError.value)
})

const launchErrorHint = computed(() =>
	isBedrockErrorPayload(launchError.value) ? (launchError.value.action_hint ?? null) : null,
)

const isGdkPendingError = computed(() => launchErrorCode.value === 'GDK_FORMAT_PENDING')

const showVersionsLinkForError = computed(
	() => isGdkPendingError.value || launchErrorCode.value === 'VERSION_NOT_INSTALLED',
)

const showInstallationsLinkForError = computed(() => isGdkPendingError.value)

const activeLaunchResult = computed(() => {
	const result = store.lastLaunchResult.value
	const active = activeInstallation.value
	if (!result || !active || result.installation_id !== active.id) {
		return null
	}
	return result
})

const activeLaunchKey = computed(() => {
	const result = activeLaunchResult.value
	if (!result) {
		return null
	}
	return `${result.installation_id}:${result.version_uuid}:${result.package_full_name}:${result.backup_id ?? ''}`
})

const showLaunchSuccess = computed(
	() => activeLaunchResult.value !== null && activeLaunchKey.value !== dismissedLaunchKey.value,
)

watch(
	() => store.selectedInstallationId.value,
	() => {
		launchError.value = null
	},
)

function formatBytesToGb(bytes: number): string {
	if (!Number.isFinite(bytes) || bytes <= 0) {
		return 'Unavailable'
	}
	const gb = bytes / 1024 ** 3
	return `${gb.toFixed(1)} GB`
}

function handleInstallationChange(event: Event) {
	const target = event.target as HTMLSelectElement
	store.selectInstallation(target.value || null)
}

async function handlePlayClick() {
	const active = activeInstallation.value
	if (!active || isLaunching.value) {
		return
	}
	launchError.value = null
	dismissedLaunchKey.value = null
	const outcome = await store.launchInstallation(active.id)
	if (outcome.error) {
		launchError.value = outcome.error
	}
}

function dismissLaunchSuccess() {
	dismissedLaunchKey.value = activeLaunchKey.value
}
</script>

<template>
	<div class="play-view">
		<section class="hero-card">
			<div class="hero-art" aria-hidden="true">
				<div class="hero-horizon"></div>
				<div class="hero-grid"></div>
			</div>
			<div class="hero-content">
				<div class="hero-badges">
					<span class="bedrock-badge bedrock-badge-emerald">Release Track</span>
					<span class="bedrock-badge bedrock-badge-gold">Isolated Storage</span>
					<span
						v-if="activeVersionInfo"
						class="bedrock-badge"
						:class="activeVersionInfo.isInstalled ? 'bedrock-badge-emerald' : 'bedrock-badge-gold'"
					>
						{{ activeVersionInfo.isInstalled ? 'Installed' : 'Not Installed' }}
					</span>
					<span
						v-if="activeVersionInfo?.isGdk"
						class="bedrock-badge bedrock-badge-gold"
					>
						GDK .msixvc
					</span>
				</div>
				<h1 class="hero-title">
					{{ activeInstallation ? activeInstallation.name : 'Minecraft: Bedrock Edition' }}
				</h1>
				<p class="hero-subtitle">
					<template v-if="activeInstallation && activeVersionInfo">
						Version target: <strong class="hero-strong">{{ activeVersionInfo.label }}</strong>
						&middot; Directory:
						<code class="hero-code">{{ activeInstallation.directory_name }}</code>
					</template>
					<template v-else>
						Create or select a Bedrock installation to configure your Windows Release environment.
					</template>
				</p>
			</div>

			<div class="play-bar">
				<div class="play-bar-select">
					<label for="bedrock-play-installation" class="select-label">Installation</label>
					<select
						id="bedrock-play-installation"
						class="bedrock-select"
						:value="store.selectedInstallationId.value ?? ''"
						:disabled="store.installations.value.length === 0 || isLaunching"
						@change="handleInstallationChange"
					>
						<option v-if="store.installations.value.length === 0" value="">
							No installations yet
						</option>
						<option
							v-for="item in store.installations.value"
							:key="item.id"
							:value="item.id"
						>
							{{ item.name }} ({{ resolveVersionInfo(item.version_uuid).label }})
						</option>
					</select>
				</div>

				<div class="play-bar-version">
					<span class="select-label">Active Version</span>
					<span class="version-value">
						{{ activeVersionInfo ? activeVersionInfo.label : 'None selected' }}
					</span>
				</div>

				<div class="play-bar-actions">
					<RouterLink
						to="/bedrock/installations"
						class="bedrock-btn"
						aria-label="Manage Bedrock installations"
					>
						<LayersIcon class="btn-icon" aria-hidden="true" />
						<span>Manage</span>
					</RouterLink>
					<button
						type="button"
						class="bedrock-btn bedrock-btn-primary play-cta"
						:disabled="!activeInstallation || isLaunching"
						:aria-label="
							isLaunching
								? 'Launching Minecraft Bedrock Edition'
								: activeInstallation
									? `Play ${activeInstallation.name}`
									: 'Play Minecraft Bedrock Edition'
						"
						@click="handlePlayClick"
					>
						<RefreshCwIcon v-if="isLaunching" class="btn-icon is-spinning" aria-hidden="true" />
						<PlayIcon v-else class="btn-icon" aria-hidden="true" />
						<span>{{ isLaunching ? 'Launching...' : 'Play' }}</span>
					</button>
				</div>
			</div>
		</section>

		<section
			v-if="activeVersionInfo?.isGdk"
			class="status-panel status-warning"
			role="note"
			aria-label="GDK package format compatibility notice"
		>
			<ShieldAlertIcon class="status-icon icon-warning" aria-hidden="true" />
			<div class="status-copy">
				<strong>GDK .msixvc build detected ({{ activeVersionInfo.label }})</strong>
				<span>
					1.21.120+ GDK .msixvc builds are detected and guarded pending the post-Phase-4 GDK
					adapter. Switch to a UWP .appx Release build to download and play now.
				</span>
				<div class="error-actions">
					<RouterLink to="/bedrock/versions" class="bedrock-btn bedrock-btn-warning">
						<TagIcon class="btn-icon" aria-hidden="true" />
						<span>Go to Versions</span>
					</RouterLink>
					<RouterLink to="/bedrock/installations" class="bedrock-btn">
						<LayersIcon class="btn-icon" aria-hidden="true" />
						<span>Manage Installations</span>
					</RouterLink>
				</div>
			</div>
		</section>

		<section v-if="isLaunching" class="bedrock-card progress-panel" role="status" aria-live="polite">
			<div class="progress-header">
				<div class="progress-title-row">
					<RefreshCwIcon class="progress-spinner is-spinning" />
					<strong class="progress-stage">{{ progressStageLabel }}</strong>
				</div>
				<span class="progress-percent">{{ Math.round(progressPercent) }}%</span>
			</div>
			<div
				class="progress-track"
				role="progressbar"
				:aria-valuenow="Math.round(progressPercent)"
				aria-valuemin="0"
				aria-valuemax="100"
				:aria-label="progressStageLabel"
			>
				<div class="progress-fill" :style="{ width: `${progressPercent}%` }"></div>
			</div>
			<span v-if="launchingInstallationName" class="progress-meta">
				Launching {{ launchingInstallationName }}
			</span>
		</section>

		<div
			v-if="showLaunchSuccess && activeLaunchResult"
			class="status-panel"
			:class="activeLaunchResult.launched ? 'status-success' : 'status-warning'"
			role="status"
		>
			<CheckCircleIcon v-if="activeLaunchResult.launched" class="status-icon icon-emerald" />
			<TriangleAlertIcon v-else class="status-icon icon-warning" />
			<div class="status-copy">
				<template v-if="activeLaunchResult.launched">
					<strong>Launched {{ activeLaunchResult.package_full_name }}</strong>
					<span v-if="activeLaunchResult.backup_id">
						Auto-backup created: <code>{{ activeLaunchResult.backup_id }}</code>
					</span>
					<span v-else>
						Release package registered and launch request completed.
					</span>
				</template>
				<template v-else>
					<strong>Launch unconfirmed</strong>
					<span>
						Package {{ activeLaunchResult.package_full_name }} was registered, but
						minecraft.windows.exe has not appeared yet. Check Windows Task Manager or try
						launching again.
					</span>
					<span v-if="activeLaunchResult.backup_id">
						Auto-backup created: <code>{{ activeLaunchResult.backup_id }}</code>
					</span>
				</template>
			</div>
			<button
				type="button"
				class="icon-dismiss"
				:class="{ 'icon-dismiss-warning': !activeLaunchResult.launched }"
				aria-label="Dismiss launch confirmation"
				@click="dismissLaunchSuccess"
			>
				<XIcon class="btn-icon" />
			</button>
		</div>

		<div v-if="launchErrorMessage" class="status-panel status-error" role="alert">
			<TriangleAlertIcon class="status-icon icon-danger" />
			<div class="status-copy">
				<div class="error-head-row">
					<strong v-if="launchErrorCode">{{ launchErrorCode }}</strong>
					<strong v-else>Launch Failed</strong>
				</div>
				<span>{{ launchErrorMessage }}</span>
				<span v-if="launchErrorHint" class="error-hint">{{ launchErrorHint }}</span>
				<div
					v-if="
						launchErrorCode === 'DEV_MODE_DISABLED' ||
						launchErrorCode === 'GAME_ALREADY_RUNNING' ||
						showVersionsLinkForError ||
						showInstallationsLinkForError
					"
					class="error-actions"
				>
					<button
						v-if="launchErrorCode === 'DEV_MODE_DISABLED'"
						type="button"
						class="bedrock-btn bedrock-btn-warning"
						@click="store.openDeveloperSettings()"
					>
						<ExternalIcon class="btn-icon" aria-hidden="true" />
						<span>Open Developer Settings</span>
					</button>
					<button
						v-if="launchErrorCode === 'DEV_MODE_DISABLED' || launchErrorCode === 'GAME_ALREADY_RUNNING'"
						type="button"
						class="bedrock-btn"
						aria-label="Refresh Status for Windows environment"
						:disabled="store.refreshingStatus.value"
						@click="store.refreshSystemStatus()"
					>
						<RefreshCwIcon
							class="btn-icon"
							:class="{ 'is-spinning': store.refreshingStatus.value }"
							aria-hidden="true"
						/>
						<span>Refresh Status</span>
					</button>
					<RouterLink
						v-if="showVersionsLinkForError"
						to="/bedrock/versions"
						class="bedrock-btn bedrock-btn-primary"
					>
						<TagIcon class="btn-icon" aria-hidden="true" />
						<span>Go to Versions</span>
					</RouterLink>
					<RouterLink
						v-if="showInstallationsLinkForError"
						to="/bedrock/installations"
						class="bedrock-btn"
					>
						<LayersIcon class="btn-icon" aria-hidden="true" />
						<span>Manage Installations</span>
					</RouterLink>
				</div>
			</div>
			<button
				type="button"
				class="icon-dismiss icon-dismiss-danger"
				aria-label="Dismiss launch error"
				@click="launchError = null"
			>
				<XIcon class="btn-icon" />
			</button>
		</div>

		<section class="bedrock-card preflight-card">
			<div class="preflight-header">
				<div class="preflight-title-group">
					<h2 class="section-title">Windows Environment Preflight</h2>
					<p class="section-subtitle">
						Live host readiness read directly from the Windows registry, package manager, and storage.
					</p>
				</div>
				<button
					type="button"
					class="bedrock-btn"
					aria-label="Refresh Status for Windows environment"
					:disabled="store.refreshingStatus.value || store.loading.value"
					@click="store.refreshSystemStatus()"
				>
					<RefreshCwIcon
						class="btn-icon"
						:class="{ 'is-spinning': store.refreshingStatus.value || store.loading.value }"
						aria-hidden="true"
					/>
					<span>Refresh Status</span>
				</button>
			</div>

			<div v-if="store.loading.value && !status" class="preflight-empty">
				<span>Reading Windows environment diagnostics...</span>
			</div>

			<div v-else-if="!status" class="preflight-empty">
				<span>Environment diagnostics are unavailable. Click Refresh Status to retry.</span>
			</div>

			<template v-else>
				<div class="preflight-grid">
					<div class="metric-tile">
						<div class="metric-head">
							<MonitorIcon class="metric-icon" />
							<span class="metric-label">Windows Version</span>
						</div>
						<strong class="metric-value">{{ status.windows_version }}</strong>
						<span class="metric-meta">Build {{ status.windows_build }}</span>
					</div>

					<div class="metric-tile">
						<div class="metric-head">
							<ShieldCheckIcon v-if="status.developer_mode_enabled" class="metric-icon icon-emerald" />
							<ShieldAlertIcon v-else class="metric-icon icon-warning" />
							<span class="metric-label">Developer Mode</span>
						</div>
						<div class="metric-badge-row">
							<span
								class="bedrock-badge"
								:class="status.developer_mode_enabled ? 'bedrock-badge-emerald' : 'bedrock-badge-gold'"
							>
								{{ status.developer_mode_enabled ? 'Enabled' : 'Disabled' }}
							</span>
						</div>
						<span class="metric-meta">
							{{
								status.developer_mode_enabled
									? 'Ready for loose UWP registration'
									: 'Required for loose UWP registration'
							}}
						</span>
					</div>

					<div class="metric-tile">
						<div class="metric-head">
							<PackageIcon class="metric-icon" />
							<span class="metric-label">Microsoft.MinecraftUWP</span>
						</div>
						<strong class="metric-value">
							{{ status.uwp_package_installed ? 'Installed' : 'Not detected' }}
						</strong>
						<span class="metric-meta">
							{{ status.installed_package_version ?? status.installed_package_full_name ?? 'No active UWP package' }}
						</span>
						<span v-if="status.uwp_query_warning" class="metric-warning" role="status">
							{{ status.uwp_query_warning }}
						</span>
					</div>

					<div class="metric-tile">
						<div class="metric-head">
							<CheckCircleIcon
								class="metric-icon"
								:class="status.bedrock_running ? 'icon-warning' : 'icon-emerald'"
							/>
							<span class="metric-label">Game Process</span>
						</div>
						<div class="metric-badge-row">
							<span
								class="bedrock-badge"
								:class="status.bedrock_running ? 'bedrock-badge-gold' : 'bedrock-badge-emerald'"
							>
								{{ status.bedrock_running ? 'Running' : 'Not running' }}
							</span>
						</div>
						<span class="metric-meta">
							{{
								status.bedrock_running
									? 'Close Bedrock before switching versions'
									: 'Safe to modify installations'
							}}
						</span>
					</div>

					<div class="metric-tile">
						<div class="metric-head">
							<DatabaseIcon class="metric-icon" />
							<span class="metric-label">Free Disk</span>
						</div>
						<strong class="metric-value">{{ formatBytesToGb(status.free_disk_bytes) }}</strong>
						<span class="metric-meta">Available on Bedrock data volume</span>
					</div>

					<div class="metric-tile">
						<div class="metric-head">
							<MemoryStickIcon class="metric-icon" />
							<span class="metric-label">Total RAM</span>
						</div>
						<strong class="metric-value">{{ formatBytesToGb(status.total_ram_bytes) }}</strong>
						<span class="metric-meta">Streaming IO tuned for 8 GB systems</span>
					</div>
				</div>

				<div class="storage-footer">
					<div class="data-root-row">
						<div class="data-root-label">
							<FolderIcon class="metric-icon" />
							<span>Isolated Data Root</span>
						</div>
						<code class="data-root-path">{{ status.data_root_path }}</code>
						<span class="data-root-chip">
							<CpuIcon class="chip-icon" />
							Separate from Java
						</span>
					</div>

					<div class="quick-open-row">
						<button
							type="button"
							class="bedrock-btn compact-btn"
							aria-label="Open com.mojang folder"
							@click="store.openDataFolder('com_mojang')"
						>
							<FolderOpenIcon class="btn-icon" aria-hidden="true" />
							<span>Open com.mojang</span>
						</button>
						<button
							type="button"
							class="bedrock-btn compact-btn"
							aria-label="Open Backups folder"
							@click="store.openDataFolder('backups')"
						>
							<FolderOpenIcon class="btn-icon" aria-hidden="true" />
							<span>Open Backups</span>
						</button>
						<button
							type="button"
							class="bedrock-btn compact-btn"
							aria-label="Open Data Root folder"
							@click="store.openDataFolder('root')"
						>
							<FolderOpenIcon class="btn-icon" aria-hidden="true" />
							<span>Open Data Root</span>
						</button>
					</div>
				</div>
			</template>
		</section>
	</div>
</template>

<style scoped>
.play-view {
	display: flex;
	flex-direction: column;
	gap: 1.25rem;
	max-width: 1120px;
	margin: 0 auto;
}

.hero-card {
	position: relative;
	border-radius: 18px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface);
	overflow: hidden;
	display: flex;
	flex-direction: column;
	min-height: 290px;
	justify-content: space-between;
}

.hero-art {
	position: absolute;
	inset: 0;
	pointer-events: none;
	background:
		radial-gradient(640px 260px at 78% 18%, rgba(34, 197, 94, 0.22), transparent 68%),
		radial-gradient(460px 240px at 14% 25%, rgba(245, 158, 11, 0.14), transparent 70%),
		linear-gradient(155deg, #211c17 0%, #141210 62%, #111813 100%);
}

.hero-horizon {
	position: absolute;
	left: -10%;
	right: -10%;
	bottom: 42px;
	height: 160px;
	background: linear-gradient(180deg, transparent 0%, rgba(34, 197, 94, 0.08) 100%);
	border-top: 1px solid rgba(34, 197, 94, 0.16);
	transform: skewY(-2deg);
}

.hero-grid {
	position: absolute;
	inset: 0;
	background-image:
		linear-gradient(rgba(250, 245, 239, 0.03) 1px, transparent 1px),
		linear-gradient(90deg, rgba(250, 245, 239, 0.03) 1px, transparent 1px);
	background-size: 36px 36px;
	mask-image: linear-gradient(180deg, rgba(0, 0, 0, 0.65) 0%, transparent 90%);
}

.hero-content {
	position: relative;
	z-index: 1;
	padding: 2rem 2rem 1.5rem;
	display: flex;
	flex-direction: column;
	gap: 0.75rem;
}

.hero-badges {
	display: flex;
	align-items: center;
	gap: 0.5rem;
	flex-wrap: wrap;
}

.hero-title {
	margin: 0;
	font-size: clamp(1.75rem, 2.8vw, 2.3rem);
	font-weight: 700;
	letter-spacing: -0.025em;
	color: var(--bedrock-text-primary);
}

.hero-subtitle {
	margin: 0;
	font-size: 0.92rem;
	color: var(--bedrock-text-secondary);
	line-height: 1.5;
}

.hero-strong {
	color: var(--bedrock-text-primary);
	font-weight: 600;
}

.hero-code {
	font-family: var(--font-mono, monospace);
	font-size: 0.84rem;
	color: #d1fae5;
	background-color: rgba(20, 18, 16, 0.7);
	border: 1px solid rgba(52, 46, 40, 0.9);
	padding: 0.1rem 0.42rem;
	border-radius: 6px;
}

.play-bar {
	position: relative;
	z-index: 1;
	display: grid;
	grid-template-columns: minmax(220px, 1.4fr) minmax(160px, 0.9fr) auto;
	align-items: end;
	gap: 1rem;
	padding: 1rem 1.5rem;
	background-color: rgba(20, 18, 16, 0.88);
	border-top: 1px solid var(--bedrock-border);
	backdrop-filter: blur(8px);
}

.play-bar-select,
.play-bar-version {
	display: flex;
	flex-direction: column;
	gap: 0.35rem;
	min-width: 0;
}

.select-label {
	font-size: 0.7rem;
	font-weight: 700;
	text-transform: uppercase;
	letter-spacing: 0.05em;
	color: #9e9185;
}

.version-value {
	min-height: 38px;
	display: flex;
	align-items: center;
	font-size: 0.9rem;
	font-weight: 600;
	color: var(--bedrock-text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.play-bar-actions {
	display: flex;
	align-items: center;
	gap: 0.65rem;
	flex-shrink: 0;
}

.play-cta {
	min-width: 136px;
	min-height: 40px;
	font-size: 0.94rem;
}

.progress-panel {
	padding: 1rem 1.25rem;
	display: flex;
	flex-direction: column;
	gap: 0.65rem;
	border-color: rgba(34, 197, 94, 0.38);
}

.progress-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
}

.progress-title-row {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	min-width: 0;
}

.progress-spinner {
	width: 16px;
	height: 16px;
	color: var(--bedrock-accent);
	flex-shrink: 0;
}

.progress-stage {
	font-size: 0.92rem;
	color: var(--bedrock-text-primary);
}

.progress-percent {
	font-family: var(--font-mono, monospace);
	font-size: 0.85rem;
	font-weight: 700;
	color: var(--bedrock-accent-hover);
	flex-shrink: 0;
}

.progress-track {
	width: 100%;
	height: 8px;
	border-radius: 999px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
	overflow: hidden;
}

.progress-fill {
	height: 100%;
	border-radius: 999px;
	background: linear-gradient(90deg, var(--bedrock-accent), var(--bedrock-accent-hover));
	transition: width 0.15s ease;
}

.progress-meta {
	font-size: 0.78rem;
	color: var(--bedrock-text-secondary);
}

.status-panel {
	display: flex;
	align-items: flex-start;
	gap: 0.85rem;
	padding: 0.95rem 1.15rem;
	border-radius: 12px;
}

.status-success {
	background-color: var(--bedrock-accent-soft);
	border: 1px solid rgba(34, 197, 94, 0.38);
}

.status-warning {
	background-color: var(--bedrock-warning-soft);
	border: 1px solid rgba(245, 158, 11, 0.38);
}

.status-error {
	background-color: var(--bedrock-danger-soft);
	border: 1px solid rgba(239, 68, 68, 0.4);
}

.status-icon {
	width: 20px;
	height: 20px;
	flex-shrink: 0;
	margin-top: 0.1rem;
}

.icon-danger {
	color: var(--bedrock-danger);
}

.status-copy {
	display: flex;
	flex-direction: column;
	gap: 0.25rem;
	flex: 1;
	min-width: 0;
	font-size: 0.85rem;
	color: var(--bedrock-text-secondary);
	word-break: break-word;
}

.status-copy strong {
	color: var(--bedrock-text-primary);
	font-size: 0.9rem;
}

.status-copy code {
	font-family: var(--font-mono, monospace);
	font-size: 0.8rem;
	color: #d1fae5;
}

.error-head-row {
	display: flex;
	align-items: center;
	gap: 0.5rem;
}

.error-hint {
	color: #e6ddd2;
	font-size: 0.82rem;
}

.error-actions {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	flex-wrap: wrap;
	margin-top: 0.4rem;
}

.icon-dismiss {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 30px;
	height: 30px;
	border-radius: 8px;
	border: 1px solid rgba(34, 197, 94, 0.32);
	background: transparent;
	color: #86efac;
	cursor: pointer;
	flex-shrink: 0;
}

.icon-dismiss:hover {
	background-color: rgba(34, 197, 94, 0.16);
}

.icon-dismiss-danger {
	border-color: rgba(239, 68, 68, 0.32);
	color: #fca5a5;
}

.icon-dismiss-danger:hover {
	background-color: rgba(239, 68, 68, 0.18);
}

.icon-dismiss-warning {
	border-color: rgba(245, 158, 11, 0.36);
	color: #fcd34d;
}

.icon-dismiss-warning:hover {
	background-color: rgba(245, 158, 11, 0.18);
}

.play-view .bedrock-btn:focus-visible,
.play-view .icon-dismiss:focus-visible,
.play-view .bedrock-select:focus-visible {
	outline: 2px solid var(--bedrock-accent);
	outline-offset: 2px;
}

.preflight-card {
	padding: 1.4rem;
	display: flex;
	flex-direction: column;
	gap: 1.15rem;
}

.preflight-header {
	display: flex;
	align-items: flex-start;
	justify-content: space-between;
	gap: 1rem;
	flex-wrap: wrap;
}

.preflight-title-group {
	display: flex;
	flex-direction: column;
	gap: 0.2rem;
}

.section-title {
	margin: 0;
	font-size: 1.15rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.section-subtitle {
	margin: 0;
	font-size: 0.86rem;
	color: var(--bedrock-text-secondary);
}

.preflight-empty {
	padding: 1.75rem;
	border-radius: 12px;
	background-color: var(--bedrock-bg);
	border: 1px dashed var(--bedrock-border);
	text-align: center;
	color: var(--bedrock-text-secondary);
	font-size: 0.9rem;
}

.preflight-grid {
	display: grid;
	grid-template-columns: repeat(3, minmax(0, 1fr));
	gap: 0.85rem;
}

.metric-tile {
	display: flex;
	flex-direction: column;
	gap: 0.45rem;
	padding: 1rem;
	border-radius: 12px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
	min-width: 0;
}

.metric-head {
	display: flex;
	align-items: center;
	gap: 0.45rem;
}

.metric-icon {
	width: 16px;
	height: 16px;
	color: var(--bedrock-text-secondary);
	flex-shrink: 0;
}

.icon-emerald {
	color: var(--bedrock-accent);
}

.icon-warning {
	color: var(--bedrock-warning);
}

.metric-label {
	font-size: 0.74rem;
	font-weight: 700;
	text-transform: uppercase;
	letter-spacing: 0.04em;
	color: #9e9185;
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.metric-value {
	font-size: 1.05rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.metric-badge-row {
	display: flex;
	align-items: center;
	min-height: 24px;
}

.metric-meta {
	font-size: 0.78rem;
	color: var(--bedrock-text-secondary);
	word-break: break-word;
}

.metric-warning {
	font-size: 0.76rem;
	color: var(--bedrock-warning);
	word-break: break-word;
}

.storage-footer {
	display: flex;
	flex-direction: column;
	gap: 0.75rem;
}

.data-root-row {
	display: flex;
	align-items: center;
	gap: 0.85rem;
	padding: 0.8rem 1rem;
	border-radius: 12px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
	flex-wrap: wrap;
}

.data-root-label {
	display: inline-flex;
	align-items: center;
	gap: 0.45rem;
	font-size: 0.8rem;
	font-weight: 700;
	color: var(--bedrock-text-secondary);
	white-space: nowrap;
}

.data-root-path {
	flex: 1;
	min-width: 180px;
	font-family: var(--font-mono, monospace);
	font-size: 0.82rem;
	color: #e6ddd2;
	word-break: break-all;
}

.data-root-chip {
	display: inline-flex;
	align-items: center;
	gap: 0.35rem;
	padding: 0.22rem 0.58rem;
	border-radius: 999px;
	font-size: 0.72rem;
	font-weight: 600;
	color: #fcd34d;
	background-color: var(--bedrock-gold-soft);
	border: 1px solid rgba(245, 158, 11, 0.32);
	white-space: nowrap;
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

.chip-icon {
	width: 13px;
	height: 13px;
}

.btn-icon {
	width: 15px;
	height: 15px;
}

.is-spinning {
	animation: play-spin 0.9s linear infinite;
}

@keyframes play-spin {
	from {
		transform: rotate(0deg);
	}
	to {
		transform: rotate(360deg);
	}
}

@media (max-width: 960px) {
	.play-bar {
		grid-template-columns: 1fr;
		align-items: stretch;
	}

	.preflight-grid {
		grid-template-columns: repeat(2, minmax(0, 1fr));
	}
}
</style>
