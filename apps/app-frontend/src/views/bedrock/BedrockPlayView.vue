<script setup lang="ts">
import {
	CheckCircleIcon,
	CheckIcon,
	ChevronDownIcon,
	CubeIcon,
	DownloadIcon,
	ExternalIcon,
	FolderOpenIcon,
	ImportIcon,
	PlayIcon,
	PlusIcon,
	RefreshCwIcon,
	TagIcon,
	TriangleAlertIcon,
	XIcon,
} from '@modrinth/assets'
import { Button } from '@modrinth/ui'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'

import bedrockPanoramaUrl from '@/assets/bedrock/bedrock-panorama.jpg'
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
	downloading: 'Downloading...',
	extracting: 'Extracting...',
	backing_up: 'Backing up...',
	removing_old: 'Switching...',
	registering: 'Registering...',
	syncing_data: 'Syncing...',
	launching: 'Launching...',
	running: 'Running...',
}

interface Spring {
	v: number
	vel: number
}

interface FireflyParticle {
	x: number
	y: number
	vx: number
	vy: number
	size: number
	alpha: number
	phase: number
	square: boolean
	hot: boolean
}

interface BurstSpark {
	active: boolean
	x: number
	y: number
	vx: number
	vy: number
	size: number
	life: number
	maxLife: number
	square: boolean
	hot: boolean
}

const store = useBedrockStore()
const selectorOpen = ref(false)
const selectorRef = ref<HTMLElement | null>(null)
const stageRef = ref<HTMLElement | null>(null)
const bgRef = ref<HTMLImageElement | null>(null)
const cloudsRef = ref<HTMLDivElement | null>(null)
const foregroundRef = ref<HTMLDivElement | null>(null)
const canvasRef = ref<HTMLCanvasElement | null>(null)
const bridgeRef = ref<HTMLDivElement | null>(null)

const isEntering = ref(false)
const isPlayHovered = ref(false)
const launchError = ref<BedrockErrorPayload | string | null>(null)
const importError = ref<BedrockErrorPayload | string | null>(null)
const importSuccess = ref<string | null>(null)
const dismissedLaunchKey = ref<string | null>(null)

let successTimer: ReturnType<typeof setTimeout> | null = null
let importSuccessTimer: ReturnType<typeof setTimeout> | null = null
let enterTimer: number | null = null
let rafId: number | null = null
let resizeObserver: ResizeObserver | null = null
let hibernationObserver: MutationObserver | null = null
let motionMediaQuery: MediaQueryList | null = null
let canvasCtx: CanvasRenderingContext2D | null = null
let prefersReducedMotion = false
let isPageHidden = false
let isHibernated = false
let isUnmounted = false
let lastT = 0
let stageWidth = 1280
let stageHeight = 720

const ptr = { x: 0, y: 0, tx: 0, ty: 0 }
const makeSpring = (v: number): Spring => ({ v, vel: 0 })
const bgX = makeSpring(0)
const bgY = makeSpring(0)
const cloudX = makeSpring(0)
const cloudY = makeSpring(0)
const fgX = makeSpring(0)
const fgY = makeSpring(0)

const FIREFLY_COUNT = 36
const MAX_SPARKS = 40
const fireflies: FireflyParticle[] = []
const sparks: BurstSpark[] = []
let sparkCursor = 0

function stepSpring(
	s: Spring,
	goal: number,
	stiffness: number,
	damping: number,
	dt: number,
): number {
	if (prefersReducedMotion) {
		s.v = goal
		s.vel = 0
		return goal
	}
	const force = (goal - s.v) * stiffness
	const accel = force - s.vel * damping
	s.vel += accel * dt
	s.v += s.vel * dt
	return s.v
}

function seedFirefly(p: FireflyParticle, randomY: boolean) {
	p.x = Math.random() * stageWidth
	p.y = randomY ? Math.random() * stageHeight : stageHeight + 12 + Math.random() * 48
	p.vx = (Math.random() - 0.5) * 14
	p.vy = -(14 + Math.random() * 28)
	p.size = Math.random() > 0.36 ? 2 + Math.floor(Math.random() * 3) : 2.5 + Math.random() * 2.5
	p.alpha = 0.25 + Math.random() * 0.55
	p.phase = Math.random() * Math.PI * 2
	p.square = Math.random() > 0.38
	p.hot = Math.random() > 0.48
}

for (let i = 0; i < FIREFLY_COUNT; i += 1) {
	const p: FireflyParticle = {
		x: 0,
		y: 0,
		vx: 0,
		vy: 0,
		size: 3,
		alpha: 0.4,
		phase: 0,
		square: true,
		hot: true,
	}
	seedFirefly(p, true)
	fireflies.push(p)
}

