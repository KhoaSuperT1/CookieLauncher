<script setup lang="ts">
import {
	ArrowLeftRightIcon,
	CubeIcon,
	ExternalIcon,
	RefreshCwIcon,
	SettingsIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted } from 'vue'
import { RouterLink, RouterView, useRoute } from 'vue-router'

import CookieLogo from '@/app/shell/CookieLogo.vue'
import { formatBedrockError, isBedrockErrorPayload } from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

import './bedrock-theme.css'

const store = useBedrockStore()
const route = useRoute()

const isSettingsRoute = computed(() => route.path.startsWith('/bedrock/settings'))
const isPlayRoute = computed(() => route.path === '/bedrock/play')

const activeSettingsTab = computed<'general' | 'backups' | 'system'>(() => {
	const tab = route.query.tab
	if (tab === 'backups' || tab === 'system') {
		return tab
	}
	return 'general'
})

const systemStatus = computed(() => store.systemStatus.value)

const selectedVersionFormat = computed(() => {
	const selected = store.selectedInstallation.value
	if (!selected) {
		return null
	}
	return store.resolveEffectiveVersion(selected.version_uuid)?.package_format ?? null
})

const isUwpRelevant = computed(
	() =>
		selectedVersionFormat.value === 'uwp_appx' ||
		systemStatus.value?.installed_package_format === 'uwp_appx',
)

const isGdkRelevant = computed(
	() =>
		selectedVersionFormat.value === 'gdk_msixvc' ||
		systemStatus.value?.installed_package_format === 'gdk_msixvc',
)

const showDevModePill = computed(
	() =>
		systemStatus.value !== null &&
		!systemStatus.value.developer_mode_enabled &&
		isUwpRelevant.value,
)

const showGamingServicesPill = computed(
	() =>
		systemStatus.value !== null &&
		systemStatus.value.gaming_services_installed === false &&
		isGdkRelevant.value,
)

const installedPackagePill = computed(() => {
	const status = systemStatus.value
	if (!status?.uwp_package_installed) {
		return null
	}
	return status.installed_display_version ?? status.installed_package_version ?? null
})

const errorCode = computed(() =>
	isBedrockErrorPayload(store.error.value) ? store.error.value.code : null,
)

const errorText = computed(() =>
	store.error.value ? formatBedrockError(store.error.value) : null,
)

const globalProgress = computed(() => store.globalProgress.value)

const progressBarText = computed(() => {
	const p = globalProgress.value
	if (!p.detail) {
		return p.label
	}
	return `${p.label} • ${p.detail}`
})

const gameTabs = [
	{ label: 'Play', to: '/bedrock/play' },
	{ label: 'Installations', to: '/bedrock/installations' },
	{ label: 'Versions', to: '/bedrock/versions' },
]

const settingsTabs: Array<{ key: 'general' | 'backups' | 'system'; label: string }> = [
	{ key: 'general', label: 'General' },
	{ key: 'backups', label: 'Backups & Data' },
	{ key: 'system', label: 'System' },
]

onMounted(() => {
	store.attachTaskListeners()
	void store.loadAll()
})

onUnmounted(() => {
	store.detachTaskListeners()
})
</script>

