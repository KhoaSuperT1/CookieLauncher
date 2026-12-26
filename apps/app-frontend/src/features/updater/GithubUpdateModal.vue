<script setup lang="ts">
import {
	DownloadIcon,
	ExternalIcon,
	RefreshCwIcon,
	ShieldCheckIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted } from 'vue'

import { openExternalUrl } from '@/platform/external-links'

import { useGithubUpdater } from './use-github-updater'

const updater = useGithubUpdater()

const update = computed(() => updater.updateInfo.value)
const isOpen = computed(() => updater.modalOpen.value && update.value !== null)
const isUpdating = computed(() => updater.updating.value)
const isCancelling = computed(() => updater.cancelling.value)
const currentProgress = computed(() => updater.progress.value)
const currentError = computed(() => updater.error.value)
const showProgress = computed(() => isUpdating.value || currentProgress.value !== null)

const trimmedReleaseNotes = computed(() => update.value?.release_notes.trim() ?? '')

const safeReleaseUrl = computed(() => {
	const raw = update.value?.release_url?.trim()
	if (!raw) {
		return null
	}
	try {
		const parsed = new URL(raw)
		return parsed.protocol === 'https:' ? parsed.href : null
	} catch {
		return null
	}
})

const stageLabel = computed(() => {
	switch (currentProgress.value?.stage) {
		case 'downloading':
			return 'Downloading update...'
		case 'verifying':
			return 'Verifying integrity...'
		case 'installing':
		case 'restarting':
			return 'Installing & restarting...'
		default:
			return 'Preparing update...'
	}
})

const isIndeterminate = computed(() => {
	const prog = currentProgress.value
	if (!prog) {
		return true
	}
	if (prog.stage === 'verifying' || prog.stage === 'installing' || prog.stage === 'restarting') {
		return true
	}
	return prog.total_bytes === null || prog.total_bytes <= 0
})

const clampedPercent = computed(() => {
	const raw = currentProgress.value?.percent ?? 0
	if (!Number.isFinite(raw)) {
		return 0
	}
	return Math.max(0, Math.min(100, Math.round(raw)))
})

const transferSummary = computed(() => {
	const prog = currentProgress.value
	if (!prog) {
		return ''
	}
	const downloaded = formatBytes(prog.downloaded_bytes)
	if (prog.total_bytes !== null && prog.total_bytes > 0) {
		return `${downloaded} / ${formatBytes(prog.total_bytes)}`
	}
	return downloaded
})

const formattedSpeed = computed(() => {
	const prog = currentProgress.value
	if (!prog || prog.stage !== 'downloading' || !Number.isFinite(prog.speed_bps) || prog.speed_bps <= 0) {
		return ''
	}
	return formatSpeed(prog.speed_bps)
})

function formatBytes(bytes: number): string {
	if (!Number.isFinite(bytes) || bytes < 0) {
		return '0 B'
	}
	if (bytes < 1024) {
		return `${Math.round(bytes)} B`
	}
	if (bytes < 1024 ** 2) {
		return `${(bytes / 1024).toFixed(1)} KB`
	}
	if (bytes < 1024 ** 3) {
		return `${(bytes / 1024 ** 2).toFixed(1)} MB`
	}
	return `${(bytes / 1024 ** 3).toFixed(2)} GB`
}

function formatSpeed(bytesPerSecond: number): string {
	if (bytesPerSecond >= 1024 ** 2) {
		return `${(bytesPerSecond / 1024 ** 2).toFixed(2)} MB/s`
	}
	if (bytesPerSecond >= 1024) {
		return `${(bytesPerSecond / 1024).toFixed(1)} KB/s`
	}
	return `${Math.round(bytesPerSecond)} B/s`
}

function handleKeydown(event: KeyboardEvent): void {
	if (event.key === 'Escape' && isOpen.value && !isUpdating.value) {
		event.preventDefault()
		updater.dismissModal()
	}
}

