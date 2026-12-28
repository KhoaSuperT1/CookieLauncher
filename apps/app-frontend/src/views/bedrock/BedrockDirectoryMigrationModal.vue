<script setup lang="ts">
import {
	ArrowDownIcon,
	DatabaseIcon,
	FileIcon,
	FolderIcon,
	RefreshCwIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed } from 'vue'

import {
	type BedrockDirectoryMigrationPlan,
	type BedrockDirectoryMigrationProgressEvent,
	type BedrockErrorPayload,
	type BedrockMigrationStage,
	formatBedrockError,
	isBedrockErrorPayload,
} from '@/platform/bedrock/types'

const props = defineProps<{
	open: boolean
	plan: BedrockDirectoryMigrationPlan | null
	loadingPlan: boolean
	migrating: boolean
	progress: BedrockDirectoryMigrationProgressEvent | null
	error: BedrockErrorPayload | string | null
}>()

const emit = defineEmits<{
	confirm: []
	cancel: []
}>()

const STAGE_LABELS: Record<BedrockMigrationStage, string> = {
	scanning: 'Scanning files...',
	copying: 'Copying files...',
	verifying: 'Verifying integrity (SHA-256)...',
	updating_db: 'Updating database...',
	cleaning_up: 'Cleaning up old folder...',
	completed: 'Completed',
}

const modalTitle = computed(() => {
	if (!props.plan) {
		return 'Move Directory'
	}
	if (props.plan.kind === 'root') {
		return props.plan.is_reset_to_default
			? 'Reset Bedrock Data Directory to Default?'
			: 'Move Bedrock Data Directory?'
	}
	const targetLabel = props.plan.kind === 'versions' ? 'Versions' : 'Backups'
	if (props.plan.is_reset_to_default) {
		return `Reset ${targetLabel} Directory to Default?`
	}
	return `Move ${targetLabel} Directory?`
})

const stageLabel = computed(() => {
	if (!props.progress) {
		return 'Preparing migration...'
	}
	return STAGE_LABELS[props.progress.stage] ?? 'Moving files...'
})

const progressPercent = computed(() => {
	const value = props.progress?.percent ?? 0
	if (!Number.isFinite(value)) {
		return 0
	}
	return Math.max(0, Math.min(100, Math.round(value)))
})

const blockingWarnings = computed<string[]>(() => {
	if (!props.plan) {
		return []
	}
	const warnings: string[] = []
	if (props.plan.bedrock_running) {
		warnings.push('Minecraft Bedrock is currently running. Close the game before moving this directory.')
	}
	if (props.plan.has_active_tasks) {
		warnings.push('Active download or extraction tasks are in progress. Wait for them to finish or cancel them first.')
	}
	if (!props.plan.has_sufficient_space) {
		warnings.push('Insufficient free disk space on the destination drive to safely copy and verify all files.')
	}
	return warnings
})

const canConfirm = computed(() => {
	if (!props.plan || props.loadingPlan || props.migrating) {
		return false
	}
	return (
		!props.plan.same_directory &&
		!props.plan.bedrock_running &&
		!props.plan.has_active_tasks &&
		props.plan.has_sufficient_space
	)
})

const errorCode = computed(() => (isBedrockErrorPayload(props.error) ? props.error.code : null))

const errorMessage = computed(() => {
	if (!props.error) {
		return null
	}
	return isBedrockErrorPayload(props.error) ? props.error.message : formatBedrockError(props.error)
})

const errorHint = computed(() =>
	isBedrockErrorPayload(props.error) ? (props.error.action_hint ?? null) : null,
)