for (let i = 0; i < MAX_SPARKS; i += 1) {
	sparks.push({
		active: false,
		x: 0,
		y: 0,
		vx: 0,
		vy: 0,
		size: 3,
		life: 0,
		maxLife: 1,
		square: true,
		hot: true,
	})
}

function spawnSpark(x: number, y: number, vx: number, vy: number, size: number, maxLife: number) {
	if (prefersReducedMotion || isPageHidden || isHibernated) {
		return
	}
	const sp = sparks[sparkCursor]
	sparkCursor = (sparkCursor + 1) % MAX_SPARKS
	sp.active = true
	sp.x = x
	sp.y = y
	sp.vx = vx
	sp.vy = vy
	sp.size = size
	sp.life = 0
	sp.maxLife = maxLife
	sp.square = Math.random() > 0.35
	sp.hot = Math.random() > 0.42
}

function burstFromBridge(count: number) {
	if (prefersReducedMotion || isPageHidden || isHibernated) {
		return
	}
	const stageRect = stageRef.value?.getBoundingClientRect()
	const bridgeRect = bridgeRef.value?.getBoundingClientRect()
	const cx =
		stageRect && bridgeRect
			? bridgeRect.left - stageRect.left + bridgeRect.width * 0.5
			: stageWidth * 0.5
	const cy =
		stageRect && bridgeRect
			? bridgeRect.top - stageRect.top + bridgeRect.height * 0.45
			: stageHeight - 62
	for (let i = 0; i < count; i += 1) {
		const ang = -Math.PI * 0.94 + Math.random() * Math.PI * 0.88
		const spd = 48 + Math.random() * 145
		spawnSpark(
			cx + (Math.random() - 0.5) * 140,
			cy + (Math.random() - 0.5) * 18,
			Math.cos(ang) * spd,
			Math.sin(ang) * spd - 24,
			Math.random() > 0.4 ? 3 + Math.floor(Math.random() * 2) : 2.5 + Math.random() * 2,
			0.55 + Math.random() * 0.55,
		)
	}
}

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
			return 'Extracting...'
		}
		if (task.mode === 'resolving') {
			return 'Resolving...'
		}
		if (task.mode === 'verifying') {
			return 'Verifying...'
		}
		return 'Downloading...'
	}
	if (isLaunching.value) {
		const stage = store.packageProgress.value?.stage
		return stage ? STAGE_CTA[stage] : 'Launching...'
	}
	if (store.importingContent.value) {
		return 'Importing...'
	}
	if (!activeInstallation.value) {
		return 'Play'
	}
	return activeVersionInfo.value?.isInstalled ? 'Play' : 'Install & Play'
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

const showVersionsLinkForError = computed(() => launchErrorCode.value === 'VERSION_NOT_INSTALLED')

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

function resizeCanvas() {
	const stage = stageRef.value
	const canvas = canvasRef.value
	if (!stage || !canvas) {
		return
	}
	const rect = stage.getBoundingClientRect()
	const dpr = Math.min(window.devicePixelRatio || 1, 2)
	stageWidth = Math.max(1, rect.width)
	stageHeight = Math.max(1, rect.height)
	canvas.width = Math.floor(stageWidth * dpr)
	canvas.height = Math.floor(stageHeight * dpr)
	if (canvasCtx) {
		canvasCtx.setTransform(dpr, 0, 0, dpr, 0, 0)
	}
}

function shouldRunAnimation(): boolean {
	return !isUnmounted && !prefersReducedMotion && !isPageHidden && !isHibernated
}

function resetParallaxTransforms() {
	if (bgRef.value) {
		bgRef.value.style.transform = 'translate3d(0, 0, 0) scale(1.05)'
	}
	if (cloudsRef.value) {
		cloudsRef.value.style.transform = 'translate3d(0, 0, 0)'
	}
	if (foregroundRef.value) {
		foregroundRef.value.style.transform = 'translate3d(0, 0, 0)'
	}
}

function stopAnimationLoop() {
	if (rafId !== null) {
		window.cancelAnimationFrame(rafId)
		rafId = null
	}
}

function startAnimationLoop() {
	if (rafId !== null || !shouldRunAnimation()) {
		return
	}
	lastT = performance.now()
	rafId = window.requestAnimationFrame(animate)
}

function syncAnimationState() {
	if (shouldRunAnimation()) {
		startAnimationLoop()
	} else {
		stopAnimationLoop()
		if (prefersReducedMotion) {
			resetParallaxTransforms()
			if (canvasCtx) {
				canvasCtx.clearRect(0, 0, stageWidth, stageHeight)
			}
		}
	}
}