<template>
	<div class="bedrock-theme bedrock-shell">
		<aside class="bedrock-sidebar" aria-label="Bedrock Edition sidebar">
			<div class="sidebar-brand">
				<CookieLogo compact :size="28" />
				<div class="sidebar-brand-copy">
					<span class="sidebar-brand-name">Cookie<span class="sidebar-brand-gold">Launcher</span></span>
					<span class="sidebar-brand-edition">Bedrock Edition</span>
				</div>
			</div>

			<nav class="sidebar-nav" aria-label="Bedrock navigation">
				<RouterLink
					to="/bedrock/play"
					class="sidebar-item"
					:class="{ 'is-active': !isSettingsRoute }"
				>
					<span class="sidebar-item-icon-wrap" aria-hidden="true">
						<CubeIcon class="sidebar-icon" />
					</span>
					<span class="sidebar-item-copy">
						<span class="sidebar-item-sub">Minecraft</span>
						<span class="sidebar-item-label">Bedrock</span>
					</span>
					<span
						v-if="store.activeTaskCount.value > 0"
						class="sidebar-count-badge"
						:aria-label="`${store.activeTaskCount.value} active tasks`"
					>
						{{ store.activeTaskCount.value }}
					</span>
				</RouterLink>

				<RouterLink to="/?switch=1" class="sidebar-item">
					<span class="sidebar-item-icon-wrap" aria-hidden="true">
						<ArrowLeftRightIcon class="sidebar-icon" />
					</span>
					<span class="sidebar-item-copy">
						<span class="sidebar-item-sub">Edition</span>
						<span class="sidebar-item-label">Switch to Java</span>
					</span>
				</RouterLink>
			</nav>

			<div class="sidebar-footer">
				<RouterLink
					to="/bedrock/settings"
					class="sidebar-item"
					:class="{ 'is-active': isSettingsRoute }"
				>
					<span class="sidebar-item-icon-wrap" aria-hidden="true">
						<SettingsIcon class="sidebar-icon" />
					</span>
					<span class="sidebar-item-copy">
						<span class="sidebar-item-label">Settings</span>
					</span>
				</RouterLink>
			</div>
		</aside>

		<div class="bedrock-workspace">
			<header class="bedrock-header">
				<template v-if="!isSettingsRoute">
					<div class="header-top-row">
						<h1 class="header-title">MINECRAFT: BEDROCK EDITION</h1>
						<div class="header-pills">
							<span v-if="installedPackagePill" class="header-pill">
								<span class="bedrock-dot bedrock-dot-amber" aria-hidden="true"></span>
								<span>{{ installedPackagePill }}</span>
							</span>
							<RouterLink
								v-if="showGamingServicesPill"
								to="/bedrock/settings?tab=system"
								class="header-pill header-pill-warning"
							>
								<TriangleAlertIcon class="pill-icon" aria-hidden="true" />
								<span>Gaming Services Missing</span>
							</RouterLink>
							<button
								v-if="showDevModePill"
								type="button"
								class="header-pill header-pill-warning"
								@click="store.openDeveloperSettings()"
							>
								<TriangleAlertIcon class="pill-icon" aria-hidden="true" />
								<span>UWP Dev Mode Off</span>
								<ExternalIcon class="pill-icon-sm" aria-hidden="true" />
							</button>
							<button
								v-if="showDevModePill"
								type="button"
								class="header-pill-refresh"
								aria-label="Refresh Windows status"
								:disabled="store.refreshingStatus.value"
								@click="store.refreshSystemStatus()"
							>
								<RefreshCwIcon
									class="pill-icon"
									:class="{ 'bedrock-spin': store.refreshingStatus.value }"
									aria-hidden="true"
								/>
							</button>
						</div>
					</div>
					<nav class="header-tabs" aria-label="Bedrock sections">
						<RouterLink
							v-for="tab in gameTabs"
							:key="tab.to"
							:to="tab.to"
							class="header-tab"
							:class="{ 'is-active': route.path === tab.to }"
						>
							{{ tab.label }}
						</RouterLink>
					</nav>
				</template>

				<template v-else>
					<div class="header-top-row">
						<h1 class="header-title">SETTINGS</h1>
						<div class="header-pills">
							<span class="header-pill">Bedrock Edition</span>
						</div>
					</div>
					<nav class="header-tabs" aria-label="Settings sections">
						<RouterLink
							v-for="tab in settingsTabs"
							:key="tab.key"
							:to="{ path: '/bedrock/settings', query: { tab: tab.key } }"
							class="header-tab"
							:class="{ 'is-active': activeSettingsTab === tab.key }"
						>
							{{ tab.label }}
						</RouterLink>
					</nav>
				</template>
			</header>

			<div v-if="errorText" class="workspace-alert is-danger" role="alert">
				<div class="alert-leading">
					<TriangleAlertIcon class="alert-icon" aria-hidden="true" />
					<div class="alert-copy">
						<strong v-if="errorCode" class="alert-code">{{ errorCode }}</strong>
						<span class="alert-message">{{ errorText }}</span>
					</div>
				</div>
				<button
					type="button"
					class="alert-dismiss"
					aria-label="Dismiss error"
					@click="store.clearError()"
				>
					<XIcon class="alert-close-icon" aria-hidden="true" />
				</button>
			</div>

			<main class="bedrock-main" :class="{ 'is-play-flush': isPlayRoute }">
				<RouterView />
			</main>

			<footer
				v-if="globalProgress.visible"
				class="global-progress-dock"
				role="status"
				aria-live="polite"
			>
				<div class="progress-stack">
					<div class="progress-meta-row">
						<span class="progress-bar-label">{{ progressBarText }}</span>
						<span v-if="!globalProgress.indeterminate" class="progress-bar-percent">
							{{ Math.round(globalProgress.percent) }}%
						</span>
					</div>
					<div class="progress-track-shell">
						<div
							class="progress-bar-fill"
							:class="{ 'is-indeterminate': globalProgress.indeterminate }"
							:style="
								globalProgress.indeterminate
									? undefined
									: { width: `${globalProgress.percent}%` }
							"
						></div>
					</div>
				</div>
				<button
					v-if="globalProgress.cancellable"
					type="button"
					class="bedrock-btn bedrock-btn-icon progress-cancel-btn"
					aria-label="Cancel task"
					@click="store.cancelActiveTask(globalProgress.taskId)"
				>
					<XIcon class="progress-cancel-icon" aria-hidden="true" />
				</button>
			</footer>
		</div>
	</div>