function handleBackdropClick(): void {
	if (!isUpdating.value) {
		updater.dismissModal()
	}
}

function handleOpenRelease(): void {
	if (safeReleaseUrl.value) {
		void openExternalUrl(safeReleaseUrl.value)
	}
}

onMounted(() => {
	window.addEventListener('keydown', handleKeydown)
})

onUnmounted(() => {
	window.removeEventListener('keydown', handleKeydown)
})
</script>

<template>
	<Teleport to="body">
		<div
			v-if="isOpen && update"
			class="cu-backdrop"
			@click.self="handleBackdropClick"
		>
			<div
				class="cu-dialog"
				role="dialog"
				aria-modal="true"
				aria-labelledby="github-update-title"
			>
				<div class="cu-header">
					<div class="cu-header-main">
						<div class="cu-badge-icon" aria-hidden="true">
							<DownloadIcon class="cu-icon-md" />
						</div>
						<div class="cu-title-group">
							<h2 id="github-update-title" class="cu-title">Update Available</h2>
							<p v-if="update.release_name" class="cu-subtitle">
								{{ update.release_name }}
							</p>
						</div>
					</div>
					<button
						type="button"
						class="cu-close-btn"
						aria-label="Close update dialog"
						:disabled="isUpdating"
						@click="updater.dismissModal()"
					>
						<XIcon class="cu-icon-sm" />
					</button>
				</div>

				<div class="cu-body">
					<div class="cu-version-row">
						<div class="cu-version-flow">
							<span class="cu-version-chip cu-version-current">
								v{{ update.current_version }}
							</span>
							<span class="cu-version-arrow" aria-hidden="true">→</span>
							<span class="cu-version-chip cu-version-latest">
								v{{ update.latest_version }}
							</span>
						</div>
						<div class="cu-meta-group">
							<span v-if="update.asset_size > 0" class="cu-size-badge">
								{{ formatBytes(update.asset_size) }}
							</span>
							<button
								v-if="safeReleaseUrl"
								type="button"
								class="cu-link-btn"
								@click="handleOpenRelease"
							>
								<span>Release</span>
								<ExternalIcon class="cu-icon-xs" />
							</button>
						</div>
					</div>

					<div class="cu-safety-box">
						<ShieldCheckIcon class="cu-safety-icon" aria-hidden="true" />
						<p class="cu-safety-text">
							Safe update: Your Minecraft worlds, instances, settings, and backups will NOT be
							modified or deleted.
						</p>
					</div>

					<div v-if="trimmedReleaseNotes" class="cu-notes-section">
						<span class="cu-section-label">Release notes</span>
						<div class="cu-notes-box">{{ trimmedReleaseNotes }}</div>
					</div>

					<div v-if="showProgress && currentProgress" class="cu-progress-section">
						<div class="cu-progress-header">
							<div class="cu-progress-stage">
								<RefreshCwIcon class="cu-spinner-icon" aria-hidden="true" />
								<span>{{ stageLabel }}</span>
							</div>
							<span v-if="!isIndeterminate" class="cu-progress-percent">
								{{ clampedPercent }}%
							</span>
						</div>

						<div
							class="cu-progress-track"
							role="progressbar"
							aria-valuemin="0"
							aria-valuemax="100"
							:aria-valuenow="isIndeterminate ? undefined : clampedPercent"
							:aria-label="stageLabel"
						>
							<div
								class="cu-progress-fill"
								:class="{ 'cu-progress-indeterminate': isIndeterminate }"
								:style="isIndeterminate ? undefined : { width: `${clampedPercent}%` }"
							/>
						</div>

						<div class="cu-progress-footer">
							<div class="cu-progress-stats">
								<span>{{ transferSummary }}</span>
								<span v-if="formattedSpeed" class="cu-progress-speed">
									{{ formattedSpeed }}
								</span>
							</div>
							<button
								v-if="currentProgress.stage === 'downloading'"
								type="button"
								class="cu-cancel-btn"
								:disabled="isCancelling"
								@click="updater.cancelUpdate()"
							>
								{{ isCancelling ? 'Cancelling...' : 'Cancel' }}
							</button>
						</div>
					</div>

					<div v-if="currentError" class="cu-error-banner" role="alert">
						<TriangleAlertIcon class="cu-error-icon" aria-hidden="true" />
						<p class="cu-error-text">{{ currentError }}</p>
					</div>
				</div>

				<div v-if="!isUpdating" class="cu-footer">
					<button
						type="button"
						class="cu-btn cu-btn-secondary"
						@click="updater.skipUpdate()"
					>
						No, Skip v{{ update.latest_version }}
					</button>
					<button
						type="button"
						class="cu-btn cu-btn-primary"
						@click="updater.installUpdate()"
					>
						<DownloadIcon class="cu-icon-sm" aria-hidden="true" />
						<span>Yes, Update Now</span>
					</button>
				</div>
			</div>
		</div>
	</Teleport>