function animate(now: number) {
	if (!shouldRunAnimation()) {
		rafId = null
		return
	}
	const rawDt = now - lastT
	lastT = now
	const dt = Math.min(0.036, Math.max(0.001, rawDt * 0.001))
	const t = now * 0.001

	const blend = Math.min(1, dt * 5.2)
	ptr.x += (ptr.tx - ptr.x) * blend
	ptr.y += (ptr.ty - ptr.y) * blend

	const bx = stepSpring(bgX, -ptr.x * 11, 130, 19, dt)
	const by = stepSpring(bgY, -ptr.y * 7, 130, 19, dt)
	const cx = stepSpring(cloudX, -ptr.x * 20, 115, 18, dt)
	const cy = stepSpring(cloudY, -ptr.y * 10, 115, 18, dt)
	const fx = stepSpring(fgX, -ptr.x * 28, 120, 19, dt)
	const fy = stepSpring(fgY, -ptr.y * 12, 120, 19, dt)

	if (bgRef.value) {
		const scale = 1.055 + Math.sin(t * 0.28) * 0.012
		bgRef.value.style.transform = `translate3d(${bx.toFixed(2)}px, ${by.toFixed(2)}px, 0) scale(${scale.toFixed(4)})`
	}
	if (cloudsRef.value) {
		cloudsRef.value.style.transform = `translate3d(${cx.toFixed(2)}px, ${cy.toFixed(2)}px, 0)`
	}
	if (foregroundRef.value) {
		foregroundRef.value.style.transform = `translate3d(${fx.toFixed(2)}px, ${fy.toFixed(2)}px, 0)`
	}

	if (canvasCtx) {
		canvasCtx.clearRect(0, 0, stageWidth, stageHeight)
		const speedBoost = isBusy.value ? 2.1 : isPlayHovered.value ? 1.45 : 1
		for (let i = 0; i < fireflies.length; i += 1) {
			const p = fireflies[i]
			p.x += (p.vx + Math.sin(t * 0.85 + p.phase) * 9) * dt * speedBoost
			p.y += p.vy * dt * speedBoost
			if (p.y < -14 || p.x < -24 || p.x > stageWidth + 24) {
				seedFirefly(p, false)
			}
			const lifeFade = Math.max(0, Math.min(1, p.y / (stageHeight * 0.56)))
			const flicker = 0.65 + Math.sin(t * 2.9 + p.phase) * 0.35
			canvasCtx.globalAlpha = p.alpha * lifeFade * flicker
			canvasCtx.fillStyle = p.hot ? '#fde68a' : '#f59e0b'
			if (p.square) {
				canvasCtx.fillRect(p.x, p.y, p.size, p.size)
			} else {
				canvasCtx.beginPath()
				canvasCtx.arc(p.x, p.y, p.size * 0.55, 0, Math.PI * 2)
				canvasCtx.fill()
			}
		}

		for (let i = 0; i < MAX_SPARKS; i += 1) {
			const sp = sparks[i]
			if (!sp.active) {
				continue
			}
			sp.life += dt
			if (sp.life >= sp.maxLife) {
				sp.active = false
				continue
			}
			sp.x += sp.vx * dt
			sp.y += sp.vy * dt
			sp.vx *= 1 - 1.8 * dt
			sp.vy -= 26 * dt
			const k = 1 - sp.life / sp.maxLife
			canvasCtx.globalAlpha = Math.max(0, k * k * 0.95)
			canvasCtx.fillStyle = sp.hot ? '#fef08a' : '#f59e0b'
			if (sp.square) {
				const sz = sp.size * (0.6 + k * 0.5)
				canvasCtx.fillRect(sp.x, sp.y, sz, sz)
			} else {
				canvasCtx.beginPath()
				canvasCtx.arc(sp.x, sp.y, sp.size * 0.55, 0, Math.PI * 2)
				canvasCtx.fill()
			}
		}
		canvasCtx.globalAlpha = 1
	}

	rafId = window.requestAnimationFrame(animate)
}

function onStagePointerMove(event: PointerEvent) {
	const stage = stageRef.value
	if (!stage) {
		return
	}
	const r = stage.getBoundingClientRect()
	ptr.tx = ((event.clientX - r.left) / Math.max(1, r.width)) * 2 - 1
	ptr.ty = ((event.clientY - r.top) / Math.max(1, r.height)) * 2 - 1
	const bridge = bridgeRef.value
	if (bridge) {
		const br = bridge.getBoundingClientRect()
		const mx = ((event.clientX - br.left) / Math.max(1, br.width)) * 100
		const my = ((event.clientY - br.top) / Math.max(1, br.height)) * 100
		bridge.style.setProperty('--mx', `${mx.toFixed(1)}%`)
		bridge.style.setProperty('--my', `${my.toFixed(1)}%`)
	}
}