</template>

<style scoped>
.bedrock-shell {
	display: grid;
	grid-template-columns: 204px minmax(0, 1fr);
	height: 100%;
	min-height: 0;
	width: 100%;
	overflow: hidden;
}

.bedrock-sidebar {
	display: flex;
	flex-direction: column;
	background-color: var(--bedrock-sidebar);
	border-right: 1px solid var(--bedrock-border);
	min-height: 0;
	overflow: hidden;
}

.sidebar-brand {
	display: flex;
	align-items: center;
	gap: 0.65rem;
	padding: 0.9rem 0.95rem;
	border-bottom: 1px solid var(--bedrock-border);
	min-height: 80px;
}

.sidebar-brand-copy {
	display: flex;
	flex-direction: column;
	gap: 0.12rem;
	min-width: 0;
}

.sidebar-brand-name {
	font-size: 0.92rem;
	font-weight: 700;
	letter-spacing: -0.015em;
	color: var(--bedrock-text-primary);
	white-space: nowrap;
}

.sidebar-brand-gold {
	color: var(--bedrock-brand);
}

.sidebar-brand-edition {
	font-size: 0.72rem;
	font-weight: 500;
	color: var(--bedrock-text-secondary);
	white-space: nowrap;
}

.sidebar-nav {
	display: flex;
	flex-direction: column;
	gap: 0.3rem;
	padding: 0.75rem 0.6rem;
	flex: 1;
	min-height: 0;
	overflow-y: auto;
}

.sidebar-footer {
	padding: 0.6rem;
	border-top: 1px solid var(--bedrock-border);
}

.sidebar-item {
	position: relative;
	display: flex;
	align-items: center;
	gap: 0.65rem;
	min-height: 44px;
	padding: 0.5rem 0.7rem;
	border-radius: 10px;
	color: var(--bedrock-text-secondary);
	text-decoration: none;
	transition:
		background-color 160ms ease,
		color 160ms ease;
	cursor: pointer;
}

.sidebar-item:hover {
	background-color: var(--bedrock-surface-soft);
	color: var(--bedrock-text-primary);
}

.sidebar-item.is-active {
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-primary);
}

.sidebar-item.is-active::before {
	content: '';
	position: absolute;
	left: -0.6rem;
	top: 10px;
	bottom: 10px;
	width: 3px;
	border-radius: 0 3px 3px 0;
	background-color: var(--bedrock-brand);
}

.sidebar-item-icon-wrap {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 28px;
	height: 28px;
	border-radius: 8px;
	background-color: var(--bedrock-surface-soft);
	border: 1px solid var(--bedrock-border);
	flex-shrink: 0;
}

.sidebar-item.is-active .sidebar-item-icon-wrap {
	background-color: var(--bedrock-brand-soft);
	border-color: var(--bedrock-brand-border);
	color: var(--bedrock-brand-hover);
}

.sidebar-icon {
	width: 15px;
	height: 15px;
}

.sidebar-item-copy {
	display: flex;
	flex-direction: column;
	min-width: 0;
	flex: 1;
}

.sidebar-item-sub {
	font-size: 0.66rem;
	font-weight: 500;
	color: var(--bedrock-text-secondary);
	line-height: 1.15;
}

.sidebar-item-label {
	font-size: 0.84rem;
	font-weight: 600;
	line-height: 1.25;
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.sidebar-count-badge {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	min-width: 20px;
	height: 20px;
	padding: 0 0.38rem;
	border-radius: 9999px;
	background-color: var(--bedrock-brand);
	color: var(--bedrock-brand-contrast);
	font-size: 0.68rem;
	font-weight: 700;
	flex-shrink: 0;
}

.bedrock-workspace {
	display: flex;
	flex-direction: column;
	min-width: 0;
	min-height: 0;
	background-color: var(--bedrock-bg);
}

.bedrock-header {
	display: flex;
	flex-direction: column;
	justify-content: space-between;
	height: 80px;
	padding: 0.9rem 1.5rem 0;
	background-color: var(--bedrock-header);
	border-bottom: 1px solid var(--bedrock-border);
	flex-shrink: 0;
}

.header-top-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	min-width: 0;
}

.header-title {
	margin: 0;
	font-size: 0.78rem;
	font-weight: 700;
	letter-spacing: 0.08em;
	color: var(--bedrock-text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.header-pills {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-shrink: 0;
}

.header-pill {
	display: inline-flex;
	align-items: center;
	gap: 0.4rem;
	height: 26px;
	padding: 0 0.7rem;
	border-radius: 9999px;
	font-size: 0.72rem;
	font-weight: 600;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-default);
	white-space: nowrap;
}

.header-pill-warning {
	border-color: var(--bedrock-brand-border);
	background-color: var(--bedrock-brand-soft);
	color: var(--bedrock-brand-hover);
	text-decoration: none;
	cursor: pointer;
	transition:
		background-color 160ms ease,
		border-color 160ms ease;
}

.header-pill-warning:hover {
	background-color: rgba(245, 158, 11, 0.24);
	border-color: var(--bedrock-brand);
}

.header-pill-refresh {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 26px;
	height: 26px;
	border-radius: 9999px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-secondary);
	cursor: pointer;
	transition:
		color 160ms ease,
		background-color 160ms ease;
}