</template>

<style scoped>
.cu-backdrop {
	position: fixed;
	inset: 0;
	z-index: 200;
	display: flex;
	align-items: center;
	justify-content: center;
	padding: 1.25rem;
	background: rgba(18, 15, 13, 0.8);
	backdrop-filter: blur(6px);
}

.cu-dialog {
	width: 100%;
	max-width: 520px;
	max-height: calc(100vh - 2.5rem);
	display: flex;
	flex-direction: column;
	background: #1b1714;
	border: 1px solid #332b24;
	border-radius: 16px;
	box-shadow:
		0 24px 64px rgba(0, 0, 0, 0.65),
		0 0 0 1px rgba(245, 158, 11, 0.08);
	color: #faf5ef;
	overflow: hidden;
}

.cu-header {
	display: flex;
	align-items: flex-start;
	justify-content: space-between;
	gap: 1rem;
	padding: 1.25rem 1.35rem 1rem;
	border-bottom: 1px solid #332b24;
	background: linear-gradient(180deg, #211c18 0%, #1b1714 100%);
}

.cu-header-main {
	display: flex;
	align-items: center;
	gap: 0.85rem;
	min-width: 0;
}

.cu-badge-icon {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 40px;
	height: 40px;
	border-radius: 12px;
	background: rgba(245, 158, 11, 0.14);
	border: 1px solid rgba(245, 158, 11, 0.34);
	color: #fbbf24;
	flex-shrink: 0;
}

.cu-title-group {
	display: flex;
	flex-direction: column;
	gap: 0.15rem;
	min-width: 0;
}

.cu-title {
	margin: 0;
	font-size: 1.12rem;
	font-weight: 700;
	line-height: 1.25;
	color: #faf5ef;
}

.cu-subtitle {
	margin: 0;
	font-size: 0.82rem;
	color: #b0a395;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.cu-close-btn {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 32px;
	height: 32px;
	border-radius: 8px;
	border: 1px solid #332b24;
	background: #27211c;
	color: #b0a395;
	cursor: pointer;
	flex-shrink: 0;
	transition:
		background-color 140ms ease,
		border-color 140ms ease,
		color 140ms ease;
}

.cu-close-btn:hover:not(:disabled) {
	background: #332b24;
	border-color: #453a30;
	color: #faf5ef;
}

.cu-close-btn:disabled {
	opacity: 0.45;
	cursor: not-allowed;
}

.cu-body {
	display: flex;
	flex-direction: column;
	gap: 0.95rem;
	padding: 1.15rem 1.35rem;
	overflow-y: auto;
}

.cu-version-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	flex-wrap: wrap;
	gap: 0.65rem;
	padding: 0.7rem 0.85rem;
	border-radius: 12px;
	background: #211c18;
	border: 1px solid #332b24;
}

.cu-version-flow {
	display: flex;
	align-items: center;
	gap: 0.5rem;
}

