<script setup lang="ts">
import './bedrock-theme.css'

import {
	ArrowLeftRightIcon,
	CubeIcon,
	ExternalIcon,
	LayersIcon,
	RefreshCwIcon,
	SettingsIcon,
	TagIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { RouterLink, RouterView, useRoute } from 'vue-router'

import CookieLogo from '@/app/shell/CookieLogo.vue'
import bedrockPanoramaUrl from '@/assets/bedrock/bedrock-panorama.jpg'
import { formatBedrockError, isBedrockErrorPayload } from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

const store = useBedrockStore()
const route = useRoute()
const pillRailRef = ref<HTMLElement | null>(null)
const statusPillsRef = ref<HTMLElement | null>(null)
const revealActive = ref(true)
let revealRafId: number | null = null
let isUnmounted = false

const isSettingsRoute = computed(() => route.path.startsWith('/bedrock/settings'))
const isPlayRoute = computed(() => route.path === '/bedrock/play')

const pageTitle = computed(() => {
	if (isSettingsRoute.value) {
		return 'SETTINGS'
	}
	if (route.path.startsWith('/bedrock/installations')) {
		return 'INSTALLATIONS'
	}
	if (route.path.startsWith('/bedrock/versions')) {
		return 'VERSIONS'
	}
	return 'BEDROCK EDITION'
})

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

const hasAnyStatusPill = computed(
	() =>
		Boolean(installedPackagePill.value) || showGamingServicesPill.value || showDevModePill.value,
)

const errorCode = computed(() =>
	isBedrockErrorPayload(store.error.value) ? store.error.value.code : null,
)

const errorText = computed(() => (store.error.value ? formatBedrockError(store.error.value) : null))

const globalProgress = computed(() => store.globalProgress.value)

const progressBarText = computed(() => {
	const p = globalProgress.value
	if (!p.detail) {
		return p.label
	}
	return `${p.label} • ${p.detail}`
})

const settingsTabs: Array<{ key: 'general' | 'backups' | 'system'; label: string }> = [
	{ key: 'general', label: 'General' },
	{ key: 'backups', label: 'Backups & Data' },
	{ key: 'system', label: 'System' },
]

function easeOutCubic(t: number): number {
	return 1 - Math.pow(1 - t, 3)
}

function clamp01(v: number): number {
	return v < 0 ? 0 : v > 1 ? 1 : v
}

function runShellReveal() {
	if (!isPlayRoute.value) {
		revealActive.value = false
		return
	}
	const totalMs = 560
	const startTime = performance.now()
	const railEl = pillRailRef.value
	const pillsEl = statusPillsRef.value

	const step = (now: number) => {
		if (isUnmounted) {
			revealRafId = null
			return
		}
		const elapsed = Math.max(0, now - startTime)
		const rP = easeOutCubic(clamp01((elapsed - 130) / 380))
		const pP = easeOutCubic(clamp01((elapsed - 190) / 360))

		if (railEl) {
			railEl.style.opacity = rP.toFixed(3)
			railEl.style.transform = `translate3d(${(-28 * (1 - rP)).toFixed(2)}px, -50%, 0)`
		}
		if (pillsEl) {
			pillsEl.style.opacity = pP.toFixed(3)
			pillsEl.style.transform = `translate3d(0, ${(-14 * (1 - pP)).toFixed(2)}px, 0)`
		}

		if (elapsed < totalMs) {
			revealRafId = window.requestAnimationFrame(step)
			return
		}
		revealRafId = null
		revealActive.value = false
		for (const el of [railEl, pillsEl]) {
			if (el) {
				el.style.opacity = ''
				el.style.transform = ''
			}
		}
	}

	revealRafId = window.requestAnimationFrame(step)
}

onMounted(() => {
	store.attachTaskListeners()
	void store.loadAll()
	runShellReveal()
})

onUnmounted(() => {
	isUnmounted = true
	if (revealRafId !== null) {
		window.cancelAnimationFrame(revealRafId)
		revealRafId = null
	}
	store.detachTaskListeners()
})
</script>

<template>
	<div
		class="bedrock-theme bedrock-shell"
		:class="{ 'is-pre-reveal': revealActive && isPlayRoute }"
	>
		<div v-if="!isPlayRoute" class="subview-backdrop" aria-hidden="true">
			<img class="subview-backdrop-img" :src="bedrockPanoramaUrl" alt="" draggable="false" />
			<div class="subview-backdrop-tint"></div>
		</div>

		<nav ref="pillRailRef" class="bedrock-pill-rail" aria-label="Bedrock navigation">
			<RouterLink
				v-tooltip.right="'Minecraft: Bedrock Edition'"
				to="/bedrock/play"
				class="rail-brand"
				aria-label="Bedrock Play"
			>
				<CookieLogo compact :size="28" />
			</RouterLink>

			<span class="rail-divider" aria-hidden="true"></span>

			<RouterLink
				v-tooltip.right="'Play'"
				to="/bedrock/play"
				class="rail-item"
				:class="{ 'is-active': isPlayRoute }"
				aria-label="Play"
			>
				<CubeIcon class="rail-icon" aria-hidden="true" />
			</RouterLink>

			<RouterLink
				v-tooltip.right="'Installations'"
				to="/bedrock/installations"
				class="rail-item"
				:class="{ 'is-active': route.path === '/bedrock/installations' }"
				aria-label="Installations"
			>
				<LayersIcon class="rail-icon" aria-hidden="true" />
			</RouterLink>

			<RouterLink
				v-tooltip.right="'Versions'"
				to="/bedrock/versions"
				class="rail-item"
				:class="{ 'is-active': route.path === '/bedrock/versions' }"
				aria-label="Versions"
			>
				<TagIcon class="rail-icon" aria-hidden="true" />
				<span
					v-if="store.activeTaskCount.value > 0"
					class="rail-count-badge"
					:aria-label="`${store.activeTaskCount.value} active tasks`"
				>
					{{ store.activeTaskCount.value }}
				</span>
			</RouterLink>

			<RouterLink
				v-tooltip.right="'Settings'"
				to="/bedrock/settings"
				class="rail-item"
				:class="{ 'is-active': isSettingsRoute }"
				aria-label="Settings"
			>
				<SettingsIcon class="rail-icon" aria-hidden="true" />
			</RouterLink>

			<span class="rail-divider" aria-hidden="true"></span>

			<RouterLink
				v-tooltip.right="'Switch Edition (Java)'"
				to="/?switch=1"
				class="rail-item"
				aria-label="Switch to Java"
			>
				<ArrowLeftRightIcon class="rail-icon" aria-hidden="true" />
			</RouterLink>
		</nav>

		<div class="bedrock-workspace">
			<div
				v-if="isPlayRoute && hasAnyStatusPill"
				ref="statusPillsRef"
				class="floating-status-pills"
			>
				<span v-if="installedPackagePill" class="header-pill is-frosted">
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
					class="header-pill-refresh is-frosted"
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

			<header v-else-if="!isPlayRoute" class="bedrock-sub-header">
				<div class="sub-header-left">
					<h1 class="header-title">{{ pageTitle }}</h1>
					<nav v-if="isSettingsRoute" class="sub-tab-pills" aria-label="Settings sections">
						<RouterLink
							v-for="tab in settingsTabs"
							:key="tab.key"
							:to="{ path: '/bedrock/settings', query: { tab: tab.key } }"
							class="sub-tab-pill"
							:class="{ 'is-active': activeSettingsTab === tab.key }"
						>
							{{ tab.label }}
						</RouterLink>
					</nav>
				</div>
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
			</header>

			<div
				v-if="errorText"
				class="workspace-alert is-danger"
				:class="{ 'is-play-alert': isPlayRoute }"
				role="alert"
			>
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

			<main
				class="bedrock-main"
				:class="{ 'is-play-flush': isPlayRoute, 'is-subview': !isPlayRoute }"
			>
				<RouterView />
			</main>

			<footer
				v-if="globalProgress.visible"
				class="global-progress-dock"
				:class="{ 'is-play-progress': isPlayRoute }"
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
								globalProgress.indeterminate ? undefined : { width: `${globalProgress.percent}%` }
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
.bedrock-shell.is-pre-reveal .bedrock-pill-rail,
.bedrock-shell.is-pre-reveal .floating-status-pills {
	opacity: 0;
	will-change: transform, opacity;
}

.bedrock-shell {
	position: relative;
	display: flex;
	flex-direction: column;
	height: 100%;
	min-height: 0;
	width: 100%;
	overflow: hidden;
}

.subview-backdrop {
	position: absolute;
	inset: 0;
	z-index: 0;
	overflow: hidden;
	pointer-events: none;
}

.subview-backdrop-img {
	position: absolute;
	inset: -6%;
	width: 112%;
	height: 112%;
	object-fit: cover;
	object-position: center 48%;
	filter: blur(18px) brightness(0.42) saturate(0.95);
	transform: scale(1.06);
}

.subview-backdrop-tint {
	position: absolute;
	inset: 0;
	background:
		radial-gradient(75% 60% at 50% 0%, rgba(245, 158, 11, 0.08), transparent 65%),
		linear-gradient(180deg, rgba(18, 15, 13, 0.72) 0%, rgba(18, 15, 13, 0.92) 100%);
}

.bedrock-pill-rail {
	position: absolute;
	left: 16px;
	top: 50%;
	transform: translateY(-50%);
	z-index: 30;
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 8px;
	padding: 10px 8px;
	border-radius: 9999px;
	background-color: rgba(20, 15, 11, 0.84);
	backdrop-filter: blur(14px);
	border: 1px solid rgba(245, 198, 114, 0.28);
	box-shadow:
		0 16px 38px rgba(0, 0, 0, 0.56),
		inset 0 1px 0 rgba(253, 230, 138, 0.14);
}

.rail-brand {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 36px;
	height: 36px;
	border-radius: 9999px;
	text-decoration: none;
	transition: transform 180ms cubic-bezier(0.22, 1, 0.36, 1);
}

.rail-brand:hover {
	transform: scale(1.06);
}

.rail-divider {
	width: 22px;
	height: 1px;
	background-color: rgba(245, 198, 114, 0.24);
	flex-shrink: 0;
}

.rail-item {
	position: relative;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 40px;
	height: 40px;
	border-radius: 9999px;
	border: 1px solid transparent;
	background-color: transparent;
	color: rgba(230, 221, 210, 0.72);
	text-decoration: none;
	cursor: pointer;
	transition:
		background-color 160ms ease,
		border-color 160ms ease,
		color 160ms ease,
		transform 160ms cubic-bezier(0.22, 1, 0.36, 1);
}

.rail-item:hover {
	background-color: rgba(245, 158, 11, 0.14);
	border-color: rgba(245, 198, 114, 0.32);
	color: var(--bedrock-text-primary);
	transform: translateY(-1px);
}

.rail-item.is-active {
	background: linear-gradient(180deg, rgba(245, 182, 70, 0.26) 0%, rgba(217, 119, 6, 0.2) 100%);
	border-color: rgba(253, 230, 138, 0.62);
	color: #fef08a;
	box-shadow: 0 0 18px rgba(245, 158, 11, 0.28);
}

.rail-icon {
	width: 18px;
	height: 18px;
}

.rail-count-badge {
	position: absolute;
	top: -2px;
	right: -2px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	min-width: 18px;
	height: 18px;
	padding: 0 4px;
	border-radius: 9999px;
	background-color: var(--bedrock-brand);
	color: var(--bedrock-brand-contrast);
	font-size: 0.66rem;
	font-weight: 700;
	border: 1.5px solid #140f0b;
}

.bedrock-workspace {
	position: relative;
	z-index: 1;
	display: flex;
	flex-direction: column;
	flex: 1;
	min-width: 0;
	min-height: 0;
}

.floating-status-pills {
	position: absolute;
	top: 14px;
	right: 18px;
	z-index: 25;
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-wrap: wrap;
	justify-content: flex-end;
}

.bedrock-sub-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	min-height: 60px;
	padding: 0.85rem 1.5rem 0.85rem 88px;
	background-color: var(--bedrock-header);
	backdrop-filter: blur(12px);
	border-bottom: 1px solid var(--bedrock-glass-border);
	flex-shrink: 0;
	flex-wrap: wrap;
}

