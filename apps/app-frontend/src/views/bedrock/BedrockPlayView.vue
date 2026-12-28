<script setup lang="ts">
import {
	CheckCircleIcon,
	CheckIcon,
	ChevronDownIcon,
	CubeIcon,
	ExternalIcon,
	FolderOpenIcon,
	ImportIcon,
	PlusIcon,
	RefreshCwIcon,
	TagIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'

import CookieLogo from '@/app/shell/CookieLogo.vue'
import {
	type BedrockChannel,
	type BedrockErrorPayload,
	type BedrockPackageFormat,
	type BedrockPackageStage,
	type BedrockVersion,
	formatBedrockError,
	formatBedrockImportSummary,
	formatBedrockVersionDisplayName,
	isBedrockErrorPayload,
} from '@/platform/bedrock/types'
import { useBedrockStore } from '@/stores/bedrockStore'

const SYNTHETIC_VERSION_UUIDS = new Set(['latest-release', 'latest-preview', 'latest-beta'])

const STAGE_CTA: Record<BedrockPackageStage, string> = {
	downloading: 'DOWNLOADING...',
	extracting: 'EXTRACTING...',
	backing_up: 'BACKING UP...',
	removing_old: 'SWITCHING...',
	registering: 'REGISTERING...',
	syncing_data: 'SYNCING...',
	launching: 'LAUNCHING...',
	running: 'RUNNING...',
}

const store = useBedrockStore()
const selectorOpen = ref(false)
const selectorRef = ref<HTMLElement | null>(null)
const launchError = ref<BedrockErrorPayload | string | null>(null)
const importError = ref<BedrockErrorPayload | string | null>(null)
const importSuccess = ref<string | null>(null)
const dismissedLaunchKey = ref<string | null>(null)
let successTimer: ReturnType<typeof setTimeout> | null = null
let importSuccessTimer: ReturnType<typeof setTimeout> | null = null

const activeInstallation = computed(() => store.selectedInstallation.value)
const isLaunching = computed(() => store.launchingInstallationId.value !== null)

const concreteVersions = computed(() =>
	store.versions.value.filter((item) => !SYNTHETIC_VERSION_UUIDS.has(item.uuid)),
)

function resolveSyntheticLabel(versionUuid: string): string | null {
	if (versionUuid === 'latest-release') {
		return 'Latest Release'
	}
	if (versionUuid === 'latest-preview') {
		return 'Latest Preview'
	}
	if (versionUuid === 'latest-beta') {
		return 'Latest Beta'
	}
	return null
}

function resolveVersionInfo(versionUuid: string): {
	displayLabel: string
	format: BedrockPackageFormat | null
	formatLabel: string
	channel: BedrockChannel
	isLatest: boolean
	isInstalled: boolean
	concrete: BedrockVersion | null
} {
	const syntheticLabel = resolveSyntheticLabel(versionUuid)
	const isLatest = syntheticLabel !== null
	const concrete = store.resolveEffectiveVersion(versionUuid)
	const format = concrete?.package_format ?? null
	const formatLabel = format === 'gdk_msixvc' ? 'GDK' : format === 'uwp_appx' ? 'UWP' : 'Bedrock'
	const channel: BedrockChannel =
		concrete?.channel ??
		(versionUuid === 'latest-preview'
			? 'preview'
			: versionUuid === 'latest-beta'
				? 'beta'
				: 'release')
	const displayLabel = isLatest
		? concrete
			? `${syntheticLabel} • ${formatBedrockVersionDisplayName(concrete)}`
			: syntheticLabel
		: concrete
			? formatBedrockVersionDisplayName(concrete)
			: 'Release'
	return {
		displayLabel,
		format,
		formatLabel,
		channel,
		isLatest,
		isInstalled: concrete?.status === 'installed',
		concrete,
	}
}

const activeVersionInfo = computed(() =>
	activeInstallation.value ? resolveVersionInfo(activeInstallation.value.version_uuid) : null,
)

const activeVersionTask = computed(() => {
	const concrete = activeVersionInfo.value?.concrete
	if (!concrete) {
		return null
	}
	return store.activeTasks.value[concrete.uuid] ?? null
})

const isBusy = computed(
	() => isLaunching.value || activeVersionTask.value !== null || store.importingContent.value,
)

const playButtonLabel = computed(() => {
	const task = activeVersionTask.value
	if (task) {
		if (task.mode === 'extracting') {
			return 'EXTRACTING...'
		}
		if (task.mode === 'resolving') {
			return 'RESOLVING...'
		}
		if (task.mode === 'verifying') {
			return 'VERIFYING...'
		}
		return 'DOWNLOADING...'
	}
	if (isLaunching.value) {
		const stage = store.packageProgress.value?.stage
		return stage ? STAGE_CTA[stage] : 'LAUNCHING...'
	}
	if (store.importingContent.value) {
		return 'IMPORTING...'
	}
	if (!activeInstallation.value) {
		return 'PLAY'
	}
	return activeVersionInfo.value?.isInstalled ? 'PLAY' : 'INSTALL & PLAY'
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

const showVersionsLinkForError = computed(
	() => launchErrorCode.value === 'VERSION_NOT_INSTALLED',
)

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

const showLaunchToast = computed(
	() => activeLaunchResult.value !== null && activeLaunchKey.value !== dismissedLaunchKey.value,
)

const importErrorCode = computed(() =>
	isBedrockErrorPayload(importError.value) ? importError.value.code : null,
)

const importErrorMessage = computed(() => {
	if (!importError.value) {
		return null
	}
	return isBedrockErrorPayload(importError.value)
		? importError.value.message
		: formatBedrockError(importError.value)
})

const showRefreshingCatalogPill = computed(
	() => store.refreshingVersions.value && concreteVersions.value.length <= 1,
)

function clearSuccessTimer() {
	if (successTimer !== null) {
		clearTimeout(successTimer)
		successTimer = null
	}
}

function clearImportSuccessTimer() {
	if (importSuccessTimer !== null) {
		clearTimeout(importSuccessTimer)
		importSuccessTimer = null
	}
}

watch(
	() => store.selectedInstallationId.value,
	() => {
		launchError.value = null
		importError.value = null
		importSuccess.value = null
		clearImportSuccessTimer()
	},
)

watch([showLaunchToast, activeLaunchResult], ([visible, result]) => {
	clearSuccessTimer()
	if (visible && result?.launched) {
		const key = activeLaunchKey.value
		successTimer = setTimeout(() => {
			if (activeLaunchKey.value === key) {
				dismissedLaunchKey.value = key
			}
		}, 6000)
	}
})

function toggleSelector() {
	selectorOpen.value = !selectorOpen.value
}

function selectAndClose(id: string) {
	store.selectInstallation(id)
	selectorOpen.value = false
}

function handleDocumentPointerDown(event: PointerEvent) {
	if (!selectorOpen.value) {
		return
	}
	const root = selectorRef.value
	const target = event.target as Node | null
	if (root && target && !root.contains(target)) {
		selectorOpen.value = false
	}
}

function handleDocumentKeydown(event: KeyboardEvent) {
	if (event.key === 'Escape' && selectorOpen.value) {
		selectorOpen.value = false
	}
}

async function handlePlayClick() {
	const active = activeInstallation.value
	if (!active || isBusy.value) {
		return
	}
	selectorOpen.value = false
	launchError.value = null
	importError.value = null
	importSuccess.value = null
	clearImportSuccessTimer()
	dismissedLaunchKey.value = null
	const outcome = await store.playInstallation(active.id)
	if (outcome.error) {
		launchError.value = outcome.error
	}
}

function handleOpenFolder() {
	const active = activeInstallation.value
	void store.openDataFolder(active ? `installation:${active.id}` : 'root')
}

async function handleImportContent() {
	const active = activeInstallation.value
	if (!active || isBusy.value) {
		return
	}
	selectorOpen.value = false
	launchError.value = null
	importError.value = null
	importSuccess.value = null
	clearImportSuccessTimer()
	const outcome = await store.pickAndImportContent(active.id)
	if (outcome.cancelled) {
		return
	}
	if (outcome.result) {
		importSuccess.value = formatBedrockImportSummary(outcome.result, active.name)
		importSuccessTimer = setTimeout(() => {
			importSuccess.value = null
		}, 6000)
	} else {
		importError.value = outcome.error ?? 'Failed to import content.'
	}
}

function dismissImportSuccess() {
	clearImportSuccessTimer()
	importSuccess.value = null
}

function dismissLaunchToast() {
	clearSuccessTimer()
	dismissedLaunchKey.value = activeLaunchKey.value
}

onMounted(() => {
	document.addEventListener('pointerdown', handleDocumentPointerDown)
	document.addEventListener('keydown', handleDocumentKeydown)
})

onUnmounted(() => {
	clearSuccessTimer()
	clearImportSuccessTimer()
	document.removeEventListener('pointerdown', handleDocumentPointerDown)
	document.removeEventListener('keydown', handleDocumentKeydown)
})
</script>

<template>
	<div class="play-shell">
		<section class="hero-stage" aria-label="Minecraft Bedrock Edition stage">
			<svg
				class="hero-artwork"
				viewBox="0 0 1200 620"
				preserveAspectRatio="xMidYMid slice"
				aria-hidden="true"
			>
				<defs>
					<linearGradient id="bl-sky" x1="0" y1="0" x2="0" y2="1">
						<stop offset="0%" stop-color="#14100d" />
						<stop offset="46%" stop-color="#271b13" />
						<stop offset="78%" stop-color="#533217" />
						<stop offset="100%" stop-color="#120f0d" />
					</linearGradient>
					<radialGradient id="bl-sun" cx="50%" cy="62%" r="36%">
						<stop offset="0%" stop-color="#f59e0b" stop-opacity="0.4" />
						<stop offset="48%" stop-color="#d97706" stop-opacity="0.16" />
						<stop offset="100%" stop-color="#120f0d" stop-opacity="0" />
					</radialGradient>
					<linearGradient id="bl-vignette" x1="0" y1="0" x2="0" y2="1">
						<stop offset="0%" stop-color="#120f0d" stop-opacity="0.34" />
						<stop offset="56%" stop-color="#120f0d" stop-opacity="0.06" />
						<stop offset="100%" stop-color="#120f0d" stop-opacity="0.92" />
					</linearGradient>
				</defs>

				<rect width="1200" height="620" fill="url(#bl-sky)" />
				<rect width="1200" height="620" fill="url(#bl-sun)" />

				<g opacity="0.24">
					<rect x="130" y="96" width="84" height="14" fill="#fcd34d" />
					<rect x="150" y="84" width="44" height="12" fill="#fde68a" />
					<rect x="920" y="128" width="110" height="16" fill="#f59e0b" />
					<rect x="952" y="114" width="52" height="14" fill="#fcd34d" />
					<rect x="460" y="72" width="60" height="10" fill="#fde68a" />
				</g>

				<rect x="564" y="294" width="72" height="72" fill="#fde68a" opacity="0.16" />
				<rect x="576" y="306" width="48" height="48" fill="#fbbf24" opacity="0.82" />
				<rect x="586" y="316" width="28" height="28" fill="#fef3c7" opacity="0.95" />

				<path
					d="M0 430 H88 V396 H168 V364 H256 V382 H324 V348 H410 V394 H498 V418 H686 V378 H764 V354 H862 V388 H954 V356 H1044 V398 H1136 V374 H1200 V620 H0 Z"
					fill="#231a13"
				/>
				<path
					d="M0 462 H112 V434 H204 V414 H292 V442 H372 V408 H456 V456 H542 V474 H668 V436 H762 V416 H850 V448 H948 V412 H1038 V446 H1128 V424 H1200 V620 H0 Z"
					fill="#1d1611"
				/>
				<path
					d="M0 496 H144 V466 H232 V492 H346 V462 H464 V504 H622 V488 H746 V458 H886 V492 H1014 V460 H1122 V490 H1200 V620 H0 Z"
					fill="#17120e"
				/>

				<g fill="#f59e0b" opacity="0.22">
					<rect x="144" y="466" width="88" height="4" />
					<rect x="346" y="462" width="118" height="4" />
					<rect x="746" y="458" width="140" height="4" />
					<rect x="1014" y="460" width="108" height="4" />
				</g>

				<g>
					<rect x="242" y="438" width="14" height="28" fill="#3a281b" />
					<rect x="228" y="410" width="42" height="30" fill="#4f3723" />
					<rect x="234" y="396" width="30" height="16" fill="#6b4a2b" />
					<rect x="894" y="432" width="14" height="28" fill="#3a281b" />
					<rect x="880" y="404" width="42" height="30" fill="#4f3723" />
					<rect x="886" y="390" width="30" height="16" fill="#6b4a2b" />
					<rect x="938" y="446" width="12" height="22" fill="#3a281b" />
					<rect x="926" y="424" width="36" height="24" fill="#3d2a1b" />
				</g>

				<g>
					<rect x="424" y="434" width="54" height="30" fill="#2b211a" />
					<rect x="418" y="426" width="66" height="10" fill="#5c3a21" />
					<rect x="442" y="444" width="16" height="14" fill="#fbbf24" />
					<rect x="436" y="438" width="28" height="26" fill="#f59e0b" opacity="0.22" />
				</g>

				<path
					d="M0 536 H180 V518 H320 V542 H516 V526 H690 V546 H860 V520 H1040 V538 H1200 V620 H0 Z"
					fill="#120f0d"
				/>
				<rect width="1200" height="620" fill="url(#bl-vignette)" />
			</svg>

			<div class="hero-overlay">
				<div class="hero-title-lockup">
					<CookieLogo compact :size="48" />
					<div class="hero-wordmark">
						<span class="hero-wordmark-main">MINECRAFT</span>
						<span class="hero-wordmark-sub">BEDROCK EDITION</span>
					</div>
				</div>

				<div v-if="showRefreshingCatalogPill" class="catalog-pill" role="status" aria-live="polite">
					<RefreshCwIcon class="pill-spinner bedrock-spin" aria-hidden="true" />
					<span>Syncing version catalog...</span>
				</div>
			</div>

			<div v-if="launchErrorMessage" class="floating-toast toast-danger" role="alert">
				<TriangleAlertIcon class="toast-icon toast-icon-danger" aria-hidden="true" />
				<div class="toast-body">
					<strong class="toast-title">{{ launchErrorCode ?? 'Launch Failed' }}</strong>
					<span class="toast-text">{{ launchErrorMessage }}</span>
					<span v-if="launchErrorHint" class="toast-hint">{{ launchErrorHint }}</span>
					<div
						v-if="
							launchErrorCode === 'DEV_MODE_DISABLED' ||
							launchErrorCode === 'GAME_ALREADY_RUNNING' ||
							showVersionsLinkForError
						"
						class="toast-actions"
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
							:disabled="store.refreshingStatus.value"
							@click="store.refreshSystemStatus()"
						>
							<RefreshCwIcon
								class="btn-icon"
								:class="{ 'bedrock-spin': store.refreshingStatus.value }"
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
					</div>
				</div>
				<button
					type="button"
					class="toast-close"
					aria-label="Dismiss launch error"
					@click="launchError = null"
				>
					<XIcon class="btn-icon" aria-hidden="true" />
				</button>
			</div>

			<div v-else-if="importErrorMessage" class="floating-toast toast-danger" role="alert">
				<TriangleAlertIcon class="toast-icon toast-icon-danger" aria-hidden="true" />
				<div class="toast-body">
					<strong class="toast-title">{{ importErrorCode ?? 'Import Failed' }}</strong>
					<span class="toast-text">{{ importErrorMessage }}</span>
				</div>
				<button
					type="button"
					class="toast-close"
					aria-label="Dismiss import error"
					@click="importError = null"
				>
					<XIcon class="btn-icon" aria-hidden="true" />
				</button>
			</div>

			<div
				v-else-if="importSuccess"
				class="floating-toast toast-success"
				role="status"
			>
				<CheckCircleIcon class="toast-icon toast-icon-amber" aria-hidden="true" />
				<div class="toast-body">
					<strong class="toast-title">Content Imported</strong>
					<span class="toast-text">{{ importSuccess }}</span>
				</div>
				<button
					type="button"
					class="toast-close"
					aria-label="Dismiss import notification"
					@click="dismissImportSuccess"
				>
					<XIcon class="btn-icon" aria-hidden="true" />
				</button>
			</div>

			<div
				v-else-if="showLaunchToast && activeLaunchResult"
				class="floating-toast"
				:class="activeLaunchResult.launched ? 'toast-success' : 'toast-warning'"
				role="status"
			>
				<CheckCircleIcon
					v-if="activeLaunchResult.launched"
					class="toast-icon toast-icon-amber"
					aria-hidden="true"
				/>
				<TriangleAlertIcon v-else class="toast-icon toast-icon-amber" aria-hidden="true" />
				<div class="toast-body">
					<template v-if="activeLaunchResult.launched">
						<strong class="toast-title">Launched Minecraft Bedrock</strong>
						<span v-if="activeLaunchResult.backup_id" class="toast-text">
							Auto-backup created before launch.
						</span>
						<span v-else class="toast-text">
							Package registered and launch request completed.
						</span>
					</template>
					<template v-else>
						<strong class="toast-title">Launch unconfirmed</strong>
						<span class="toast-text">
							Package registered, but minecraft.windows.exe has not appeared yet.
						</span>
					</template>
				</div>
				<button
					type="button"
					class="toast-close"
					aria-label="Dismiss launch notification"
					@click="dismissLaunchToast"
				>
					<XIcon class="btn-icon" aria-hidden="true" />
				</button>
			</div>
		</section>

		<div class="play-dock">
			<div ref="selectorRef" class="selector-wrap">
				<button
					type="button"
					class="selector-trigger"
					:aria-expanded="selectorOpen"
					aria-haspopup="listbox"
					:aria-label="
						activeInstallation
							? `Selected installation ${activeInstallation.name}`
							: 'Select Bedrock installation'
					"
					@click="toggleSelector"
				>
					<span
						class="selector-icon-tile"
						:class="{ 'is-installed': activeVersionInfo?.isInstalled }"
						aria-hidden="true"
					>
						<CubeIcon class="selector-tile-icon" />
					</span>
					<span class="selector-copy">
						<span class="selector-name">
							{{ activeInstallation ? activeInstallation.name : 'No installation' }}
						</span>
						<span class="selector-sub">
							<template v-if="activeVersionInfo">
								{{ activeVersionInfo.displayLabel }}
							</template>
							<template v-else>Create an installation to play</template>
						</span>
					</span>
					<ChevronDownIcon
						class="selector-chevron"
						:class="{ 'is-open': selectorOpen }"
						aria-hidden="true"
					/>
				</button>

				<div v-if="selectorOpen" class="selector-popover" role="listbox" aria-label="Installations">
					<div v-if="store.installations.value.length === 0" class="popover-empty">
						No installations created yet.
					</div>

					<button
						v-for="item in store.installations.value"
						:key="item.id"
						type="button"
						role="option"
						:aria-selected="store.selectedInstallationId.value === item.id"
						class="popover-item"
						:class="{ 'is-selected': store.selectedInstallationId.value === item.id }"
						@click="selectAndClose(item.id)"
					>
						<span
							class="selector-icon-tile"
							:class="{ 'is-installed': resolveVersionInfo(item.version_uuid).isInstalled }"
							aria-hidden="true"
						>
							<CubeIcon class="selector-tile-icon" />
						</span>
						<span class="popover-item-copy">
							<span class="popover-item-name">{{ item.name }}</span>
							<span class="popover-item-meta">
								<span>{{ resolveVersionInfo(item.version_uuid).displayLabel }}</span>
								<span v-if="resolveVersionInfo(item.version_uuid).isInstalled" class="popover-status">
									<span class="bedrock-dot bedrock-dot-amber" aria-hidden="true"></span>
									<span>Installed</span>
								</span>
							</span>
						</span>
						<CheckIcon
							v-if="store.selectedInstallationId.value === item.id"
							class="popover-check"
							aria-hidden="true"
						/>
					</button>

					<div class="popover-divider"></div>
					<RouterLink
						to="/bedrock/installations"
						class="popover-create-link"
						@click="selectorOpen = false"
					>
						<PlusIcon class="btn-icon" aria-hidden="true" />
						<span>New installation</span>
					</RouterLink>
				</div>
			</div>

			<div class="play-cta-slot">
				<button
					type="button"
					class="mc-play-btn"
					:disabled="!activeInstallation || isBusy"
					:aria-label="playButtonLabel"
					@click="handlePlayClick"
				>
					{{ playButtonLabel }}
				</button>
			</div>

			<div class="dock-right">
				<div class="dock-meta">
					<span v-if="activeVersionInfo?.isLatest" class="bedrock-badge bedrock-badge-amber">
						Latest
					</span>
				</div>
				<button
					type="button"
					class="bedrock-btn bedrock-btn-icon"
					:disabled="!activeInstallation || isBusy"
					aria-label="Import World / Pack"
					title="Import World / Pack (.mcworld, .mcpack, .mcaddon, .mctemplate)"
					@click="handleImportContent"
				>
					<ImportIcon class="btn-icon" aria-hidden="true" />
				</button>
				<button
					type="button"
					class="bedrock-btn bedrock-btn-icon"
					aria-label="Open installation folder"
					title="Open installation folder"
					@click="handleOpenFolder"
				>
					<FolderOpenIcon class="btn-icon" aria-hidden="true" />
				</button>
			</div>
		</div>
	</div>
</template>

<style scoped>
.play-shell {
	display: flex;
	flex-direction: column;
	flex: 1;
	min-height: 0;
	width: 100%;
	background-color: var(--bedrock-bg);
}

.hero-stage {
	position: relative;
	flex: 1;
	min-height: 240px;
	overflow: hidden;
	display: flex;
	flex-direction: column;
	align-items: center;
}

.hero-artwork {
	position: absolute;
	inset: 0;
	width: 100%;
	height: 100%;
	display: block;
	pointer-events: none;
}

.hero-overlay {
	position: relative;
	z-index: 1;
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 0.9rem;
	padding-top: clamp(1.75rem, 6vh, 3.6rem);
	padding-inline: 1.5rem;
	text-align: center;
}

.hero-title-lockup {
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 0.65rem;
	animation: bedrock-title-drop 420ms cubic-bezier(0.22, 1, 0.36, 1) both;
}

.hero-wordmark {
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 0.28rem;
}

.hero-wordmark-main {
	font-size: clamp(2.15rem, 4.4vw, 3.3rem);
	font-weight: 800;
	letter-spacing: 0.14em;
	line-height: 1;
	color: var(--bedrock-text-primary);
	text-shadow: 0 8px 24px rgba(0, 0, 0, 0.65);
}

.hero-wordmark-sub {
	font-size: 0.78rem;
	font-weight: 700;
	letter-spacing: 0.32em;
	color: var(--bedrock-brand-hover);
	text-shadow: 0 2px 8px rgba(0, 0, 0, 0.7);
}

.catalog-pill {
	display: inline-flex;
	align-items: center;
	gap: 0.45rem;
	padding: 0.36rem 0.85rem;
	border-radius: 9999px;
	background-color: var(--bedrock-surface);
	border: 1px solid var(--bedrock-border);
	color: var(--bedrock-text-default);
	font-size: 0.76rem;
	font-weight: 600;
}

.pill-spinner {
	width: 13px;
	height: 13px;
	color: var(--bedrock-brand);
}

.floating-toast {
	position: absolute;
	bottom: 24px;
	left: 50%;
	transform: translateX(-50%);
	z-index: 5;
	display: flex;
	align-items: flex-start;
	gap: 0.65rem;
	width: min(620px, calc(100% - 2rem));
	padding: 0.85rem 1rem;
	border-radius: 12px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface);
	box-shadow: var(--bedrock-shadow-modal);
}

.toast-success,
.toast-warning {
	border-color: var(--bedrock-brand-border);
}

.toast-danger {
	border-color: var(--bedrock-danger-border);
}

.toast-icon {
	width: 18px;
	height: 18px;
	margin-top: 1px;
	flex-shrink: 0;
}

.toast-icon-amber {
	color: var(--bedrock-brand-hover);
}

.toast-icon-danger {
	color: var(--bedrock-danger-text);
}

.toast-body {
	display: flex;
	flex-direction: column;
	gap: 0.22rem;
	min-width: 0;
	flex: 1;
}

.toast-title {
	font-size: 0.86rem;
	color: var(--bedrock-text-primary);
}

.toast-text {
	font-size: 0.8rem;
	color: var(--bedrock-text-secondary);
	word-break: break-word;
}

.toast-hint {
	font-size: 0.76rem;
	color: var(--bedrock-brand-hover);
}

.toast-actions {
	display: flex;
	align-items: center;
	gap: 0.45rem;
	flex-wrap: wrap;
	margin-top: 0.4rem;
}

.toast-close {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 28px;
	height: 28px;
	border-radius: 8px;
	border: 1px solid transparent;
	background: transparent;
	color: var(--bedrock-text-secondary);
	cursor: pointer;
	flex-shrink: 0;
	transition:
		background-color 160ms ease,
		color 160ms ease;
}

.toast-close:hover {
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-primary);
}

.play-dock {
	position: relative;
	z-index: 10;
	display: grid;
	grid-template-columns: 280px minmax(0, 1fr) 280px;
	align-items: center;
	height: 76px;
	padding: 0 16px;
	background-color: var(--bedrock-dock);
	border-top: 1px solid var(--bedrock-border);
	flex-shrink: 0;
}

.selector-wrap {
	position: relative;
	width: 270px;
}

.selector-trigger {
	display: flex;
	align-items: center;
	gap: 0.65rem;
	width: 270px;
	height: 50px;
	padding: 0 0.7rem;
	border-radius: 10px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface-elevated);
	color: var(--bedrock-text-primary);
	text-align: left;
	cursor: pointer;
	transition:
		border-color 160ms ease,
		background-color 160ms ease;
}

