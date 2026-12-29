<script setup lang="ts">
import { CubeIcon, LayersIcon } from '@modrinth/assets'
import { useDebugLogger } from '@modrinth/ui'
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'

import bedrockPanoramaUrl from '@/assets/bedrock/bedrock-panorama.jpg'
import hearthBgUrl from '@/assets/edition-selector/hearth-bg.jpg'
import javaCookieUrl from '@/assets/edition-selector/java-cookie.png'
import javaPanoramaUrl from '@/assets/java/java-panorama.jpg'

type EditionId = 'java' | 'bedrock'

interface Spring {
	v: number
	vel: number
}

interface SlabState {
	rx: Spring
	ry: Spring
	ty: Spring
	sc: Spring
	px: Spring
	py: Spring
	gx: Spring
	gy: Spring
	tx: number
	tty: number
	mx: number
	my: number
}

interface AmbientParticle {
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

interface MorphRect {
	top: number
	left: number
	width: number
	height: number
	targetWidth: number
	targetHeight: number
}

const router = useRouter()
const debugMorph = useDebugLogger('EditionMorph')

const rootRef = ref<HTMLElement | null>(null)
const stageRootRef = ref<HTMLElement | null>(null)
const crestRef = ref<HTMLElement | null>(null)
const bridgeRef = ref<HTMLElement | null>(null)
const bgRef = ref<HTMLImageElement | null>(null)
const canvasRef = ref<HTMLCanvasElement | null>(null)
const bridgeCrumbRef = ref<HTMLSpanElement | null>(null)
const javaSlabRef = ref<HTMLButtonElement | null>(null)
const bedrockSlabRef = ref<HTMLButtonElement | null>(null)
const centerCookieRef = ref<HTMLImageElement | null>(null)
const javaPlateRef = ref<HTMLDivElement | null>(null)
const bedrockPlateRef = ref<HTMLDivElement | null>(null)
const javaPanoRef = ref<HTMLImageElement | null>(null)
const bedrockPanoRef = ref<HTMLImageElement | null>(null)
const javaSpotRef = ref<HTMLDivElement | null>(null)
const bedrockSpotRef = ref<HTMLDivElement | null>(null)
const morphViewportRef = ref<HTMLDivElement | null>(null)
const morphPanoRef = ref<HTMLImageElement | null>(null)
const morphChromeFadeRef = ref<HTMLDivElement | null>(null)

const isEntering = ref(false)
const reducedMotion = ref(false)
const hovered = ref<EditionId | null>(null)
const selected = ref<EditionId | null>(null)
const launching = ref(false)
const morphEdition = ref<EditionId | null>(null)
const morphRect = ref<MorphRect | null>(null)

const activeEdition = computed<EditionId | null>(() => hovered.value ?? selected.value)
const morphTitle = computed(() => (morphEdition.value === 'bedrock' ? 'Bedrock' : 'Java'))
const morphCaption = computed(() =>
	morphEdition.value === 'bedrock'
		? 'Cross-play edition · Seamless worlds'
		: 'Classic PC edition · Endless craft',
)
const morphPanoUrl = computed(() =>
	morphEdition.value === 'bedrock' ? bedrockPanoramaUrl : javaPanoramaUrl,
)
const morphPanoPosition = computed(() =>
	morphEdition.value === 'bedrock' ? 'center 50%' : 'center 44%',
)

const prefetchedEditions = new Set<EditionId>()

function prefetchEditionChunks(ed: EditionId) {
	if (prefetchedEditions.has(ed)) return
	prefetchedEditions.add(ed)
	if (ed === 'bedrock') {
		void import('@/views/bedrock/BedrockLayout.vue')
		void import('@/views/bedrock/BedrockPlayView.vue')
		return
	}
	void import('@/app/shell/JavaEditionShell.vue')
	void import('@/features/java-home/pages/JavaPlayView.vue')
}

function computeMorphGeometry(ed: EditionId, rect: MorphRect) {
	const right = Math.max(0, rect.targetWidth - rect.left - rect.width)
	const bottom = Math.max(0, rect.targetHeight - rect.top - rect.height)
	const startDx = rect.left + rect.width * 0.5 - rect.targetWidth * 0.5
	const startDy = rect.top + rect.height * 0.5 - rect.targetHeight * 0.5
	const coverScale = Math.max(
		rect.width / Math.max(1, rect.targetWidth * 1.06),
		rect.height / Math.max(1, rect.targetHeight * 1.06),
	)
	const startScale = Math.min(1.02, coverScale * 1.16)
	const targetScale = ed === 'bedrock' ? 1.055 : 1.045
	return { right, bottom, startDx, startDy, startScale, targetScale }
}

const morphViewportInitialStyle = computed(() => {
	const rect = morphRect.value
	const ed = morphEdition.value
	if (!rect || !ed) return undefined
	const { right, bottom } = computeMorphGeometry(ed, rect)
	return {
		clipPath: `inset(${rect.top.toFixed(2)}px ${right.toFixed(2)}px ${bottom.toFixed(2)}px ${rect.left.toFixed(2)}px round 24px)`,
	}
})

const morphPanoInitialStyle = computed(() => {
	const rect = morphRect.value
	const ed = morphEdition.value
	if (!rect || !ed) return undefined
	const { startDx, startDy, startScale } = computeMorphGeometry(ed, rect)
	return {
		objectPosition: morphPanoPosition.value,
		transform: `translate3d(${startDx.toFixed(2)}px, ${startDy.toFixed(2)}px, 0) scale(${startScale.toFixed(4)})`,
	}
})

const morphChromeInitialStyle = computed(() => {
	const rect = morphRect.value
	if (!rect) return undefined
	return {
		width: `${rect.width.toFixed(2)}px`,
		height: `${rect.height.toFixed(2)}px`,
		transform: `translate3d(${rect.left.toFixed(2)}px, ${rect.top.toFixed(2)}px, 0)`,
	}
})

const makeSpring = (v: number): Spring => ({ v, vel: 0 })

function stepSpring(
	s: Spring,
	goal: number,
	stiffness: number,
	damping: number,
	dt: number,
): number {
	if (reducedMotion.value) {
		s.v = goal
		s.vel = 0
		return s.v
	}
	const force = (goal - s.v) * stiffness
	const accel = force - s.vel * damping
	s.vel += accel * dt
	s.v += s.vel * dt
	return s.v
}

function damp(cur: number, goal: number, lambda: number, dt: number): number {
	if (reducedMotion.value) return goal
	return cur + (goal - cur) * (1 - Math.exp(-lambda * dt))
}

function makeSlabState(): SlabState {
	return {
		rx: makeSpring(0),
		ry: makeSpring(0),
		ty: makeSpring(0),
		sc: makeSpring(1),
		px: makeSpring(0),
		py: makeSpring(0),
		gx: makeSpring(0),
		gy: makeSpring(0),
		tx: 0,
		tty: 0,
		mx: 50,
		my: 24,
	}
}

const slabState: Record<EditionId, SlabState> = {
	java: makeSlabState(),
	bedrock: makeSlabState(),
}

const bridgeX = makeSpring(0)
const bridgeRot = makeSpring(45)
const ptr = { x: 0, y: 0, tx: 0, ty: 0 }

let pressed: EditionId | null = null
let isPageHidden = false
let isUnmounted = false
let rafId: number | null = null
let enterTimer: number | null = null
let morphRafId: number | null = null
let resizeObserver: ResizeObserver | null = null
let canvasCtx: CanvasRenderingContext2D | null = null
let lastT = 0
let lastSparkTime = 0
let stageWidth = 1280
let stageHeight = 720

const PARTICLE_COUNT = 40
const MAX_SPARKS = 52
const particles: AmbientParticle[] = []
const sparks: BurstSpark[] = []
let sparkCursor = 0

function seedParticle(p: AmbientParticle, randomY: boolean) {
	p.x = Math.random() * stageWidth
	p.y = randomY ? Math.random() * stageHeight : stageHeight + 10 + Math.random() * 40
	p.vx = (Math.random() - 0.5) * 14
	p.vy = -(16 + Math.random() * 32)
	p.size = Math.random() > 0.42 ? 2 + Math.floor(Math.random() * 3) : 3 + Math.random() * 3
	p.alpha = 0.24 + Math.random() * 0.56
	p.phase = Math.random() * Math.PI * 2
	p.square = Math.random() > 0.34
	p.hot = Math.random() > 0.55
}

for (let i = 0; i < PARTICLE_COUNT; i += 1) {
	const p: AmbientParticle = {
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
	seedParticle(p, true)
	particles.push(p)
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
	if (reducedMotion.value) return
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
	sp.hot = Math.random() > 0.45
}

function clearTimers() {
	if (enterTimer !== null) {
		window.clearTimeout(enterTimer)
		enterTimer = null
	}
	if (morphRafId !== null) {
		window.cancelAnimationFrame(morphRafId)
		morphRafId = null
	}
}

function clamp01(v: number): number {
	return v < 0 ? 0 : v > 1 ? 1 : v
}

function lerp(a: number, b: number, t: number): number {
	return a + (b - a) * t
}

function easeOutCubic(t: number): number {
	return 1 - Math.pow(1 - t, 3)
}

function easeInOutCubic(t: number): number {
	return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2
}

function easeSmoothOut(t: number): number {
	return 0.38 * easeInOutCubic(t) + 0.62 * easeOutCubic(t)
}

function runMorphAnimation(ed: EditionId, rect: MorphRect) {
	const durationMs = 560
	const startTime = performance.now()
	let prevNow = startTime
	let maxFrameDeltaMs = 0
	const viewport = morphViewportRef.value
	const pano = morphPanoRef.value
	const chromeFade = morphChromeFadeRef.value
	const crest = crestRef.value
	const bridge = bridgeRef.value
	const siblingSlab = ed === 'java' ? bedrockSlabRef.value : javaSlabRef.value
	const siblingDir = ed === 'java' ? 1 : -1
	const geo = computeMorphGeometry(ed, rect)
	let frames = 0
	let loggedMid = false

	if (viewport) {
		viewport.style.clipPath = `inset(${rect.top.toFixed(2)}px ${geo.right.toFixed(2)}px ${geo.bottom.toFixed(2)}px ${rect.left.toFixed(2)}px round 24px)`
	}
	if (pano) {
		pano.style.transform = `translate3d(${geo.startDx.toFixed(2)}px, ${geo.startDy.toFixed(2)}px, 0) scale(${geo.startScale.toFixed(4)})`
	}
	debugMorph('start', {
		edition: ed,
		top: Math.round(rect.top),
		left: Math.round(rect.left),
		width: Math.round(rect.width),
		height: Math.round(rect.height),
		targetWidth: Math.round(rect.targetWidth),
		targetHeight: Math.round(rect.targetHeight),
	})

	const step = (now: number) => {
		if (isUnmounted || morphEdition.value !== ed) {
			morphRafId = null
			return
		}
		frames += 1
		const frameDelta = now - prevNow
		prevNow = now
		if (frameDelta > maxFrameDeltaMs) maxFrameDeltaMs = frameDelta
		const elapsed = Math.max(0, now - startTime)
		const p = clamp01(elapsed / durationMs)
		const e = easeSmoothOut(p)
		const ctxP = easeOutCubic(clamp01(elapsed / 280))
		const crestP = easeOutCubic(clamp01(elapsed / 240))
		const bridgeP = easeOutCubic(clamp01(elapsed / 180))
		const chromeP = easeOutCubic(clamp01(elapsed / 240))

		if (!loggedMid && p >= 0.45) {
			loggedMid = true
			debugMorph('mid', {
				edition: ed,
				p: Number(p.toFixed(2)),
				frames,
				progress: Number(e.toFixed(3)),
			})
		}

		if (viewport) {
			const top = lerp(rect.top, 0, e).toFixed(2)
			const right = lerp(geo.right, 0, e).toFixed(2)
			const bottom = lerp(geo.bottom, 0, e).toFixed(2)
			const left = lerp(rect.left, 0, e).toFixed(2)
			const radius = lerp(24, 0, e).toFixed(2)
			viewport.style.clipPath = `inset(${top}px ${right}px ${bottom}px ${left}px round ${radius}px)`
		}
		if (pano) {
			const dx = lerp(geo.startDx, 0, e).toFixed(2)
			const dy = lerp(geo.startDy, 0, e).toFixed(2)
			const sc = lerp(geo.startScale, geo.targetScale, e).toFixed(4)
			pano.style.transform = `translate3d(${dx}px, ${dy}px, 0) scale(${sc})`
		}
		if (chromeFade) {
			chromeFade.style.opacity = (1 - chromeP).toFixed(3)
			chromeFade.style.transform = `translate3d(0, ${lerp(0, 14, chromeP).toFixed(2)}px, 0) scale(${lerp(1, 0.96, chromeP).toFixed(4)})`
		}
		if (siblingSlab) {
			siblingSlab.style.opacity = (1 - ctxP).toFixed(3)
			siblingSlab.style.transform = `translate3d(${(siblingDir * ctxP * 48).toFixed(2)}px, 0, 0) scale(${lerp(1, 0.94, ctxP).toFixed(4)})`
		}
		if (crest) {
			crest.style.opacity = (1 - crestP).toFixed(3)
			crest.style.transform = `translate3d(0, ${(-crestP * 20).toFixed(2)}px, 0) scale(${lerp(1, 0.96, crestP).toFixed(4)})`
		}
		if (bridge) {
			bridge.style.opacity = (1 - bridgeP).toFixed(3)
			bridge.style.transform = `scale(${lerp(1, 0.76, bridgeP).toFixed(4)})`
		}

		if (p < 1) {
			morphRafId = window.requestAnimationFrame(step)
			return
		}
		morphRafId = null
		const durationActual = Math.max(1, elapsed)
		const avgFps = Math.round((frames * 1000) / durationActual)
		debugMorph('done', {
			edition: ed,
			frames,
			durationMs: Math.round(durationActual),
			avgFps,
			maxFrameDeltaMs: Math.round(maxFrameDeltaMs),
		})
		void router.push(routeForEdition(ed)).catch(() => {
			if (!isUnmounted) resetSelection()
		})
	}

	morphRafId = window.requestAnimationFrame(step)
}

function resizeCanvas() {
	const root = rootRef.value
	const canvas = canvasRef.value
	if (!root || !canvas) return
	const rect = root.getBoundingClientRect()
	const dpr = 1
	stageWidth = Math.max(1, rect.width)
	stageHeight = Math.max(1, rect.height)
	canvas.width = Math.floor(stageWidth * dpr)
	canvas.height = Math.floor(stageHeight * dpr)
	if (canvasCtx) {
		canvasCtx.setTransform(dpr, 0, 0, dpr, 0, 0)
	}
}

function routeForEdition(ed: EditionId): string {
	return ed === 'bedrock' ? '/bedrock/play' : '/java'
}

async function launchEdition(ed: EditionId) {
	if (launching.value || morphEdition.value !== null) return
	selected.value = ed
	hovered.value = ed
	pressed = null
	launching.value = true
	if (rafId !== null) {
		window.cancelAnimationFrame(rafId)
		rafId = null
	}
	if (canvasCtx) {
		canvasCtx.clearRect(0, 0, stageWidth, stageHeight)
	}
	prefetchEditionChunks(ed)
	if (isEntering.value) {
		isEntering.value = false
	}
	const rootRect = rootRef.value?.getBoundingClientRect()
	const slabEl = ed === 'bedrock' ? bedrockSlabRef.value : javaSlabRef.value
	if (!rootRect || !slabEl) {
		void router.push(routeForEdition(ed)).catch(() => {
			if (!isUnmounted) resetSelection()
		})
		return
	}
	const r = slabEl.getBoundingClientRect()
	const rect: MorphRect = {
		top: r.top - rootRect.top,
		left: r.left - rootRect.left,
		width: r.width,
		height: r.height,
		targetWidth: rootRect.width,
		targetHeight: rootRect.height,
	}
	morphRect.value = rect
	morphEdition.value = ed

	await nextTick()
	if (isUnmounted || morphEdition.value !== ed) return
	runMorphAnimation(ed, rect)
}

function resetSelection() {
	clearTimers()
	launching.value = false
	morphEdition.value = null
	morphRect.value = null
	pressed = null
	selected.value = null
	hovered.value = null
	const els = [
		stageRootRef.value,
		crestRef.value,
		bridgeRef.value,
		javaSlabRef.value,
		bedrockSlabRef.value,
	]
	for (let i = 0; i < els.length; i += 1) {
		const el = els[i]
		if (el) {
			el.style.opacity = ''
			el.style.filter = ''
			el.style.transform = ''
		}
	}
	syncAnimationLoop()
}

function onSlabEnter(ed: EditionId) {
	if (launching.value) return
	hovered.value = ed
	prefetchEditionChunks(ed)
}

function onSlabDown(ed: EditionId) {
	if (launching.value) return
	pressed = ed
}

function onSlabMove(ed: EditionId, e: PointerEvent) {
	if (launching.value) return
	const el = ed === 'bedrock' ? bedrockSlabRef.value : javaSlabRef.value
	const rootRect = rootRef.value?.getBoundingClientRect()
	if (!el) return
	const r = el.getBoundingClientRect()
	const st = slabState[ed]
	const nx = ((e.clientX - r.left) / Math.max(1, r.width)) * 2 - 1
	const ny = ((e.clientY - r.top) / Math.max(1, r.height)) * 2 - 1
	st.tx = nx
	st.tty = ny
	st.mx = ((e.clientX - r.left) / Math.max(1, r.width)) * 100
	st.my = ((e.clientY - r.top) / Math.max(1, r.height)) * 100
	const nowMs = performance.now()
	if (rootRect && nowMs - lastSparkTime > 70) {
		lastSparkTime = nowMs
		spawnSpark(
			r.left - rootRect.left + r.width * 0.5 + (Math.random() - 0.5) * 120,
			r.top - rootRect.top + r.height * 0.44 + (Math.random() - 0.5) * 80,
			(Math.random() - 0.5) * 24,
			-(26 + Math.random() * 48),
			2.5 + Math.random() * 2,
			0.5 + Math.random() * 0.45,
		)
	}
}

function onSlabLeave(ed: EditionId) {
	const st = slabState[ed]
	st.tx = 0
	st.tty = 0
	st.mx = 50
	st.my = 24
	if (pressed === ed) pressed = null
	if (!launching.value && hovered.value === ed) {
		hovered.value = null
	}
}

function onWindowPointerMove(e: PointerEvent) {
	const rootRect = rootRef.value?.getBoundingClientRect()
	if (!rootRect) return
	ptr.tx = ((e.clientX - rootRect.left) / Math.max(1, rootRect.width)) * 2 - 1
	ptr.ty = ((e.clientY - rootRect.top) / Math.max(1, rootRect.height)) * 2 - 1
}

function onWindowPointerUp() {
	pressed = null
}

function onWindowKeyDown(e: KeyboardEvent) {
	if (e.key === '1' || e.key === 'ArrowLeft') {
		if (launching.value) return
		hovered.value = null
		selected.value = 'java'
	} else if (e.key === '2' || e.key === 'ArrowRight') {
		if (launching.value) return
		hovered.value = null
		selected.value = 'bedrock'
	} else if (e.key === 'Enter') {
		if (!launching.value) {
			launchEdition(selected.value ?? hovered.value ?? 'java')
		}
	} else if (e.key === 'Escape') {
		resetSelection()
	}
}

function applyEditionVisual(
	ed: EditionId,
	el: HTMLButtonElement | null,
	plateEl: HTMLDivElement | null,
	panoEl: HTMLImageElement | null,
	spotEl: HTMLDivElement | null,
	active: EditionId | null,
	dt: number,
) {
	const st = slabState[ed]
	const isAct = active === ed
	const isPress = pressed === ed && !launching.value

	if (el) {
		el.style.setProperty('--mx', `${st.mx.toFixed(1)}%`)
		el.style.setProperty('--my', `${st.my.toFixed(1)}%`)
	}

	const gRx = isAct && !reducedMotion.value && !launching.value ? -st.tty * 4.8 : 0
	const gRy = isAct && !reducedMotion.value && !launching.value ? st.tx * 5.2 : 0
	const gTy = isPress ? 2 : isAct && !launching.value ? -6 : 0
	const gSc = isPress
		? 0.976
		: isAct && !launching.value
			? 1.018
			: active && !launching.value
				? 0.988
				: 1

	const gPx = isAct && !reducedMotion.value ? st.tx * 3.8 : 0
	const gPy = isAct && !reducedMotion.value ? st.tty * 2.4 : 0
	const gGx = isAct && !reducedMotion.value ? -st.tx * 8 : 0
	const gGy = isAct && !reducedMotion.value ? -st.tty * 6 : 0

	const vRx = stepSpring(st.rx, gRx, 175, 20, dt)
	const vRy = stepSpring(st.ry, gRy, 175, 20, dt)
	const vTy = stepSpring(st.ty, gTy, 175, 20, dt)
	const vSc = stepSpring(st.sc, gSc, 190, 21, dt)

	const vPx = stepSpring(st.px, gPx, 240, 20, dt)
	const vPy = stepSpring(st.py, gPy, 240, 20, dt)
	const vGx = stepSpring(st.gx, gGx, 150, 18, dt)
	const vGy = stepSpring(st.gy, gGy, 150, 18, dt)

	if (!isEntering.value && el && !launching.value) {
		el.style.transform = `perspective(980px) translate3d(0, ${vTy.toFixed(2)}px, 0) rotateX(${vRx.toFixed(2)}deg) rotateY(${vRy.toFixed(2)}deg) scale(${vSc.toFixed(4)})`
	}
	if (plateEl) {
		plateEl.style.transform = `translate3d(${vPx.toFixed(2)}px, ${vPy.toFixed(2)}px, 0)`
	}
	if (panoEl) {
		const pScale = isAct ? 1.09 : 1.04
		panoEl.style.transform = `translate3d(${vGx.toFixed(2)}px, ${vGy.toFixed(2)}px, 0) scale(${pScale})`
	}
	if (spotEl) {
		spotEl.style.transform = `translate3d(calc(-50% + ${(vPx * 2.2).toFixed(2)}px), ${(vPy * 1.4).toFixed(2)}px, 0) scale(${(isAct ? 1.18 : 1).toFixed(3)})`
	}
}

function syncAnimationLoop() {
	const shouldRun = !isUnmounted && !isPageHidden && !launching.value
	if (shouldRun && rafId === null) {
		lastT = performance.now()
		rafId = window.requestAnimationFrame(animate)
	} else if (!shouldRun && rafId !== null) {
		window.cancelAnimationFrame(rafId)
		rafId = null
	}
}

function onVisibilityChange() {
	isPageHidden = document.hidden
	syncAnimationLoop()
}

function animate(now: number) {
	if (isUnmounted || isPageHidden) {
		rafId = null
		return
	}
	const rawDt = now - lastT
	lastT = now
	const dt = Math.min(0.036, Math.max(0.001, rawDt * 0.001))
	const t = now * 0.001

	ptr.x = damp(ptr.x, ptr.tx, 4.5, dt)
	ptr.y = damp(ptr.y, ptr.ty, 4.5, dt)

	if (!isEntering.value && bgRef.value) {
		const bgX = reducedMotion.value ? 0 : -ptr.x * 13
		const bgY = reducedMotion.value ? 0 : -ptr.y * 9
		bgRef.value.style.transform = `translate3d(${bgX.toFixed(2)}px, ${bgY.toFixed(2)}px, 0) scale(1.04)`
	}

	const active = activeEdition.value
	const bGoalX = active === 'java' ? -3 : active === 'bedrock' ? 3 : 0
	const bGoalRot = active ? 135 : 45
	const bx = stepSpring(bridgeX, bGoalX, 180, 18, dt)
	const br = stepSpring(bridgeRot, bGoalRot, 160, 16, dt)
	if (bridgeCrumbRef.value) {
		bridgeCrumbRef.value.style.transform = `translate3d(${bx.toFixed(2)}px, 0, 0) rotate(${br.toFixed(1)}deg)`
	}

	if (!isEntering.value && centerCookieRef.value) {
		const floatY = reducedMotion.value ? 0 : Math.sin(t * 1.5) * 4.5
		const cX = reducedMotion.value ? 0 : ptr.x * 6
		centerCookieRef.value.style.transform = `translate3d(${cX.toFixed(2)}px, ${floatY.toFixed(2)}px, 0)`
	}

	applyEditionVisual(
		'java',
		javaSlabRef.value,
		javaPlateRef.value,
		javaPanoRef.value,
		javaSpotRef.value,
		active,
		dt,
	)
	applyEditionVisual(
		'bedrock',
		bedrockSlabRef.value,
		bedrockPlateRef.value,
		bedrockPanoRef.value,
		bedrockSpotRef.value,
		active,
		dt,
	)

	if (canvasCtx) {
		canvasCtx.clearRect(0, 0, stageWidth, stageHeight)
		const speedBoost = launching.value ? 2.4 : 1
		const driftBias = active === 'java' ? -16 : active === 'bedrock' ? 16 : 0
		for (let i = 0; i < particles.length; i += 1) {
			const p = particles[i]
			if (!reducedMotion.value) {
				p.x += (p.vx + Math.sin(t * 0.9 + p.phase) * 9 + driftBias * 0.24) * dt * speedBoost
				p.y += p.vy * dt * speedBoost
				if (p.y < -14 || p.x < -20 || p.x > stageWidth + 20) {
					seedParticle(p, false)
				}
			}
			const lifeFade = Math.max(0, Math.min(1, p.y / (stageHeight * 0.58)))
			const flicker = reducedMotion.value ? 0.88 : 0.72 + Math.sin(t * 3.1 + p.phase) * 0.28
			canvasCtx.globalAlpha = p.alpha * lifeFade * flicker * (launching.value ? 1.15 : 1)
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
			if (!sp.active) continue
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
				const s = sp.size * (0.6 + k * 0.5)
				canvasCtx.fillRect(sp.x, sp.y, s, s)
			} else {
				canvasCtx.beginPath()
				canvasCtx.arc(sp.x, sp.y, sp.size * 0.5 * (0.6 + k * 0.5), 0, Math.PI * 2)
				canvasCtx.fill()
			}
		}
		canvasCtx.globalAlpha = 1
	}

	rafId = window.requestAnimationFrame(animate)
}

onMounted(() => {
	reducedMotion.value = false
	isEntering.value = true
	enterTimer = window.setTimeout(() => {
		if (!isUnmounted) {
			isEntering.value = false
		}
	}, 950)

	if (canvasRef.value) {
		canvasCtx = canvasRef.value.getContext('2d')
	}
	resizeCanvas()
	if (rootRef.value && typeof ResizeObserver !== 'undefined') {
		resizeObserver = new ResizeObserver(resizeCanvas)
		resizeObserver.observe(rootRef.value)
	}

	window.addEventListener('pointermove', onWindowPointerMove)
	window.addEventListener('pointerup', onWindowPointerUp)
	window.addEventListener('keydown', onWindowKeyDown)
	document.addEventListener('visibilitychange', onVisibilityChange)

	isPageHidden = document.hidden
	syncAnimationLoop()
})

onUnmounted(() => {
	isUnmounted = true
	clearTimers()
	if (rafId !== null) {
		window.cancelAnimationFrame(rafId)
		rafId = null
	}
	resizeObserver?.disconnect()
	resizeObserver = null
	window.removeEventListener('pointermove', onWindowPointerMove)
	window.removeEventListener('pointerup', onWindowPointerUp)
	window.removeEventListener('keydown', onWindowKeyDown)
	document.removeEventListener('visibilitychange', onVisibilityChange)
})
</script>

<template>
	<main
		ref="rootRef"
		class="edition-selector"
		:class="{
			'is-entering': isEntering,
			'is-reduced': reducedMotion,
			'is-morphing': launching,
		}"
		aria-label="CookieLauncher Edition Selector"
	>
		<div class="hearth-layer" aria-hidden="true">
			<img ref="bgRef" class="hearth-bg" :src="hearthBgUrl" alt="" draggable="false" />
			<div class="hearth-glow"></div>
			<div class="hearth-vignette"></div>
		</div>
		<canvas ref="canvasRef" class="hearth-canvas" aria-hidden="true"></canvas>

		<div ref="stageRootRef" class="stage-root">
			<header ref="crestRef" class="crest-header">
				<h1 class="crest-title cookie-wordmark">CookieLauncher</h1>
				<div class="crest-divider" aria-hidden="true">
					<span class="crest-line"></span>
					<span class="crest-diamond"></span>
					<span class="crest-line right"></span>
				</div>
				<div class="center-cookie-stage" aria-hidden="true">
					<span class="center-cookie-halo"></span>
					<img
						ref="centerCookieRef"
						class="center-cookie-img"
						:src="javaCookieUrl"
						alt=""
						draggable="false"
					/>
				</div>
			</header>

			<nav class="edition-grid" aria-label="Minecraft editions">
				<button
					ref="javaSlabRef"
					type="button"
					class="edition-slab"
					data-edition="java"
					:class="{
						'is-focused': activeEdition === 'java',
						'is-dimmed': Boolean(activeEdition && activeEdition !== 'java' && !launching),
						'is-source-hidden': morphEdition === 'java',
					}"
					aria-label="Java Edition"
					@pointerenter="onSlabEnter('java')"
					@pointerdown="onSlabDown('java')"
					@pointermove="onSlabMove('java', $event)"
					@pointerleave="onSlabLeave('java')"
					@click="launchEdition('java')"
				>
					<div class="slab-pano-layer" aria-hidden="true">
						<img
							ref="javaPanoRef"
							class="slab-pano-img is-java"
							:src="javaPanoramaUrl"
							alt=""
							draggable="false"
						/>
						<div class="slab-pano-vignette"></div>
					</div>
					<div ref="javaSpotRef" class="slab-spotlight" aria-hidden="true"></div>
					<span class="slab-inner-frame" aria-hidden="true"></span>
					<span class="rivet tl" aria-hidden="true"></span>
					<span class="rivet tr" aria-hidden="true"></span>
					<span class="rivet bl" aria-hidden="true"></span>
					<span class="rivet br" aria-hidden="true"></span>

					<div class="slab-top-row">
						<span class="ed-mark" aria-hidden="true">
							<CubeIcon class="ed-mark-icon" />
						</span>
						<span class="ember-pip is-java" aria-hidden="true"></span>
					</div>

					<div class="slab-body">
						<div ref="javaPlateRef" class="brass-plate">
							<span class="plate-sheen" aria-hidden="true"></span>
							<span class="plate-rivet l" aria-hidden="true"></span>
							<span class="plate-title">Java</span>
							<span class="plate-rivet r" aria-hidden="true"></span>
						</div>
						<p class="edition-caption">Classic PC edition · Endless craft</p>
					</div>
					<span class="furnace-strip" aria-hidden="true"></span>
				</button>

				<div ref="bridgeRef" class="center-bridge" aria-hidden="true">
					<span class="bridge-stem"></span>
					<span ref="bridgeCrumbRef" class="bridge-crumb"></span>
					<span class="bridge-stem"></span>
				</div>

				<button
					ref="bedrockSlabRef"
					type="button"
					class="edition-slab"
					data-edition="bedrock"
					:class="{
						'is-focused': activeEdition === 'bedrock',
						'is-dimmed': Boolean(activeEdition && activeEdition !== 'bedrock' && !launching),
						'is-source-hidden': morphEdition === 'bedrock',
					}"
					aria-label="Bedrock Edition"
					@pointerenter="onSlabEnter('bedrock')"
					@pointerdown="onSlabDown('bedrock')"
					@pointermove="onSlabMove('bedrock', $event)"
					@pointerleave="onSlabLeave('bedrock')"
					@click="launchEdition('bedrock')"
				>
					<div class="slab-pano-layer" aria-hidden="true">
						<img
							ref="bedrockPanoRef"
							class="slab-pano-img is-bedrock"
							:src="bedrockPanoramaUrl"
							alt=""
							draggable="false"
						/>
						<div class="slab-pano-vignette"></div>
					</div>
					<div ref="bedrockSpotRef" class="slab-spotlight" aria-hidden="true"></div>
					<span class="slab-inner-frame" aria-hidden="true"></span>
					<span class="rivet tl" aria-hidden="true"></span>
					<span class="rivet tr" aria-hidden="true"></span>
					<span class="rivet bl" aria-hidden="true"></span>
					<span class="rivet br" aria-hidden="true"></span>

					<div class="slab-top-row">
						<span class="ed-mark" aria-hidden="true">
							<LayersIcon class="ed-mark-icon" />
						</span>
						<span class="ember-pip is-bedrock" aria-hidden="true"></span>
					</div>

					<div class="slab-body">
						<div ref="bedrockPlateRef" class="brass-plate">
							<span class="plate-sheen" aria-hidden="true"></span>
							<span class="plate-rivet l" aria-hidden="true"></span>
							<span class="plate-title">Bedrock</span>
							<span class="plate-rivet r" aria-hidden="true"></span>
						</div>
						<p class="edition-caption">Cross-play edition · Seamless worlds</p>
					</div>
					<span class="furnace-strip" aria-hidden="true"></span>
				</button>
			</nav>
		</div>

		<template v-if="morphEdition && morphRect">
			<div
				ref="morphViewportRef"
				class="edition-morph-viewport"
				:style="morphViewportInitialStyle"
				aria-hidden="true"
			>
				<img
					ref="morphPanoRef"
					class="morph-pano-img"
					:src="morphPanoUrl"
					:style="morphPanoInitialStyle"
					alt=""
					draggable="false"
				/>
				<div class="morph-scrim"></div>
			</div>

			<div class="edition-morph-card-chrome" :style="morphChromeInitialStyle" aria-hidden="true">
				<div ref="morphChromeFadeRef" class="morph-chrome-fade">
					<span class="slab-inner-frame"></span>
					<span class="rivet tl"></span>
					<span class="rivet tr"></span>
					<span class="rivet bl"></span>
					<span class="rivet br"></span>

					<div class="slab-top-row">
						<span class="ed-mark morph-ed-mark">
							<CubeIcon v-if="morphEdition === 'java'" class="ed-mark-icon" />
							<LayersIcon v-else class="ed-mark-icon" />
						</span>
						<span
							class="ember-pip"
							:class="morphEdition === 'bedrock' ? 'is-bedrock' : 'is-java'"
						></span>
					</div>

					<div class="slab-body">
						<div class="brass-plate">
							<span class="plate-rivet l"></span>
							<span class="plate-title">{{ morphTitle }}</span>
							<span class="plate-rivet r"></span>
						</div>
						<p class="edition-caption">{{ morphCaption }}</p>
					</div>
					<span class="furnace-strip"></span>
				</div>
			</div>
		</template>
	</main>