.sub-header-left {
	display: flex;
	align-items: center;
	gap: 1.15rem;
	flex-wrap: wrap;
	min-width: 0;
}

.header-title {
	margin: 0;
	font-size: 0.82rem;
	font-weight: 700;
	letter-spacing: 0.12em;
	color: #faebd0;
	white-space: nowrap;
}

.sub-tab-pills {
	display: inline-flex;
	align-items: center;
	gap: 4px;
	padding: 3px;
	border-radius: 9999px;
	background-color: rgba(18, 14, 11, 0.72);
	border: 1px solid rgba(245, 198, 114, 0.2);
}

.sub-tab-pill {
	display: inline-flex;
	align-items: center;
	height: 28px;
	padding: 0 12px;
	border-radius: 9999px;
	font-size: 0.78rem;
	font-weight: 600;
	color: var(--bedrock-text-secondary);
	text-decoration: none;
	border: 1px solid transparent;
	transition:
		background-color 160ms ease,
		color 160ms ease,
		border-color 160ms ease;
	white-space: nowrap;
}

.sub-tab-pill:hover {
	color: var(--bedrock-text-primary);
	background-color: rgba(245, 158, 11, 0.1);
}

.sub-tab-pill.is-active {
	background: linear-gradient(180deg, rgba(245, 182, 70, 0.24) 0%, rgba(217, 119, 6, 0.18) 100%);
	border-color: rgba(253, 230, 138, 0.44);
	color: #fef3c7;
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
	height: 28px;
	padding: 0 0.75rem;
	border-radius: 9999px;
	font-size: 0.74rem;
	font-weight: 600;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-default);
	white-space: nowrap;
}