function formatBytes(bytes: number): string {
	if (!Number.isFinite(bytes) || bytes < 0) {
		return 'Unknown'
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

function handleBackdropClick() {
	if (!props.migrating) {
		emit('cancel')
	}
}
</script>

<template>
	<div v-if="open" class="migration-backdrop" @click.self="handleBackdropClick">
		<div
			class="migration-dialog bedrock-card"
			role="dialog"
			aria-modal="true"
			aria-labelledby="directory-migration-title"
		>
			<div class="migration-header">
				<h3 id="directory-migration-title" class="migration-title">{{ modalTitle }}</h3>
				<button
					type="button"
					class="migration-close"
					aria-label="Close modal"
					:disabled="migrating"
					@click="emit('cancel')"
				>
					<XIcon class="btn-icon" aria-hidden="true" />
				</button>
			</div>

			<div class="migration-body">
				<div v-if="loadingPlan" class="migration-loading" role="status">
					<RefreshCwIcon class="loading-icon bedrock-spin" aria-hidden="true" />
					<span>Inspecting folders and available disk space...</span>
				</div>

				<template v-else-if="plan">
					<p v-if="plan.kind === 'root'" class="migration-description">
						Choosing <strong>Yes</strong> safely checkpoints the database, copies all Bedrock files
						(<code>bedrock.db</code>, installations, downloads, and default versions/backups folders)
						to the new path, verifies file integrity (SHA-256 and SQLite integrity check), updates
						paths and settings, and removes the old files. Choosing <strong>No</strong> leaves the
						current directory completely untouched.
					</p>
					<p v-else class="migration-description">
						Choosing <strong>Yes</strong> safely copies all files to the new path, verifies file
						integrity (SHA-256), updates settings, and deletes the old files. Choosing
						<strong>No</strong> leaves the old directory completely untouched.
					</p>

					<div class="path-comparison">
						<div class="path-box">
							<span class="path-label">
								<FolderIcon class="path-icon" aria-hidden="true" />
								<span>Current path</span>
							</span>
							<code class="path-value">{{ plan.source_dir }}</code>
						</div>

						<div class="path-arrow" aria-hidden="true">
							<ArrowDownIcon class="arrow-icon" />
						</div>

						<div class="path-box path-box-target">
							<span class="path-label">
								<FolderIcon class="path-icon icon-amber" aria-hidden="true" />
								<span>New path</span>
							</span>
							<code class="path-value">{{ plan.target_dir }}</code>
						</div>
					</div>

					<div class="meta-badges">
						<span class="bedrock-badge">
							<FileIcon class="badge-icon" aria-hidden="true" />
							<span>{{ plan.file_count }} {{ plan.file_count === 1 ? 'file' : 'files' }}</span>
						</span>
						<span class="bedrock-badge">
							<span>{{ formatBytes(plan.total_bytes) }}</span>
						</span>
						<span
							v-if="plan.free_disk_bytes > 0"
							class="bedrock-badge"
							:class="plan.has_sufficient_space ? 'bedrock-badge-amber' : 'bedrock-badge-danger'"
						>
							<DatabaseIcon class="badge-icon" aria-hidden="true" />
							<span>{{ formatBytes(plan.free_disk_bytes) }} free</span>
						</span>
					</div>

					<div
						v-for="warning in blockingWarnings"
						:key="warning"
						class="migration-alert migration-alert-danger"
						role="alert"
					>
						<TriangleAlertIcon class="alert-icon" aria-hidden="true" />
						<span>{{ warning }}</span>
					</div>

					<div v-if="migrating" class="progress-panel" role="status" aria-live="polite">
						<div class="progress-header">
							<span class="progress-stage">
								<RefreshCwIcon class="stage-spinner bedrock-spin" aria-hidden="true" />
								<span>{{ stageLabel }}</span>
							</span>
							<span class="progress-percent">{{ progressPercent }}%</span>
						</div>

						<div class="progress-track">
							<div class="progress-fill" :style="{ width: `${progressPercent}%` }"></div>
						</div>

						<div v-if="progress" class="progress-metrics">
							<span>{{ progress.processed_files }} / {{ progress.total_files }} files</span>
							<span>{{ formatBytes(progress.copied_bytes) }} / {{ formatBytes(progress.total_bytes) }}</span>
						</div>

						<code
							v-if="progress?.current_file"
							class="progress-file"
							:title="progress.current_file"
						>
							{{ progress.current_file }}
						</code>
					</div>
				</template>

				<div v-if="errorMessage" class="migration-alert migration-alert-danger" role="alert">
					<TriangleAlertIcon class="alert-icon" aria-hidden="true" />
					<div class="error-copy">
						<strong v-if="errorCode">{{ errorCode }}</strong>
						<span>{{ errorMessage }}</span>
						<span v-if="errorHint" class="error-hint">{{ errorHint }}</span>
					</div>
				</div>

				<div class="migration-actions">
					<button
						type="button"
						class="bedrock-btn"
						:disabled="migrating"
						@click="emit('cancel')"
					>
						No, Keep Current Folder
					</button>
					<button
						type="button"
						class="bedrock-btn bedrock-btn-primary"
						:disabled="!canConfirm"
						@click="emit('confirm')"
					>
						<RefreshCwIcon
							v-if="migrating"
							class="btn-icon bedrock-spin"
							aria-hidden="true"
						/>
						<span>{{ migrating ? 'Moving Files...' : 'Yes, Move All Files' }}</span>
					</button>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.migration-backdrop {
	position: fixed;
	inset: 0;
	z-index: 90;
	display: flex;
	align-items: center;
	justify-content: center;
	padding: 1.25rem;
	background-color: rgba(10, 8, 6, 0.8);
}

.migration-dialog {
	width: 100%;
	max-width: 560px;
	max-height: calc(100vh - 2.5rem);
	overflow-y: auto;
	padding: 1.35rem;
	box-shadow: var(--bedrock-shadow-modal);
}

.migration-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 1rem;
	margin-bottom: 0.95rem;
}

.migration-title {
	margin: 0;
	font-size: 1.12rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
}

.migration-close {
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
	flex-shrink: 0;
}

.migration-close:hover:not(:disabled) {
	border-color: var(--bedrock-border-strong);
	color: var(--bedrock-text-primary);
}

.migration-close:disabled {
	opacity: 0.5;
	cursor: not-allowed;
}

.migration-body {
	display: flex;
	flex-direction: column;
	gap: 0.95rem;
}

.migration-loading {
	display: flex;
	align-items: center;
	justify-content: center;
	gap: 0.65rem;
	padding: 2rem 1rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-soft);
	font-size: 0.86rem;
	color: var(--bedrock-text-secondary);
}