.cu-version-chip {
	display: inline-flex;
	align-items: center;
	padding: 0.22rem 0.6rem;
	border-radius: 999px;
	font-size: 0.78rem;
	font-weight: 700;
	font-variant-numeric: tabular-nums;
}

.cu-version-current {
	background: #27211c;
	border: 1px solid #453a30;
	color: #e6ddd2;
}

.cu-version-latest {
	background: rgba(245, 158, 11, 0.16);
	border: 1px solid rgba(245, 158, 11, 0.48);
	color: #fbbf24;
}

.cu-version-arrow {
	color: #b0a395;
	font-size: 0.9rem;
	font-weight: 600;
}

.cu-meta-group {
	display: flex;
	align-items: center;
	gap: 0.5rem;
}

.cu-size-badge {
	display: inline-flex;
	align-items: center;
	padding: 0.2rem 0.55rem;
	border-radius: 8px;
	background: #120f0d;
	border: 1px solid #332b24;
	color: #e6ddd2;
	font-size: 0.74rem;
	font-weight: 600;
	font-variant-numeric: tabular-nums;
}

.cu-link-btn {
	display: inline-flex;
	align-items: center;
	gap: 0.3rem;
	padding: 0.22rem 0.55rem;
	border-radius: 8px;
	border: 1px solid #332b24;
	background: #27211c;
	color: #e6ddd2;
	font-size: 0.74rem;
	font-weight: 600;
	cursor: pointer;
	transition:
		background-color 140ms ease,
		border-color 140ms ease,
		color 140ms ease;
}

.cu-link-btn:hover {
	background: #332b24;
	border-color: #453a30;
	color: #fbbf24;
}

.cu-safety-box {
	display: flex;
	align-items: flex-start;
	gap: 0.65rem;
	padding: 0.78rem 0.9rem;
	border-radius: 12px;
	background: rgba(245, 158, 11, 0.08);
	border: 1px solid rgba(245, 158, 11, 0.26);
}

.cu-safety-icon {
	width: 18px;
	height: 18px;
	color: #fbbf24;
	flex-shrink: 0;
	margin-top: 1px;
}

.cu-safety-text {
	margin: 0;
	font-size: 0.82rem;
	line-height: 1.45;
	color: #e6ddd2;
}

.cu-notes-section {
	display: flex;
	flex-direction: column;
	gap: 0.45rem;
}

.cu-section-label {
	font-size: 0.72rem;
	font-weight: 700;
	letter-spacing: 0.05em;
	text-transform: uppercase;
	color: #b0a395;
}

.cu-notes-box {
	max-height: 190px;
	overflow-y: auto;
	padding: 0.8rem 0.9rem;
	border-radius: 12px;
	background: #120f0d;
	border: 1px solid #332b24;
	color: #e6ddd2;
	font-size: 0.82rem;
	line-height: 1.5;
	white-space: pre-wrap;
	word-break: break-word;
}

.cu-progress-section {
	display: flex;
	flex-direction: column;
	gap: 0.6rem;
	padding: 0.9rem;
	border-radius: 12px;
	background: #211c18;
	border: 1px solid #332b24;
}

.cu-progress-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
}

.cu-progress-stage {
	display: flex;
	align-items: center;
	gap: 0.5rem;
	font-size: 0.84rem;
	font-weight: 600;
	color: #faf5ef;
}

.cu-spinner-icon {
	width: 15px;
	height: 15px;
	color: #fbbf24;
	flex-shrink: 0;
	animation: cu-spin 1.1s linear infinite;
}

.cu-progress-percent {
	font-size: 0.82rem;
	font-weight: 700;
	font-variant-numeric: tabular-nums;
	color: #fbbf24;
}

.cu-progress-track {
	position: relative;
	width: 100%;
	height: 8px;
	border-radius: 999px;
	background: #120f0d;
	border: 1px solid #332b24;
	overflow: hidden;
}