function onStagePointerLeave() {
	ptr.tx = 0
	ptr.ty = 0
}

function onMotionPreferenceChange(event: MediaQueryListEvent) {
	prefersReducedMotion = event.matches
	if (prefersReducedMotion) {
		isEntering.value = false
	}
	syncAnimationState()
}

function onVisibilityChange() {
	isPageHidden = document.hidden
	syncAnimationState()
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
	burstFromBridge(12)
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
	burstFromBridge(24)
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
	motionMediaQuery = window.matchMedia('(prefers-reduced-motion: reduce)')
	prefersReducedMotion = motionMediaQuery.matches
	motionMediaQuery.addEventListener('change', onMotionPreferenceChange)

	isPageHidden = document.hidden
	document.addEventListener('visibilitychange', onVisibilityChange)

	isHibernated = document.documentElement.classList.contains('game-running-hibernated')
	if (typeof MutationObserver !== 'undefined') {
		hibernationObserver = new MutationObserver(() => {
			const next = document.documentElement.classList.contains('game-running-hibernated')
			if (next !== isHibernated) {
				isHibernated = next
				syncAnimationState()
			}
		})
		hibernationObserver.observe(document.documentElement, {
			attributes: true,
			attributeFilter: ['class'],
		})
	}

	if (!prefersReducedMotion) {
		isEntering.value = true
		enterTimer = window.setTimeout(() => {
			if (!isUnmounted) {
				isEntering.value = false
			}
		}, 1000)
	}

	if (canvasRef.value) {
		canvasCtx = canvasRef.value.getContext('2d')
	}
	resizeCanvas()
	if (stageRef.value && typeof ResizeObserver !== 'undefined') {
		resizeObserver = new ResizeObserver(resizeCanvas)
		resizeObserver.observe(stageRef.value)
	}

	document.addEventListener('pointerdown', handleDocumentPointerDown)
	document.addEventListener('keydown', handleDocumentKeydown)
	syncAnimationState()
})

onUnmounted(() => {
	isUnmounted = true
	stopAnimationLoop()
	clearSuccessTimer()
	clearImportSuccessTimer()
	if (enterTimer !== null) {
		window.clearTimeout(enterTimer)
		enterTimer = null
	}
	resizeObserver?.disconnect()
	resizeObserver = null
	hibernationObserver?.disconnect()
	hibernationObserver = null
	motionMediaQuery?.removeEventListener('change', onMotionPreferenceChange)
	motionMediaQuery = null
	document.removeEventListener('visibilitychange', onVisibilityChange)
	document.removeEventListener('pointerdown', handleDocumentPointerDown)
	document.removeEventListener('keydown', handleDocumentKeydown)
})
</script>