</template>

<style scoped>
.edition-selector {
	position: relative;
	width: 100%;
	height: 100%;
	min-height: 100%;
	overflow: hidden;
	background-color: #100b08;
	color: #faf5ef;
	font-family: var(--font-standard, 'IBM Plex Sans', 'Segoe UI', system-ui, sans-serif);
	user-select: none;
}

.hearth-layer {
	position: absolute;
	inset: 0;
	z-index: 0;
	overflow: hidden;
	background-color: #100b08;
	pointer-events: none;
}

.hearth-bg {
	position: absolute;
	inset: -4%;
	width: 108%;
	height: 108%;
	object-fit: cover;
	object-position: center 54%;
	filter: brightness(0.84) saturate(1.1) contrast(1.06);
	transform: translate3d(0, 0, 0) scale(1.04);
	will-change: transform;
}

.hearth-glow {
	position: absolute;
	inset: 0;
	background:
		radial-gradient(
			64% 56% at 50% 72%,
			rgba(245, 146, 30, 0.24) 0%,
			rgba(194, 65, 12, 0.1) 46%,
			transparent 76%
		),
		radial-gradient(48% 36% at 16% 24%, rgba(253, 214, 134, 0.1) 0%, transparent 68%);
}

.hearth-vignette {
	position: absolute;
	inset: 0;
	background:
		radial-gradient(
			92% 84% at 50% 50%,
			rgba(16, 12, 9, 0.12) 0%,
			rgba(14, 10, 7, 0.44) 64%,
			rgba(9, 6, 4, 0.88) 100%
		),
		linear-gradient(
			180deg,
			rgba(12, 9, 6, 0.64) 0%,
			rgba(12, 9, 6, 0.14) 30%,
			rgba(12, 9, 6, 0.16) 72%,
			rgba(10, 7, 5, 0.84) 100%
		);
}