.selector-trigger:hover {
	border-color: var(--bedrock-border-strong);
	background-color: var(--bedrock-border);
}

.selector-icon-tile {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 32px;
	height: 32px;
	border-radius: 8px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface);
	color: var(--bedrock-text-secondary);
	flex-shrink: 0;
}

.selector-icon-tile.is-installed {
	border-color: var(--bedrock-brand-border);
	background-color: var(--bedrock-brand-soft);
	color: var(--bedrock-brand-hover);
}

.selector-tile-icon {
	width: 17px;
	height: 17px;
}

.selector-copy {
	display: flex;
	flex-direction: column;
	min-width: 0;
	flex: 1;
	gap: 0.1rem;
}

.selector-name {
	font-size: 0.84rem;
	font-weight: 700;
	color: var(--bedrock-text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.selector-sub {
	font-size: 0.72rem;
	color: var(--bedrock-text-secondary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.selector-chevron {
	width: 16px;
	height: 16px;
	color: var(--bedrock-text-secondary);
	flex-shrink: 0;
	transition: transform 180ms ease;
}

.selector-chevron.is-open {
	transform: rotate(180deg);
}

.selector-popover {
	position: absolute;
	bottom: calc(100% + 8px);
	left: 0;
	width: 332px;
	max-height: 300px;
	overflow-y: auto;
	padding: 0.4rem;
	border-radius: 14px;
	border: 1px solid var(--bedrock-border);
	background-color: var(--bedrock-surface);
	box-shadow: var(--bedrock-shadow-popover);
	z-index: 30;
}

.popover-empty {
	padding: 0.85rem 0.65rem;
	font-size: 0.82rem;
	color: var(--bedrock-text-secondary);
	text-align: center;
}

.popover-item {
	display: flex;
	align-items: center;
	gap: 0.65rem;
	width: 100%;
	padding: 0.55rem 0.6rem;
	border-radius: 10px;
	border: 1px solid transparent;
	background: transparent;
	color: var(--bedrock-text-primary);
	text-align: left;
	cursor: pointer;
	transition: background-color 150ms ease;
}

.popover-item:hover {
	background-color: var(--bedrock-surface-soft);
}

.popover-item.is-selected {
	background-color: var(--bedrock-surface-elevated);
}

.popover-item-copy {
	display: flex;
	flex-direction: column;
	min-width: 0;
	flex: 1;
	gap: 0.14rem;
}

.popover-item-name {
	font-size: 0.84rem;
	font-weight: 600;
	color: var(--bedrock-text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.popover-item-meta {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.5rem;
	font-size: 0.72rem;
	color: var(--bedrock-text-secondary);
}

.popover-status {
	display: inline-flex;
	align-items: center;
	gap: 0.3rem;
	flex-shrink: 0;
}

.popover-check {
	width: 15px;
	height: 15px;
	color: var(--bedrock-brand);
	flex-shrink: 0;
}

.popover-divider {
	height: 1px;
	margin: 0.35rem 0.25rem;
	background-color: var(--bedrock-border);
}

.popover-create-link {
	display: flex;
	align-items: center;
	gap: 0.5rem;
	width: 100%;
	padding: 0.58rem 0.7rem;
	border-radius: 10px;
	font-size: 0.82rem;
	font-weight: 600;
	color: var(--bedrock-brand-hover);
	text-decoration: none;
	cursor: pointer;
	transition: background-color 150ms ease;
}

.popover-create-link:hover {
	background-color: var(--bedrock-brand-soft);
}

.play-cta-slot {
	display: flex;
	align-items: center;
	justify-content: center;
}

.dock-right {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 0.55rem;
}

.dock-meta {
	display: flex;
	align-items: center;
	gap: 0.4rem;
	flex-wrap: wrap;
	justify-content: flex-end;
}

.btn-icon {
	width: 15px;
	height: 15px;
	flex-shrink: 0;
}

@media (max-width: 920px) {
	.play-dock {
		grid-template-columns: minmax(180px, 1fr) auto minmax(80px, 1fr);
		gap: 0.6rem;
	}

	.selector-wrap,
	.selector-trigger {
		width: 100%;
		max-width: 240px;
	}

	.dock-meta {
		display: none;
	}
}
</style>