<template>
	<div
		ref="stageRef"
		class="play-panorama"
		:class="{ 'is-entering': isEntering }"
		aria-label="Minecraft Bedrock Edition stage"
		@pointermove="onStagePointerMove"
		@pointerleave="onStagePointerLeave"
	>
		<div class="panorama-layer" aria-hidden="true">
			<img ref="bgRef" class="panorama-bg" :src="bedrockPanoramaUrl" alt="" draggable="false" />
			<div class="panorama-glow"></div>
			<div class="panorama-vignette"></div>
		</div>

		<div ref="cloudsRef" class="panorama-clouds" aria-hidden="true">
			<svg class="clouds-svg" viewBox="0 0 1440 240" preserveAspectRatio="xMidYMin slice">
				<g fill="#fde68a" opacity="0.09">
					<rect x="86" y="42" width="128" height="16" />
					<rect x="116" y="28" width="68" height="14" />
					<rect x="520" y="26" width="84" height="12" />
					<rect x="1090" y="54" width="152" height="16" />
					<rect x="1128" y="40" width="76" height="14" />
					<rect x="1290" y="102" width="96" height="12" />
					<rect x="260" y="114" width="104" height="12" />
				</g>
			</svg>
		</div>

		<div ref="foregroundRef" class="panorama-foreground" aria-hidden="true">
			<div class="lantern-pool lantern-left"></div>
			<div class="lantern-pool lantern-right"></div>
			<svg class="ridge-svg" viewBox="0 0 1440 160" preserveAspectRatio="xMidYMax slice">
				<path
					d="M0 104 H72 V78 H148 V96 H224 V118 H340 V132 H1090 V118 H1206 V92 H1292 V74 H1372 V98 H1440 V160 H0 Z"
					fill="#0e0a08"
					opacity="0.72"
				/>
				<g fill="#f59e0b" opacity="0.22">
					<rect x="72" y="78" width="76" height="3" />
					<rect x="1292" y="74" width="80" height="3" />
				</g>
			</svg>
		</div>

		<div class="panorama-grain" aria-hidden="true"></div>
		<canvas ref="canvasRef" class="panorama-canvas" aria-hidden="true"></canvas>

		<div class="hero-overlay">
			<div class="hero-title-lockup">
				<h1 class="hero-wordmark-main">MINECRAFT</h1>
				<div class="crest-divider" aria-hidden="true">
					<span class="crest-line"></span>
					<span class="crest-diamond"></span>
					<span class="crest-line right"></span>
				</div>
				<span class="hero-wordmark-sub">BEDROCK EDITION</span>
			</div>

			<div v-if="showRefreshingCatalogPill" class="catalog-pill" role="status" aria-live="polite">
				<RefreshCwIcon class="pill-spinner bedrock-spin" aria-hidden="true" />
				<span>Syncing version catalog...</span>
			</div>
		</div>

		<div
			v-if="launchErrorMessage"
			class="floating-toast toast-danger"
			:class="{ 'has-progress-dock': store.globalProgress.value.visible }"
			role="alert"
		>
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
						v-if="
							launchErrorCode === 'DEV_MODE_DISABLED' || launchErrorCode === 'GAME_ALREADY_RUNNING'
						"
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

		<div
			v-else-if="importErrorMessage"
			class="floating-toast toast-danger"
			:class="{ 'has-progress-dock': store.globalProgress.value.visible }"
			role="alert"
		>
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
			:class="{ 'has-progress-dock': store.globalProgress.value.visible }"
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
			:class="[
				activeLaunchResult.launched ? 'toast-success' : 'toast-warning',
				{ 'has-progress-dock': store.globalProgress.value.visible },
			]"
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
					<span v-else class="toast-text"> Package registered and launch request completed. </span>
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

		<div class="bridge-positioner">
			<div ref="bridgeRef" class="launch-bridge">
				<div class="bridge-fx-clip" aria-hidden="true">
					<div class="bridge-glint"></div>
					<div class="bridge-furnace-strip">
						<span
							class="bridge-furnace-fill"
							:class="{ 'is-active': isPlayHovered || isBusy }"
						></span>
					</div>
				</div>
				<span class="rivet tl" aria-hidden="true"></span>
				<span class="rivet tr" aria-hidden="true"></span>
				<span class="rivet bl" aria-hidden="true"></span>
				<span class="rivet br" aria-hidden="true"></span>

				<div class="bridge-core">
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

						<div
							v-if="selectorOpen"
							class="selector-popover"
							role="listbox"
							aria-label="Installations"
						>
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
										<span
											v-if="resolveVersionInfo(item.version_uuid).isInstalled"
											class="popover-status"
										>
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
						<Button
							type="colored"
							color="brand"
							size="xl"
							native-type="button"
							class="java-play-btn"
							:disabled="!activeInstallation || isBusy"
							:aria-label="playButtonLabel"
							@click="handlePlayClick"
							@pointerenter="isPlayHovered = true"
							@pointerleave="isPlayHovered = false"
						>
							<RefreshCwIcon v-if="isBusy" class="bedrock-spin" aria-hidden="true" />
							<PlayIcon v-else-if="activeVersionInfo?.isInstalled" aria-hidden="true" />
							<DownloadIcon v-else aria-hidden="true" />
							<span>{{ playButtonLabel }}</span>
						</Button>
					</div>

					<div class="dock-right">
						<div class="dock-meta">
							<span v-if="activeVersionInfo?.isLatest" class="bedrock-badge bedrock-badge-amber">
								Latest
							</span>
						</div>
						<button
							type="button"
							class="bedrock-btn bedrock-btn-icon bridge-icon-btn"
							:disabled="!activeInstallation || isBusy"
							aria-label="Import World / Pack"
							title="Import World / Pack (.mcworld, .mcpack, .mcaddon, .mctemplate)"
							@click="handleImportContent"
						>
							<ImportIcon class="btn-icon" aria-hidden="true" />
						</button>
						<button
							type="button"
							class="bedrock-btn bedrock-btn-icon bridge-icon-btn"
							aria-label="Open installation folder"
							title="Open installation folder"
							@click="handleOpenFolder"
						>
							<FolderOpenIcon class="btn-icon" aria-hidden="true" />
						</button>
					</div>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.play-panorama {
	position: relative;
	display: flex;
	flex-direction: column;
	justify-content: space-between;
	flex: 1;
	min-height: 260px;
	width: 100%;
	overflow: hidden;
	background-color: #120f0d;
}

