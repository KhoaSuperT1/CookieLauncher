<script setup lang="ts">
import {
	ArrowLeftRightIcon,
	ExternalIcon,
	LayersIcon,
	PlayIcon,
	RefreshCwIcon,
	SettingsIcon,
	TagIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted } from 'vue'
import { RouterLink, RouterView } from 'vue-router'

import CookieLogo from '@/app/shell/CookieLogo.vue'
import { formatBedrockError, isBedrockErrorPayload } from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

import './bedrock-theme.css'

const store = useBedrockStore()

const showDevModeBanner = computed(
	() => store.systemStatus.value !== null && !store.systemStatus.value.developer_mode_enabled,
)

const errorCode = computed(() =>
	isBedrockErrorPayload(store.error.value) ? store.error.value.code : null,
)

const errorText = computed(() =>
	store.error.value ? formatBedrockError(store.error.value) : null,
)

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
		<aside class="bedrock-rail" aria-label="Bedrock Edition navigation">
			<div class="rail-brand">
				<CookieLogo compact :size="28" />
				<div class="rail-brand-text">
					<span class="rail-brand-title">Cookie<span class="rail-brand-gold">Launcher</span></span>
					<div class="rail-brand-meta">
						<span class="rail-edition-label">Bedrock Edition</span>
						<span class="rail-release-chip">Release</span>
					</div>
				</div>
			</div>

			<nav class="rail-nav">
				<RouterLink to="/bedrock/play" class="rail-link">
					<PlayIcon class="rail-icon" />
					<span>Play</span>
				</RouterLink>
				<RouterLink to="/bedrock/installations" class="rail-link">
					<LayersIcon class="rail-icon" />
					<span>Installations</span>
				</RouterLink>
				<RouterLink to="/bedrock/versions" class="rail-link">
					<TagIcon class="rail-icon" />
					<span class="rail-link-label">Versions</span>
					<span
						v-if="store.activeTaskCount.value > 0"
						class="rail-count-badge"
						:aria-label="`${store.activeTaskCount.value} active tasks`"
					>
						{{ store.activeTaskCount.value }}
					</span>
				</RouterLink>
				<RouterLink to="/bedrock/settings" class="rail-link">
					<SettingsIcon class="rail-icon" />
					<span>Content &amp; Settings</span>
				</RouterLink>
			</nav>

			<div class="rail-footer">
				<div v-if="store.selectedInstallation.value" class="rail-active-box">
					<span class="rail-active-label">Active installation</span>
					<span class="rail-active-name">{{ store.selectedInstallation.value.name }}</span>
				</div>
				<RouterLink to="/?switch=1" class="rail-switch-btn">
					<ArrowLeftRightIcon class="rail-icon" />
					<span>Switch Edition</span>
				</RouterLink>
			</div>
		</aside>

		<div class="bedrock-content-area">
			<div v-if="showDevModeBanner" class="bedrock-banner bedrock-banner-warning" role="alert">
				<div class="banner-leading">
					<TriangleAlertIcon class="banner-icon banner-icon-warning" />
					<div class="banner-copy">
						<strong class="banner-title">Windows Developer Mode is disabled</strong>
						<span class="banner-message">
							Developer Mode is required to register loose Microsoft.MinecraftUWP Release packages.
						</span>
					</div>
				</div>
				<div class="banner-actions">
					<button
						type="button"
						class="bedrock-btn bedrock-btn-warning"
						@click="store.openDeveloperSettings()"
					>
						<ExternalIcon class="btn-icon" />
						<span>Open Developer Settings</span>
					</button>
					<button
						type="button"
						class="bedrock-btn"
						:disabled="store.refreshingStatus.value"
						@click="store.refreshSystemStatus()"
					>
						<RefreshCwIcon
							class="btn-icon"
							:class="{ 'is-spinning': store.refreshingStatus.value }"
						/>
						<span>Refresh Status</span>
					</button>
				</div>
			</div>

			<div
				v-if="errorText"
				class="bedrock-banner"
				:class="errorCode === 'GDK_FORMAT_PENDING' ? 'bedrock-banner-warning' : 'bedrock-banner-danger'"
				role="alert"
			>
				<div class="banner-leading">
					<TriangleAlertIcon
						class="banner-icon"
						:class="errorCode === 'GDK_FORMAT_PENDING' ? 'banner-icon-warning' : 'banner-icon-danger'"
					/>
					<div class="banner-copy">
						<strong v-if="errorCode" class="banner-title">{{ errorCode }}</strong>
						<span class="banner-message">{{ errorText }}</span>
					</div>
				</div>
				<button
					type="button"
					class="banner-dismiss"
					aria-label="Dismiss error"
					@click="store.clearError()"
				>
					<XIcon class="btn-icon" />
				</button>
			</div>

			<main class="bedrock-main">
				<RouterView />
			</main>
		</div>
	</div>