.hearth-canvas {
	position: absolute;
	inset: 0;
	z-index: 32;
	width: 100%;
	height: 100%;
	pointer-events: none;
}

.stage-root {
	position: relative;
	z-index: 10;
	width: 100%;
	height: 100%;
	padding: 28px 36px 24px;
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: center;
	gap: clamp(18px, 3vh, 28px);
}

.crest-header {
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 8px;
	will-change: opacity, transform;
}

.crest-title {
	margin: 0;
	font-size: clamp(28px, 2.7vw, 36px);
	font-weight: 800;
	letter-spacing: -0.025em;
	line-height: 1.05;
}

.center-cookie-stage {
	position: relative;
	display: flex;
	align-items: center;
	justify-content: center;
	margin-top: 2px;
}

.center-cookie-halo {
	position: absolute;
	width: 142px;
	height: 142px;
	border-radius: 999px;
	background: radial-gradient(
		circle,
		rgba(245, 158, 11, 0.36) 0%,
		rgba(181, 108, 32, 0.1) 50%,
		transparent 74%
	);
	pointer-events: none;
}

.center-cookie-img {
	position: relative;
	width: clamp(92px, 13vh, 114px);
	height: clamp(92px, 13vh, 114px);
	object-fit: contain;
	filter: drop-shadow(0 16px 24px rgba(0, 0, 0, 0.68));
	pointer-events: none;
	will-change: transform;
}