.panorama-layer {
	position: absolute;
	inset: 0;
	z-index: 0;
	overflow: hidden;
	pointer-events: none;
}

.panorama-bg {
	position: absolute;
	inset: -5%;
	width: 110%;
	height: 110%;
	object-fit: cover;
	object-position: center 54%;
	transform: translate3d(0, 0, 0) scale(1.05);
	will-change: transform;
}

.panorama-glow {
	position: absolute;
	inset: 0;
	background:
		radial-gradient(56% 42% at 50% 48%, rgba(251, 191, 36, 0.16) 0%, transparent 72%),
		radial-gradient(64% 40% at 50% 92%, rgba(194, 65, 12, 0.16) 0%, transparent 70%);
	animation: bedrock-hearth-breathe 5.8s ease-in-out infinite alternate;
}

.panorama-vignette {
	position: absolute;
	inset: 0;
	background:
		linear-gradient(
			180deg,
			rgba(12, 9, 7, 0.56) 0%,
			rgba(12, 9, 7, 0.14) 30%,
			rgba(12, 9, 7, 0.08) 62%,
			rgba(12, 9, 7, 0.72) 100%
		),
		radial-gradient(
			98% 92% at 50% 50%,
			rgba(18, 15, 13, 0.02) 0%,
			rgba(12, 9, 7, 0.42) 80%,
			rgba(10, 7, 6, 0.74) 100%
		);
}

.panorama-clouds {
	position: absolute;
	top: 0;
	left: -6%;
	right: -6%;
	height: 44%;
	z-index: 1;
	pointer-events: none;
	will-change: transform;
}

.clouds-svg {
	width: 100%;
	height: 100%;
	display: block;
	animation: bedrock-cloud-drift 28s ease-in-out infinite alternate;
}

.panorama-foreground {
	position: absolute;
	inset: -2% -4% 0;
	z-index: 2;
	pointer-events: none;
	will-change: transform;
}

.lantern-pool {
	position: absolute;
	bottom: 24%;
	width: 240px;
	height: 240px;
	border-radius: 9999px;
	background: radial-gradient(
		circle,
		rgba(251, 191, 36, 0.24) 0%,
		rgba(217, 119, 6, 0.08) 45%,
		transparent 74%
	);
	filter: blur(18px);
	animation: bedrock-lantern-pulse 3.4s ease-in-out infinite alternate;
}

.lantern-left {
	left: 4%;
}

.lantern-right {
	right: 3%;
	animation-delay: 1.4s;
}

.ridge-svg {
	position: absolute;
	left: 0;
	right: 0;
	bottom: 0;
	width: 100%;
	height: 140px;
	display: block;
}

.panorama-grain {
	position: absolute;
	inset: 0;
	z-index: 3;
	pointer-events: none;
	opacity: 0.028;
	background-image: url("data:image/svg+xml,%3Csvg viewBox='0 0 180 180' xmlns='http://www.w3.org/2000/svg'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.88' numOctaves='2' stitchTiles='stitch'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23n)' opacity='1'/%3E%3C/svg%3E");
}

.panorama-canvas {
	position: absolute;
	inset: 0;
	z-index: 4;
	width: 100%;
	height: 100%;
	pointer-events: none;
}

.hero-overlay {
	position: relative;
	z-index: 10;
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 0.75rem;
	padding: clamp(2rem, 6.2vh, 3.8rem) 2rem 0 92px;
	text-align: center;
	pointer-events: none;
}

.hero-title-lockup {
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 0.45rem;
}

.play-panorama.is-entering .hero-title-lockup {
	animation: bedrock-title-drop 580ms cubic-bezier(0.16, 1, 0.3, 1) both;
}

.hero-wordmark-main {
	margin: 0;
	font-size: clamp(2.35rem, 4.8vw, 3.65rem);
	font-weight: 800;
	letter-spacing: 0.16em;
	line-height: 1;
	color: #faf5ef;
	text-shadow:
		0 10px 30px rgba(0, 0, 0, 0.8),
		0 2px 6px rgba(0, 0, 0, 0.72);
}

.crest-divider {
	display: flex;
	align-items: center;
	gap: 12px;
	width: 220px;
}

.crest-line {
	flex: 1;
	height: 1px;
	transform-origin: right center;
	background: linear-gradient(90deg, transparent, rgba(245, 182, 74, 0.65));
}

.crest-line.right {
	transform-origin: left center;
	background: linear-gradient(270deg, transparent, rgba(245, 182, 74, 0.65));
}

.crest-diamond {
	width: 7px;
	height: 7px;
	background-color: #f59e0b;
	transform: rotate(45deg);
	box-shadow: 0 0 12px rgba(245, 158, 11, 0.85);
}