</template>

<style scoped>
.bedrock-shell {
	display: grid;
	grid-template-columns: 248px minmax(0, 1fr);
	height: 100%;
	min-height: 0;
	width: 100%;
	overflow: hidden;
}

.bedrock-rail {
	display: flex;
	flex-direction: column;
	gap: 1.25rem;
	padding: 1.1rem 0.9rem;
	background-color: var(--bedrock-surface);
	border-right: 1px solid var(--bedrock-border);
	min-height: 0;
}

.rail-brand {
	display: flex;
	align-items: center;
	gap: 0.65rem;
	padding: 0.4rem 0.45rem 0.85rem;
	border-bottom: 1px solid var(--bedrock-border);
}

.rail-brand-text {
	display: flex;
	flex-direction: column;
	gap: 0.15rem;
	min-width: 0;
}

.rail-brand-title {
	font-size: 0.98rem;
	font-weight: 700;
	letter-spacing: -0.015em;
	color: var(--bedrock-text-primary);
	white-space: nowrap;
}

.rail-brand-gold {
	color: var(--bedrock-gold);
}

.rail-brand-meta {
	display: flex;
	align-items: center;
	gap: 0.4rem;
}

.rail-edition-label {
	font-size: 0.72rem;
	color: var(--bedrock-text-secondary);
	white-space: nowrap;
}

.rail-release-chip {
	padding: 0.08rem 0.42rem;
	border-radius: 999px;
	font-size: 0.62rem;
	font-weight: 700;
	text-transform: uppercase;
	letter-spacing: 0.04em;
	color: #86efac;
	background-color: var(--bedrock-accent-soft);
	border: 1px solid rgba(34, 197, 94, 0.35);
}

.rail-nav {
	display: flex;
	flex-direction: column;
	gap: 0.35rem;
	flex: 1;
}

.rail-link {
	position: relative;
	display: flex;
	align-items: center;
	gap: 0.7rem;
	padding: 0.7rem 0.8rem;
	border-radius: 10px;
	font-size: 0.9rem;
	font-weight: 600;
	color: var(--bedrock-text-secondary);
	text-decoration: none;
	border: 1px solid transparent;
	transition:
		background-color 0.15s ease,
		color 0.15s ease,
		border-color 0.15s ease;
}

.rail-link:hover {
	color: var(--bedrock-text-primary);
	background-color: var(--bedrock-surface-elevated);
}

.rail-link.router-link-active {
	color: #d1fae5;
	background-color: var(--bedrock-accent-soft);
	border-color: rgba(34, 197, 94, 0.32);
}

.rail-link.router-link-active::before {
	content: '';
	position: absolute;
	left: -0.9rem;
	top: 0.55rem;
	bottom: 0.55rem;
	width: 3px;
	border-radius: 0 3px 3px 0;
	background-color: var(--bedrock-accent);
}

.rail-icon {
	width: 18px;
	height: 18px;
	flex-shrink: 0;
}