.crest-divider {
	display: flex;
	align-items: center;
	gap: 12px;
	width: 240px;
}

.crest-line {
	flex: 1;
	height: 1px;
	background: linear-gradient(90deg, transparent 0%, rgba(245, 182, 76, 0.82) 100%);
}

.crest-line.right {
	background: linear-gradient(90deg, rgba(245, 182, 76, 0.82) 0%, transparent 100%);
}

.crest-diamond {
	width: 8px;
	height: 8px;
	background: linear-gradient(135deg, #fde68a 0%, #f59e0b 55%, #b45309 100%);
	transform: rotate(45deg);
	box-shadow: 0 0 12px rgba(245, 158, 11, 0.78);
	flex-shrink: 0;
}

.edition-grid {
	display: flex;
	align-items: center;
	justify-content: center;
	gap: clamp(18px, 2.4vw, 30px);
	width: 100%;
	max-width: 1060px;
}

.center-bridge {
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 10px;
	flex-shrink: 0;
	will-change: opacity, transform;
}

.bridge-stem {
	width: 1px;
	height: 26px;
	background: linear-gradient(
		180deg,
		rgba(245, 180, 72, 0) 0%,
		rgba(245, 180, 72, 0.42) 50%,
		rgba(245, 180, 72, 0) 100%
	);
}

.bridge-crumb {
	width: 11px;
	height: 11px;
	background: linear-gradient(135deg, #fde68a 0%, #f59e0b 55%, #b45309 100%);
	box-shadow: 0 0 14px rgba(245, 158, 11, 0.75);
	transform: rotate(45deg);
}

.edition-slab {
	--mx: 50%;
	--my: 24%;
	position: relative;
	width: min(472px, 43vw);
	height: clamp(350px, 56vh, 438px);
	padding: 0;
	overflow: hidden;
	border-radius: 24px;
	border: 1.5px solid rgba(235, 179, 86, 0.56);
	background: #140f0c;
	color: #faf5ef;
	cursor: pointer;
	text-align: center;
	box-shadow:
		0 24px 60px rgba(0, 0, 0, 0.7),
		inset 0 0 0 1px rgba(10, 7, 5, 0.88),
		inset 0 0 0 2px rgba(255, 224, 166, 0.14),
		0 0 38px rgba(245, 158, 11, 0.08);
	transform-style: preserve-3d;
	will-change: transform, opacity;
	transition:
		border-color 260ms ease,
		box-shadow 300ms ease,
		opacity 280ms ease,
		filter 280ms ease;
}

.edition-slab:focus-visible {
	outline: 2px solid #fbbf24;
	outline-offset: 4px;
}

.edition-slab.is-focused,
.edition-slab:hover {
	border-color: rgba(252, 206, 110, 0.94);
	box-shadow:
		0 32px 72px rgba(0, 0, 0, 0.78),
		inset 0 0 0 1px rgba(10, 7, 5, 0.92),
		inset 0 0 0 2px rgba(255, 234, 184, 0.28),
		0 0 48px rgba(245, 158, 11, 0.28);
}

.edition-slab.is-dimmed {
	opacity: 0.78;
}

.edition-slab.is-source-hidden {
	opacity: 0;
	pointer-events: none;
}

.slab-pano-layer {
	position: absolute;
	inset: 0;
	overflow: hidden;
	pointer-events: none;
}

.slab-pano-img {
	position: absolute;
	inset: -6%;
	width: 112%;
	height: 112%;
	object-fit: cover;
	filter: saturate(1.06) brightness(0.96);
	will-change: transform;
	transition: filter 320ms ease;
}

.slab-pano-img.is-java {
	object-position: center 44%;
}

.slab-pano-img.is-bedrock {
	object-position: center 50%;
}

.edition-slab.is-focused .slab-pano-img,
.edition-slab:hover .slab-pano-img {
	filter: saturate(1.12) brightness(1.05);
}

.slab-pano-vignette {
	position: absolute;
	inset: 0;
	background:
		radial-gradient(
			64% 52% at 50% 44%,
			rgba(20, 14, 10, 0.06) 0%,
			rgba(14, 10, 7, 0.26) 64%,
			rgba(10, 7, 5, 0.6) 100%
		),
		linear-gradient(
			180deg,
			rgba(12, 9, 7, 0.42) 0%,
			rgba(12, 9, 7, 0.04) 28%,
			rgba(12, 9, 7, 0.16) 56%,
			rgba(11, 8, 6, 0.86) 88%,
			rgba(10, 7, 5, 0.96) 100%
		);
}

.slab-spotlight {
	position: absolute;
	top: 12%;
	left: 50%;
	width: 240px;
	height: 240px;
	border-radius: 999px;
	background: radial-gradient(
		circle,
		rgba(253, 214, 120, 0.22) 0%,
		rgba(245, 158, 11, 0.06) 46%,
		transparent 72%
	);
	pointer-events: none;
	will-change: transform;
}

.slab-inner-frame {
	position: absolute;
	inset: 9px;
	border-radius: 17px;
	border: 1px solid rgba(255, 224, 166, 0.18);
	pointer-events: none;
	z-index: 6;
}

.rivet {
	position: absolute;
	width: 7px;
	height: 7px;
	border-radius: 999px;
	background: radial-gradient(circle at 35% 32%, #fff0bf 0%, #d49635 55%, #5c3b10 100%);
	box-shadow:
		0 1px 2px rgba(0, 0, 0, 0.78),
		0 0 0 1px rgba(0, 0, 0, 0.45);
	pointer-events: none;
	z-index: 8;
}

.rivet.tl {
	top: 14px;
	left: 14px;
}

.rivet.tr {
	top: 14px;
	right: 14px;
}

.rivet.bl {
	bottom: 16px;
	left: 14px;
}

.rivet.br {
	bottom: 16px;
	right: 14px;
}

.slab-top-row {
	position: absolute;
	top: 24px;
	left: 24px;
	right: 24px;
	display: flex;
	align-items: center;
	justify-content: space-between;
	z-index: 7;
	pointer-events: none;
}

.ed-mark {
	width: 34px;
	height: 34px;
	border-radius: 10px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	background: rgba(18, 13, 10, 0.68);
	border: 1px solid rgba(252, 206, 118, 0.36);
	color: #f8cc73;
	backdrop-filter: blur(10px);
	box-shadow: 0 6px 16px rgba(0, 0, 0, 0.38);
}

.ed-mark-icon {
	width: 18px;
	height: 18px;
}

.ember-pip {
	width: 8px;
	height: 8px;
	border-radius: 999px;
}

.ember-pip.is-java {
	background: #f59e0b;
	box-shadow: 0 0 10px rgba(245, 158, 11, 0.9);
}

.ember-pip.is-bedrock {
	background: #38bdf8;
	box-shadow: 0 0 10px rgba(56, 189, 248, 0.9);
}

.slab-body {
	position: relative;
	z-index: 5;
	width: 100%;
	height: 100%;
	padding: 52px 26px 34px;
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: flex-end;
}

.brass-plate {
	position: relative;
	width: 244px;
	height: 50px;
	border-radius: 10px;
	background: linear-gradient(180deg, #fae2a3 0%, #e4b55c 38%, #c99238 78%, #a67122 100%);
	border: 1px solid #ffefc2;
	box-shadow:
		0 10px 26px rgba(0, 0, 0, 0.62),
		inset 0 1px 0 rgba(255, 255, 255, 0.65),
		inset 0 -2px 0 rgba(88, 53, 12, 0.6);
	display: flex;
	align-items: center;
	justify-content: center;
	overflow: hidden;
	will-change: transform;
}

.plate-sheen {
	position: absolute;
	top: -20%;
	left: -72%;
	width: 48%;
	height: 140%;
	background: linear-gradient(
		105deg,
		transparent 0%,
		rgba(255, 252, 232, 0.56) 50%,
		transparent 100%
	);
	transform: skewX(-20deg);
	transition: left 620ms cubic-bezier(0.22, 1, 0.36, 1);
	pointer-events: none;
}

.edition-slab:hover .plate-sheen,
.edition-slab.is-focused .plate-sheen {
	left: 126%;
}

.plate-rivet {
	position: absolute;
	top: 50%;
	width: 5px;
	height: 5px;
	border-radius: 999px;
	transform: translateY(-50%);
	background: radial-gradient(circle at 35% 30%, #fff4cf 0%, #8c5a18 75%, #422706 100%);
	box-shadow: 0 1px 1px rgba(255, 255, 255, 0.42);
}

.plate-rivet.l {
	left: 12px;
}

.plate-rivet.r {
	right: 12px;
}

.plate-title {
	position: relative;
	z-index: 2;
	font-family: Georgia, 'Times New Roman', serif;
	font-size: 25px;
	font-weight: 700;
	letter-spacing: 0.01em;
	color: #1c1209;
	text-shadow: 0 1px 0 rgba(255, 244, 210, 0.55);
}

.edition-caption {
	margin: 12px 0 0;
	font-size: 13px;
	font-weight: 500;
	color: #e9dcc9;
	text-shadow: 0 2px 8px rgba(0, 0, 0, 0.85);
	white-space: nowrap;
}

.furnace-strip {
	position: absolute;
	left: 26px;
	right: 26px;
	bottom: 0;
	height: 4px;
	border-radius: 999px 999px 0 0;
	background: linear-gradient(
		90deg,
		rgba(245, 158, 11, 0.14) 0%,
		#f59e0b 50%,
		rgba(245, 158, 11, 0.14) 100%
	);
	box-shadow: 0 -2px 14px rgba(245, 158, 11, 0.65);
	opacity: 0.62;
	pointer-events: none;
	transition:
		opacity 260ms ease,
		box-shadow 260ms ease;
}

.edition-slab:hover .furnace-strip,
.edition-slab.is-focused .furnace-strip {
	opacity: 1;
	box-shadow: 0 -2px 22px rgba(251, 191, 36, 0.92);
}

.edition-morph-viewport {
	position: absolute;
	inset: 0;
	width: 100%;
	height: 100%;
	z-index: 28;
	overflow: hidden;
	background: #120e0b;
	pointer-events: none;
	contain: strict;
	will-change: clip-path;
}

.morph-pano-img {
	position: absolute;
	inset: -3%;
	width: 106%;
	height: 106%;
	object-fit: cover;
	will-change: transform;
}

.morph-scrim {
	position: absolute;
	inset: 0;
	background:
		linear-gradient(
			180deg,
			rgba(11, 8, 6, 0.62) 0%,
			rgba(11, 8, 6, 0.12) 34%,
			rgba(11, 8, 6, 0.08) 64%,
			rgba(10, 7, 5, 0.78) 100%
		),
		radial-gradient(66% 58% at 50% 42%, rgba(245, 158, 11, 0) 0%, rgba(10, 7, 5, 0.4) 100%);
}

.edition-morph-card-chrome {
	position: absolute;
	top: 0;
	left: 0;
	z-index: 29;
	pointer-events: none;
	overflow: hidden;
	border-radius: 24px;
	contain: layout style paint;
}

.morph-chrome-fade {
	position: absolute;
	inset: 0;
	border-radius: 24px;
	border: 2.5px solid rgba(253, 224, 130, 0.96);
	will-change: opacity, transform;
}

.morph-ed-mark {
	background: rgba(18, 13, 10, 0.84);
	backdrop-filter: none;
}

.edition-selector.is-entering .crest-header {
	animation: enterRise 620ms cubic-bezier(0.16, 1, 0.3, 1) both;
}

.edition-selector.is-entering .edition-slab[data-edition='java'] {
	animation: enterRise 700ms cubic-bezier(0.16, 1, 0.3, 1) 70ms both;
}

.edition-selector.is-entering .edition-slab[data-edition='bedrock'] {
	animation: enterRise 700ms cubic-bezier(0.16, 1, 0.3, 1) 140ms both;
}

@keyframes enterRise {
	from {
		opacity: 0;
		transform: translateY(18px) scale(0.97);
	}
	to {
		opacity: 1;
		transform: translateY(0) scale(1);
	}
}

@media (max-width: 960px) {
	.stage-root {
		padding: 20px 18px;
	}
	.edition-grid {
		flex-direction: column;
		gap: 16px;
	}
	.center-bridge {
		flex-direction: row;
	}
	.bridge-stem {
		width: 24px;
		height: 1px;
	}
	.edition-slab {
		width: min(460px, 88vw);
		height: 290px;
	}
}
</style>