.play-panorama.is-entering .crest-line {
	animation: bedrock-line-draw 600ms cubic-bezier(0.16, 1, 0.3, 1) 140ms both;
}

.play-panorama.is-entering .crest-diamond {
	animation: bedrock-diamond-pop 520ms cubic-bezier(0.34, 1.56, 0.64, 1) 210ms both;
}

.hero-wordmark-sub {
	font-size: 0.82rem;
	font-weight: 700;
	letter-spacing: 0.34em;
	color: #fbbf24;
	text-shadow: 0 2px 10px rgba(0, 0, 0, 0.85);
}

.catalog-pill {
	display: inline-flex;
	align-items: center;
	gap: 0.45rem;
	padding: 0.36rem 0.85rem;
	border-radius: 9999px;
	background-color: rgba(22, 17, 13, 0.82);
	backdrop-filter: blur(12px);
	border: 1px solid rgba(245, 198, 114, 0.28);
	color: var(--bedrock-text-default);
	font-size: 0.76rem;
	font-weight: 600;
	pointer-events: auto;
}

.pill-spinner {
	width: 13px;
	height: 13px;
	color: var(--bedrock-brand);
}

.floating-toast {
	position: absolute;
	bottom: 112px;
	left: 50%;
	transform: translateX(calc(-50% + 28px));
	z-index: 22;
	display: flex;
	align-items: flex-start;
	gap: 0.65rem;
	width: min(620px, calc(100% - 112px));
	padding: 0.85rem 1rem;
	border-radius: 14px;
	border: 1px solid var(--bedrock-glass-border);
	background-color: rgba(22, 17, 13, 0.9);
	backdrop-filter: blur(14px);
	box-shadow: var(--bedrock-shadow-modal);
	transition: bottom 220ms cubic-bezier(0.22, 1, 0.36, 1);
}