.header-pill.is-frosted {
	background-color: rgba(22, 17, 13, 0.78);
	backdrop-filter: blur(12px);
	border-color: rgba(245, 198, 114, 0.26);
	font-family: var(--font-mono, monospace);
}

.header-pill-warning {
	border-color: var(--bedrock-brand-border);
	background-color: rgba(245, 158, 11, 0.18);
	backdrop-filter: blur(12px);
	color: var(--bedrock-brand-hover);
	text-decoration: none;
	cursor: pointer;
	transition:
		background-color 160ms ease,
		border-color 160ms ease;
}

.header-pill-warning:hover {
	background-color: rgba(245, 158, 11, 0.28);
	border-color: var(--bedrock-brand);
}

.header-pill-refresh {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 28px;
	height: 28px;
	border-radius: 9999px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-secondary);
	cursor: pointer;
	transition:
		color 160ms ease,
		background-color 160ms ease;
}

.header-pill-refresh.is-frosted {
	background-color: rgba(22, 17, 13, 0.78);
	backdrop-filter: blur(12px);
	border-color: rgba(245, 198, 114, 0.26);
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

.workspace-alert {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	padding: 0.65rem 1.25rem 0.65rem 88px;
	border-bottom: 1px solid var(--bedrock-danger-border);
	background-color: var(--bedrock-danger-soft);
	backdrop-filter: blur(12px);
	flex-shrink: 0;
}

.workspace-alert.is-play-alert {
	position: absolute;
	top: 52px;
	left: 88px;
	right: 18px;
	max-width: 680px;
	margin: 0 auto;
	z-index: 28;
	padding: 0.65rem 0.9rem;
	border: 1px solid var(--bedrock-danger-border);
	border-radius: 12px;
	background-color: rgba(58, 18, 18, 0.92);
	box-shadow: var(--bedrock-shadow-modal);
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

.bedrock-main.is-subview {
	padding-left: 72px;
}

.global-progress-dock {
	display: flex;
	align-items: center;
	gap: 0.75rem;
	padding: 0.75rem 1.25rem 0.75rem 88px;
	background-color: rgba(22, 17, 13, 0.9);
	backdrop-filter: blur(12px);
	border-top: 1px solid var(--bedrock-glass-border);
	flex-shrink: 0;
}

.global-progress-dock.is-play-progress {
	position: absolute;
	left: 88px;
	right: 18px;
	bottom: 102px;
	max-width: 640px;
	margin: 0 auto;
	z-index: 26;
	padding: 0.7rem 1rem;
	border: 1px solid var(--bedrock-glass-border-strong);
	border-radius: 14px;
	box-shadow: var(--bedrock-shadow-modal);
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
	background-color: rgba(12, 9, 7, 0.8);
	border: 1px solid rgba(245, 198, 114, 0.16);
	border-radius: 9999px;
	overflow: hidden;
}

.progress-bar-fill {
	position: absolute;
	top: 0;
	bottom: 0;
	left: 0;
	background: linear-gradient(to right, #d97706 0%, #f59e0b 55%, #fde68a 100%);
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

@media (max-width: 720px) {
	.bedrock-pill-rail {
		position: relative;
		left: auto;
		top: auto;
		transform: none;
		flex-direction: row;
		justify-content: center;
		margin: 10px auto 0;
		padding: 6px 10px;
	}

	.rail-divider {
		width: 1px;
		height: 22px;
	}

	.bedrock-sub-header {
		padding: 0.75rem 1rem;
		margin-top: 8px;
	}

	.bedrock-main.is-subview {
		padding-left: 0;
	}

	.workspace-alert,
	.global-progress-dock {
		padding-left: 1rem;
	}

	.workspace-alert.is-play-alert,
	.global-progress-dock.is-play-progress {
		left: 12px;
		right: 12px;
		max-width: none;
	}
}
</style>