.loading-icon {
	width: 18px;
	height: 18px;
	color: var(--bedrock-brand);
	flex-shrink: 0;
}

.migration-description {
	margin: 0;
	font-size: 0.84rem;
	line-height: 1.5;
	color: var(--bedrock-text-default);
}

.path-comparison {
	display: flex;
	flex-direction: column;
	gap: 0.35rem;
}

.path-box {
	display: flex;
	flex-direction: column;
	gap: 0.3rem;
	padding: 0.7rem 0.85rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-soft);
}

.path-box-target {
	border-color: var(--bedrock-brand-border);
	background-color: var(--bedrock-surface-elevated);
}

.path-label {
	display: inline-flex;
	align-items: center;
	gap: 0.35rem;
	font-size: 0.7rem;
	font-weight: 700;
	text-transform: uppercase;
	letter-spacing: 0.04em;
	color: var(--bedrock-text-secondary);
}

.path-icon {
	width: 13px;
	height: 13px;
	flex-shrink: 0;
}

.icon-amber {
	color: var(--bedrock-brand-hover);
}

.path-value {
	font-family: var(--font-mono, monospace);
	font-size: 0.79rem;
	line-height: 1.4;
	color: var(--bedrock-text-primary);
	word-break: break-all;
}

.path-arrow {
	display: flex;
	justify-content: center;
	color: var(--bedrock-brand-hover);
}

.arrow-icon {
	width: 16px;
	height: 16px;
}

.meta-badges {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-wrap: wrap;
}

.badge-icon {
	width: 12px;
	height: 12px;
	flex-shrink: 0;
}

.migration-alert {
	display: flex;
	align-items: flex-start;
	gap: 0.55rem;
	padding: 0.7rem 0.9rem;
	border-radius: 10px;
	font-size: 0.82rem;
	line-height: 1.45;
}

.migration-alert-danger {
	border: 1px solid var(--bedrock-danger-border);
	background-color: var(--bedrock-danger-soft);
	color: var(--bedrock-danger-text);
}

.alert-icon {
	width: 16px;
	height: 16px;
	margin-top: 2px;
	flex-shrink: 0;
}

.error-copy {
	display: flex;
	flex-direction: column;
	gap: 0.14rem;
}

.error-hint {
	color: var(--bedrock-brand-hover);
	font-size: 0.76rem;
}

.progress-panel {
	display: flex;
	flex-direction: column;
	gap: 0.5rem;
	padding: 0.85rem 0.95rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-brand-border);
	background-color: var(--bedrock-surface-soft);
}

.progress-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	font-size: 0.83rem;
}

.progress-stage {
	display: inline-flex;
	align-items: center;
	gap: 0.45rem;
	font-weight: 600;
	color: var(--bedrock-text-primary);
}

.stage-spinner {
	width: 14px;
	height: 14px;
	color: var(--bedrock-brand-hover);
	flex-shrink: 0;
}

.progress-percent {
	font-family: var(--font-mono, monospace);
	font-size: 0.8rem;
	font-weight: 700;
	color: var(--bedrock-brand-hover);
}

.progress-track {
	width: 100%;
	height: 8px;
	border-radius: 9999px;
	overflow: hidden;
	background-color: var(--bedrock-bg);
	border: 1px solid var(--bedrock-border);
}

.progress-fill {
	height: 100%;
	border-radius: 9999px;
	background-color: var(--bedrock-brand);
	transition: width 160ms ease;
}

.progress-metrics {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
	font-size: 0.76rem;
	color: var(--bedrock-text-secondary);
}

.progress-file {
	font-family: var(--font-mono, monospace);
	font-size: 0.73rem;
	color: var(--bedrock-text-secondary);
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.migration-actions {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 0.55rem;
	flex-wrap: wrap;
	margin-top: 0.25rem;
}

.btn-icon {
	width: 14px;
	height: 14px;
	flex-shrink: 0;
}
</style>