.floating-toast.has-progress-dock {
	bottom: 176px;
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

.bridge-positioner {
	position: relative;
	z-index: 16;
	width: min(820px, calc(100% - 108px));
	margin: 0 auto 20px;
	transform: translateX(28px);
}

.play-panorama.is-entering .bridge-positioner {
	animation: bedrock-bridge-rise 680ms cubic-bezier(0.16, 1, 0.3, 1) 120ms both;
}

.launch-bridge {
	position: relative;
	--mx: 50%;
	--my: 50%;
	padding: 5px;
	border-radius: 18px;
	overflow: visible;
	background: linear-gradient(
		180deg,
		rgba(253, 230, 138, 0.34) 0%,
		rgba(116, 76, 40, 0.48) 44%,
		rgba(28, 20, 15, 0.94) 100%
	);
	box-shadow:
		0 24px 52px rgba(0, 0, 0, 0.62),
		0 0 36px rgba(245, 158, 11, 0.12),
		inset 0 1px 0 rgba(254, 240, 138, 0.38);
	transition:
		transform 240ms cubic-bezier(0.22, 1, 0.36, 1),
		box-shadow 260ms ease;
}

.launch-bridge:hover {
	transform: translateY(-2px);
	box-shadow:
		0 28px 60px rgba(0, 0, 0, 0.68),
		0 0 42px rgba(245, 158, 11, 0.2),
		inset 0 1px 0 rgba(254, 240, 138, 0.5);
}

.bridge-fx-clip {
	position: absolute;
	inset: 0;
	border-radius: 18px;
	overflow: hidden;
	pointer-events: none;
	z-index: 2;
}

.bridge-glint {
	position: absolute;
	inset: 0;
	opacity: 0;
	background: radial-gradient(
		260px 160px at var(--mx) var(--my),
		rgba(254, 240, 138, 0.38) 0%,
		rgba(245, 158, 11, 0.12) 44%,
		transparent 72%
	);
	transition: opacity 280ms ease;
}

.launch-bridge:hover .bridge-glint {
	opacity: 1;
}

.bridge-furnace-strip {
	position: absolute;
	left: 16%;
	right: 16%;
	bottom: 0;
	height: 3px;
	border-radius: 9999px 9999px 0 0;
	background-color: rgba(146, 94, 42, 0.24);
	overflow: hidden;
}

.bridge-furnace-fill {
	position: absolute;
	inset: 0;
	background: linear-gradient(
		90deg,
		#c2410c 0%,
		#f59e0b 32%,
		#fde68a 50%,
		#f59e0b 68%,
		#c2410c 100%
	);
	box-shadow: 0 0 12px rgba(245, 158, 11, 0.85);
	transform: scaleX(0.24);
	transform-origin: center center;
	transition: transform 380ms cubic-bezier(0.22, 1, 0.36, 1);
}

.bridge-furnace-fill.is-active {
	transform: scaleX(1);
}

.rivet {
	position: absolute;
	width: 5px;
	height: 5px;
	border-radius: 9999px;
	background: radial-gradient(circle at 35% 32%, #fde68a 0%, #c88b3a 52%, #4a2a0d 100%);
	box-shadow: 0 1px 2px rgba(0, 0, 0, 0.72);
	z-index: 4;
	pointer-events: none;
}

.rivet.tl {
	top: 8px;
	left: 8px;
}

.rivet.tr {
	top: 8px;
	right: 8px;
}

.rivet.bl {
	bottom: 8px;
	left: 8px;
}

.rivet.br {
	bottom: 8px;
	right: 8px;
}

.bridge-core {
	position: relative;
	z-index: 3;
	display: grid;
	grid-template-columns: minmax(210px, 1fr) auto minmax(112px, 1fr);
	align-items: center;
	gap: 14px;
	padding: 10px 14px;
	border-radius: 13px;
	background:
		radial-gradient(76% 90% at 50% 0%, rgba(245, 166, 56, 0.12) 0%, transparent 70%),
		linear-gradient(180deg, rgba(28, 21, 16, 0.9) 0%, rgba(18, 14, 11, 0.94) 100%);
	backdrop-filter: blur(14px);
	box-shadow:
		inset 0 1px 0 rgba(253, 230, 138, 0.12),
		inset 0 2px 10px rgba(0, 0, 0, 0.55);
}

.selector-wrap {
	position: relative;
	width: 100%;
	max-width: 264px;
}

.selector-trigger {
	display: flex;
	align-items: center;
	gap: 0.65rem;
	width: 100%;
	height: 48px;
	padding: 0 0.7rem;
	border-radius: 12px;
	border: 1px solid rgba(245, 198, 114, 0.22);
	background-color: rgba(34, 27, 22, 0.88);
	color: var(--bedrock-text-primary);
	text-align: left;
	cursor: pointer;
	transition:
		border-color 160ms ease,
		background-color 160ms ease;
}

.selector-trigger:hover {
	border-color: rgba(245, 198, 114, 0.48);
	background-color: rgba(45, 36, 29, 0.94);
}

.selector-icon-tile {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 32px;
	height: 32px;
	border-radius: 8px;
	border: 1px solid var(--bedrock-border);
	background-color: rgba(18, 14, 11, 0.8);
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
	bottom: calc(100% + 14px);
	left: 0;
	width: 320px;
	max-height: 296px;
	overflow-y: auto;
	padding: 0.4rem;
	border-radius: 14px;
	border: 1px solid rgba(245, 198, 114, 0.34);
	background-color: rgba(22, 17, 13, 0.96);
	backdrop-filter: blur(14px);
	box-shadow: var(--bedrock-shadow-popover);
	z-index: 40;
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
	transition:
		background-color 150ms ease,
		border-color 150ms ease;
}

.popover-item:hover {
	background-color: rgba(245, 158, 11, 0.12);
}

.popover-item.is-selected {
	background-color: rgba(245, 158, 11, 0.16);
	border-color: rgba(245, 198, 114, 0.32);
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
	background-color: rgba(245, 198, 114, 0.18);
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

.java-play-btn {
	min-width: 196px;
	padding-inline: 1.75rem;
}

.dock-right {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 0.5rem;
}

.dock-meta {
	display: flex;
	align-items: center;
	gap: 0.4rem;
}

.bridge-icon-btn {
	width: 40px;
	height: 40px;
	border-radius: 11px;
	border-color: rgba(245, 198, 114, 0.22);
	background-color: rgba(34, 27, 22, 0.88);
}

.btn-icon {
	width: 15px;
	height: 15px;
	flex-shrink: 0;
}

@media (max-width: 860px) {
	.dock-meta {
		display: none;
	}

	.bridge-core {
		grid-template-columns: minmax(170px, 1fr) auto auto;
	}

	.java-play-btn {
		min-width: 160px;
		padding-inline: 1.25rem;
	}
}

@media (max-width: 720px) {
	.hero-overlay {
		padding: 1.75rem 1rem 0;
	}

	.floating-toast {
		transform: translateX(-50%);
		width: calc(100% - 24px);
	}

	.bridge-positioner {
		width: calc(100% - 24px);
		margin: 0 auto 14px;
		transform: none;
	}

	.bridge-core {
		grid-template-columns: 1fr;
		gap: 10px;
	}

	.selector-wrap {
		max-width: none;
	}

	.selector-popover {
		width: 100%;
	}

	.play-cta-slot,
	.java-play-btn {
		width: 100%;
	}

	.dock-right {
		justify-content: center;
	}
}
</style>