.header-pill-refresh:hover:not(:disabled) {
	color: var(--bedrock-text-primary);
	background-color: var(--bedrock-border);
}

.pill-icon {
	width: 12px;
	height: 12px;
	flex-shrink: 0;
}

.pill-icon-sm {
	width: 11px;
	height: 11px;
	flex-shrink: 0;
}

.header-tabs {
	display: flex;
	align-items: stretch;
	gap: 0.35rem;
	height: 36px;
}

.header-tab {
	position: relative;
	display: inline-flex;
	align-items: center;
	padding: 0 0.85rem;
	font-size: 0.84rem;
	font-weight: 600;
	color: var(--bedrock-text-secondary);
	text-decoration: none;
	transition: color 160ms ease;
	white-space: nowrap;
}

.header-tab:hover {
	color: var(--bedrock-text-primary);
}

.header-tab.is-active {
	color: var(--bedrock-text-primary);
}

.header-tab.is-active::after {
	content: '';
	position: absolute;
	left: 0.5rem;
	right: 0.5rem;
	bottom: 0;
	height: 2px;
	background-color: var(--bedrock-brand);
	border-radius: 9999px;
}

.workspace-alert {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	padding: 0.6rem 1.25rem;
	border-bottom: 1px solid var(--bedrock-danger-border);
	background-color: var(--bedrock-danger-soft);
	flex-shrink: 0;
}

.alert-leading {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	min-width: 0;
	flex: 1;
}

.alert-icon {
	width: 15px;
	height: 15px;
	color: var(--bedrock-danger-text);
	flex-shrink: 0;
}

.alert-copy {
	display: flex;
	align-items: baseline;
	gap: 0.45rem;
	flex-wrap: wrap;
	min-width: 0;
	font-size: 0.8rem;
}

.alert-code {
	color: var(--bedrock-text-primary);
}

.alert-message {
	color: var(--bedrock-danger-text);
	word-break: break-word;
}

.alert-dismiss {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 28px;
	height: 28px;
	border-radius: 8px;
	border: 1px solid transparent;
	background: transparent;
	color: var(--bedrock-danger-text);
	cursor: pointer;
	flex-shrink: 0;
	transition: background-color 160ms ease;
}

.alert-dismiss:hover {
	background-color: rgba(255, 255, 255, 0.08);
}

.alert-close-icon {
	width: 14px;
	height: 14px;
}

.bedrock-main {
	flex: 1;
	min-height: 0;
	overflow: auto;
	display: flex;
	flex-direction: column;
}

.bedrock-main.is-play-flush {
	overflow: hidden;
}

.global-progress-dock {
	display: flex;
	align-items: center;
	gap: 0.75rem;
	padding: 0.75rem 1.25rem;
	background-color: var(--bedrock-sidebar);
	border-top: 1px solid var(--bedrock-border);
	flex-shrink: 0;
}

.progress-stack {
	display: flex;
	flex-direction: column;
	gap: 0.4rem;
	flex: 1;
	min-width: 0;
}

.progress-meta-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	font-size: 0.78rem;
	font-weight: 600;
	color: var(--bedrock-text-default);
}

.progress-bar-label {
	min-width: 0;
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.progress-bar-percent {
	flex-shrink: 0;
	color: var(--bedrock-brand-hover);
	font-variant-numeric: tabular-nums;
}

.progress-track-shell {
	position: relative;
	height: 8px;
	background-color: var(--bedrock-surface-elevated);
	border-radius: 9999px;
	overflow: hidden;
}

.progress-bar-fill {
	position: absolute;
	top: 0;
	bottom: 0;
	left: 0;
	background: linear-gradient(to right, #d97706 0%, #f59e0b 100%);
	border-radius: 9999px;
	transition: width 180ms ease;
}

.progress-bar-fill.is-indeterminate {
	width: 32%;
	animation: bedrock-indeterminate 1.4s ease-in-out infinite;
}

.progress-cancel-btn {
	flex-shrink: 0;
}

.progress-cancel-icon {
	width: 15px;
	height: 15px;
}

@media (max-width: 780px) {
	.bedrock-shell {
		grid-template-columns: 176px minmax(0, 1fr);
	}

	.bedrock-header {
		padding: 0.75rem 1rem 0;
	}
}
</style>