.rail-link-label {
	flex: 1;
	min-width: 0;
}

.rail-count-badge {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	min-width: 20px;
	height: 20px;
	padding: 0 0.42rem;
	border-radius: 999px;
	background-color: var(--bedrock-accent);
	color: #0b1910;
	font-size: 0.72rem;
	font-weight: 700;
	line-height: 1;
	flex-shrink: 0;
}

.rail-footer {
	display: flex;
	flex-direction: column;
	gap: 0.65rem;
	padding-top: 0.85rem;
	border-top: 1px solid var(--bedrock-border);
}

.rail-active-box {
	display: flex;
	flex-direction: column;
	gap: 0.2rem;
	padding: 0.65rem 0.75rem;
	border-radius: 10px;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
}

.rail-active-label {
	font-size: 0.68rem;
	text-transform: uppercase;
	letter-spacing: 0.05em;
	color: #8f8276;
}

.rail-active-name {
	font-size: 0.84rem;
	font-weight: 600;
	color: var(--bedrock-text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.rail-switch-btn {
	display: flex;
	align-items: center;
	justify-content: center;
	gap: 0.55rem;
	min-height: 40px;
	padding: 0 0.8rem;
	border-radius: 10px;
	background-color: var(--bedrock-surface-elevated);
	border: 1px solid var(--bedrock-border);
	color: var(--bedrock-text-primary);
	font-size: 0.86rem;
	font-weight: 600;
	text-decoration: none;
	transition:
		border-color 0.15s ease,
		background-color 0.15s ease;
}

.rail-switch-btn:hover {
	border-color: var(--bedrock-gold);
	background-color: #2c2621;
}

.bedrock-content-area {
	display: flex;
	flex-direction: column;
	min-width: 0;
	min-height: 0;
	background-color: var(--bedrock-bg);
}

.bedrock-banner {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	padding: 0.8rem 1.35rem;
	border-bottom: 1px solid var(--bedrock-border);
	flex-wrap: wrap;
}

.bedrock-banner-warning {
	background-color: rgba(245, 158, 11, 0.1);
	border-bottom-color: rgba(245, 158, 11, 0.35);
}

.bedrock-banner-danger {
	background-color: rgba(239, 68, 68, 0.1);
	border-bottom-color: rgba(239, 68, 68, 0.35);
}

.banner-leading {
	display: flex;
	align-items: flex-start;
	gap: 0.7rem;
	min-width: 0;
	flex: 1;
}

.banner-icon {
	width: 18px;
	height: 18px;
	flex-shrink: 0;
	margin-top: 0.1rem;
}

.banner-icon-warning {
	color: var(--bedrock-warning);
}

.banner-icon-danger {
	color: var(--bedrock-danger);
}

.banner-copy {
	display: flex;
	flex-direction: column;
	gap: 0.12rem;
	min-width: 0;
}

.banner-title {
	font-size: 0.86rem;
	color: var(--bedrock-text-primary);
}

.banner-message {
	font-size: 0.82rem;
	color: var(--bedrock-text-secondary);
	word-break: break-word;
}

.banner-actions {
	display: flex;
	align-items: center;
	gap: 0.55rem;
	flex-shrink: 0;
}

.banner-dismiss {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 32px;
	height: 32px;
	border-radius: 8px;
	border: 1px solid rgba(239, 68, 68, 0.3);
	background: transparent;
	color: #fca5a5;
	cursor: pointer;
	flex-shrink: 0;
}

.banner-dismiss:hover {
	background-color: rgba(239, 68, 68, 0.18);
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

.bedrock-main {
	flex: 1;
	min-height: 0;
	overflow: auto;
	padding: 1.5rem 1.75rem;
}

@media (max-width: 860px) {
	.bedrock-shell {
		grid-template-columns: 204px minmax(0, 1fr);
	}

	.bedrock-main {
		padding: 1.15rem;
	}
}
</style>