.cu-progress-fill {
	height: 100%;
	border-radius: 999px;
	background: linear-gradient(90deg, #d97706 0%, #f59e0b 60%, #fbbf24 100%);
	transition: width 180ms ease;
}

.cu-progress-indeterminate {
	position: absolute;
	top: 0;
	bottom: 0;
	width: 42%;
	animation: cu-indeterminate 1.4s ease-in-out infinite;
}

.cu-progress-footer {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	min-height: 28px;
}

.cu-progress-stats {
	display: flex;
	align-items: center;
	gap: 0.65rem;
	font-size: 0.78rem;
	color: #b0a395;
	font-variant-numeric: tabular-nums;
}

.cu-progress-speed {
	color: #e6ddd2;
	font-weight: 600;
}

.cu-cancel-btn {
	padding: 0.3rem 0.7rem;
	border-radius: 8px;
	border: 1px solid #453a30;
	background: #27211c;
	color: #e6ddd2;
	font-size: 0.76rem;
	font-weight: 600;
	cursor: pointer;
	transition:
		background-color 140ms ease,
		border-color 140ms ease,
		color 140ms ease;
}

.cu-cancel-btn:hover:not(:disabled) {
	background: #332b24;
	border-color: #f59e0b;
	color: #faf5ef;
}

.cu-cancel-btn:disabled {
	opacity: 0.55;
	cursor: not-allowed;
}

.cu-error-banner {
	display: flex;
	align-items: flex-start;
	gap: 0.6rem;
	padding: 0.75rem 0.85rem;
	border-radius: 10px;
	background: rgba(220, 38, 38, 0.14);
	border: 1px solid rgba(248, 113, 113, 0.35);
	color: #fca5a5;
}

.cu-error-icon {
	width: 16px;
	height: 16px;
	flex-shrink: 0;
	margin-top: 1px;
}

.cu-error-text {
	margin: 0;
	font-size: 0.8rem;
	line-height: 1.4;
	word-break: break-word;
}

.cu-footer {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	flex-wrap: wrap;
	gap: 0.65rem;
	padding: 1rem 1.35rem 1.2rem;
	border-top: 1px solid #332b24;
	background: #211c18;
}

.cu-btn {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	gap: 0.45rem;
	padding: 0.58rem 1rem;
	border-radius: 10px;
	font-size: 0.84rem;
	font-weight: 700;
	line-height: 1.2;
	cursor: pointer;
	transition:
		background-color 140ms ease,
		border-color 140ms ease,
		color 140ms ease,
		transform 100ms ease;
}

.cu-btn:active {
	transform: translateY(1px);
}

.cu-btn-secondary {
	background: #27211c;
	border: 1px solid #453a30;
	color: #e6ddd2;
}

.cu-btn-secondary:hover {
	background: #332b24;
	border-color: #5c4e41;
	color: #faf5ef;
}

.cu-btn-primary {
	background: #f59e0b;
	border: 1px solid #fbbf24;
	color: #120f0d;
}

.cu-btn-primary:hover {
	background: #fbbf24;
	border-color: #fde68a;
}

.cu-icon-md {
	width: 20px;
	height: 20px;
}

.cu-icon-sm {
	width: 16px;
	height: 16px;
}

.cu-icon-xs {
	width: 13px;
	height: 13px;
}

@keyframes cu-spin {
	from {
		transform: rotate(0deg);
	}
	to {
		transform: rotate(360deg);
	}
}

@keyframes cu-indeterminate {
	0% {
		left: -42%;
	}
	100% {
		left: 100%;
	}
}

@media (prefers-reduced-motion: reduce) {
	.cu-spinner-icon {
		animation: none;
	}

	.cu-progress-indeterminate {
		animation: none;
		left: 0;
		width: 100%;
		opacity: 0.65;
	}

	.cu-progress-fill,
	.cu-close-btn,
	.cu-link-btn,
	.cu-cancel-btn,
	.cu-btn {
		transition: none;
	}
}
</style>
