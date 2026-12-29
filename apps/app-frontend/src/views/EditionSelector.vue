<script setup lang="ts">
import { CubeIcon, LayersIcon } from '@modrinth/assets'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'

import CookieLogo from '@/app/shell/CookieLogo.vue'
import bedrockCookieUrl from '@/assets/edition-selector/bedrock-cookie.png'
import hearthBgUrl from '@/assets/edition-selector/hearth-bg.jpg'
import javaCookieUrl from '@/assets/edition-selector/java-cookie.png'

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
	cx: Spring
	cy: Spring
	cs: Spring
	crot: Spring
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

const router = useRouter()

const rootRef = ref<HTMLElement | null>(null)
const bgRef = ref<HTMLImageElement | null>(null)
const canvasRef = ref<HTMLCanvasElement | null>(null)
const zoomWrapRef = ref<HTMLDivElement | null>(null)
const bridgeCrumbRef = ref<HTMLSpanElement | null>(null)
const javaSlabRef = ref<HTMLButtonElement | null>(null)
const bedrockSlabRef = ref<HTMLButtonElement | null>(null)
const javaCookieRef = ref<HTMLImageElement | null>(null)
const bedrockCookieRef = ref<HTMLImageElement | null>(null)
const javaPlateRef = ref<HTMLDivElement | null>(null)
const bedrockPlateRef = ref<HTMLDivElement | null>(null)
const javaGridRef = ref<HTMLDivElement | null>(null)
const bedrockGridRef = ref<HTMLDivElement | null>(null)
const javaSpotRef = ref<HTMLDivElement | null>(null)
const bedrockSpotRef = ref<HTMLDivElement | null>(null)

const isEntering = ref(false)
const reducedMotion = ref(false)
const hovered = ref<EditionId | null>(null)
const selected = ref<EditionId | null>(null)
const launching = ref(false)
const veilOpen = ref(false)
const litCells = ref(0)
const targetZoom = ref(1)

const activeEdition = computed<EditionId | null>(() => hovered.value ?? selected.value)
const launchTitle = computed(() => (selected.value === 'bedrock' ? 'Bedrock' : 'Java'))
const launchCookieUrl = computed(() =>
	selected.value === 'bedrock' ? bedrockCookieUrl : javaCookieUrl,
)
const zoomLabel = computed(() =>
	Math.abs(targetZoom.value - 1) < 0.02 ? '1:1' : `${Math.round(targetZoom.value * 100)}%`,
)

const furnaceCellIndices = Array.from({ length: 12 }, (_, idx) => idx)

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
		cx: makeSpring(0),
		cy: makeSpring(0),
		cs: makeSpring(1),
		crot: makeSpring(0),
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

const zoomSpring = makeSpring(1)
const bridgeX = makeSpring(0)
const bridgeRot = makeSpring(45)
const ptr = { x: 0, y: 0, tx: 0, ty: 0 }

let pressed: EditionId | null = null
let isUnmounted = false
let rafId: number | null = null
let enterTimer: number | null = null
let veilTimer: number | null = null
let navTimer: number | null = null
let barRafId: number | null = null
let resizeObserver: ResizeObserver | null = null
let canvasCtx: CanvasRenderingContext2D | null = null
let lastT = 0
let lastSparkTime = 0
let stageWidth = 1280
let stageHeight = 752

const PARTICLE_COUNT = 44
const MAX_SPARKS = 48
const particles: AmbientParticle[] = []
const sparks: BurstSpark[] = []
let sparkCursor = 0

function seedParticle(p: AmbientParticle, randomY: boolean) {
	p.x = Math.random() * stageWidth
	p.y = randomY ? Math.random() * stageHeight : stageHeight + 10 + Math.random() * 40
	p.vx = (Math.random() - 0.5) * 14
	p.vy = -(16 + Math.random() * 34)
	p.size = Math.random() > 0.42 ? 2 + Math.floor(Math.random() * 3) : 3 + Math.random() * 3
	p.alpha = 0.24 + Math.random() * 0.58
	p.phase = Math.random() * Math.PI * 2
	p.square = Math.random() > 0.32
	p.hot = Math.random() > 0.55
}

for (let i = 0; i < PARTICLE_COUNT; i++) {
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

for (let i = 0; i < MAX_SPARKS; i++) {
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

function burstSparks(cx: number, cy: number, count: number) {
	if (reducedMotion.value) return
	for (let i = 0; i < count; i++) {
		const ang = -Math.PI * 0.92 + Math.random() * Math.PI * 0.84
		const spd = 48 + Math.random() * 148
		spawnSpark(
			cx + (Math.random() - 0.5) * 84,
			cy + (Math.random() - 0.5) * 44,
			Math.cos(ang) * spd,
			Math.sin(ang) * spd - 24,
			Math.random() > 0.45 ? 3 + Math.floor(Math.random() * 3) : 2.5 + Math.random() * 2.5,
			0.55 + Math.random() * 0.65,
		)
	}
}

function clearTimers() {
	if (enterTimer !== null) {
		window.clearTimeout(enterTimer)
		enterTimer = null
	}
	if (veilTimer !== null) {
		window.clearTimeout(veilTimer)
		veilTimer = null
	}
	if (navTimer !== null) {
		window.clearTimeout(navTimer)
		navTimer = null
	}
	if (barRafId !== null) {
		window.cancelAnimationFrame(barRafId)
		barRafId = null
	}
}

function resizeCanvas() {
	const root = rootRef.value
	const canvas = canvasRef.value
	if (!root || !canvas) return
	const rect = root.getBoundingClientRect()
	const dpr = Math.min(window.devicePixelRatio || 1, 2)
	stageWidth = Math.max(1, rect.width)
	stageHeight = Math.max(1, rect.height)
	canvas.width = Math.floor(stageWidth * dpr)
	canvas.height = Math.floor(stageHeight * dpr)
	if (canvasCtx) {
		canvasCtx.setTransform(dpr, 0, 0, dpr, 0, 0)
	}
}

function setZoom(next: number) {
	targetZoom.value = Math.max(0.78, Math.min(1.28, next))
}

function toggleMotion() {
	reducedMotion.value = !reducedMotion.value
	if (reducedMotion.value && isEntering.value) {
		isEntering.value = false
	}
}

function routeForEdition(ed: EditionId): string {
	return ed === 'bedrock' ? '/bedrock/play' : '/java'
}

function animateFurnaceBar() {
	const startedAt = performance.now()
	function step(now: number) {
		if (isUnmounted || !veilOpen.value) return
		const p = Math.min(1, (now - startedAt) / 260)
		litCells.value = Math.round(p * 12)
		if (p < 1) {
			barRafId = window.requestAnimationFrame(step)
		}
	}
	barRafId = window.requestAnimationFrame(step)
}

function launchEdition(ed: EditionId) {
	if (launching.value || veilOpen.value) return
	selected.value = ed
	hovered.value = ed
	pressed = null
	launching.value = true
	if (isEntering.value) {
		isEntering.value = false
	}
	if (reducedMotion.value) {
		veilOpen.value = true
		litCells.value = 12
		void router.push(routeForEdition(ed))
		return
	}
	const rootRect = rootRef.value?.getBoundingClientRect()
	const slabEl = ed === 'bedrock' ? bedrockSlabRef.value : javaSlabRef.value
	if (rootRect && slabEl) {
		const r = slabEl.getBoundingClientRect()
		burstSparks(r.left - rootRect.left + r.width * 0.5, r.top - rootRect.top + r.height * 0.44, 28)
	}
	veilTimer = window.setTimeout(() => {
		if (isUnmounted) return
		veilOpen.value = true
		litCells.value = 3
		animateFurnaceBar()
	}, 140)
	navTimer = window.setTimeout(() => {
		if (isUnmounted) return
		void router.push(routeForEdition(ed))
	}, 420)
}

function resetSelection() {
	clearTimers()
	launching.value = false
	veilOpen.value = false
	litCells.value = 0
	pressed = null
	selected.value = null
	hovered.value = null
}

function onSlabEnter(ed: EditionId) {
	if (launching.value || veilOpen.value) return
	hovered.value = ed
}

function onSlabDown(ed: EditionId) {
	if (launching.value || veilOpen.value) return
	pressed = ed
}

function onSlabMove(ed: EditionId, e: PointerEvent) {
	if (launching.value || veilOpen.value) return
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
	if (rootRect && nowMs - lastSparkTime > 65) {
		lastSparkTime = nowMs
		spawnSpark(
			r.left - rootRect.left + r.width * 0.5 + (Math.random() - 0.5) * 120,
			r.top - rootRect.top + r.height * 0.44 + (Math.random() - 0.5) * 80,
			(Math.random() - 0.5) * 26,
			-(28 + Math.random() * 52),
			2.5 + Math.random() * 2,
			0.55 + Math.random() * 0.45,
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
	if (!launching.value && !veilOpen.value && hovered.value === ed) {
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

function onRootWheel(e: WheelEvent) {
	if (launching.value || veilOpen.value) return
	e.preventDefault()
	setZoom(targetZoom.value + (e.deltaY < 0 ? 0.06 : -0.06))
}

function onWindowKeyDown(e: KeyboardEvent) {
	if (e.key === '1' || e.key === 'ArrowLeft') {
		if (launching.value || veilOpen.value) return
		selected.value = 'java'
	} else if (e.key === '2' || e.key === 'ArrowRight') {
		if (launching.value || veilOpen.value) return
		selected.value = 'bedrock'
	} else if (e.key === 'Enter') {
		if (!veilOpen.value) {
			launchEdition(selected.value ?? hovered.value ?? 'java')
		}
	} else if (e.key === 'Escape') {
		resetSelection()
	} else if (e.key === '+' || e.key === '=') {
		setZoom(targetZoom.value + 0.1)
	} else if (e.key === '-') {
		setZoom(targetZoom.value - 0.1)
	} else if (e.key === '0') {
		setZoom(1)
	}
}

function applyEditionVisual(
	ed: EditionId,
	el: HTMLButtonElement | null,
	cookieEl: HTMLImageElement | null,
	plateEl: HTMLDivElement | null,
	gridEl: HTMLDivElement | null,
	spotEl: HTMLDivElement | null,
	active: EditionId | null,
	t: number,
	dt: number,
) {
	const st = slabState[ed]
	const isAct = active === ed
	const isPress = pressed === ed && !launching.value
	const isLaunch = launching.value && selected.value === ed

	if (el) {
		el.style.setProperty('--mx', `${st.mx.toFixed(1)}%`)
		el.style.setProperty('--my', `${st.my.toFixed(1)}%`)
	}

	const gRx = isAct && !reducedMotion.value ? -st.tty * 5.8 : 0
	const gRy = isAct && !reducedMotion.value ? st.tx * 6.4 : 0
	const gTy = isPress ? 2 : isLaunch ? -10 : isAct ? -7 : 0
	const gSc = isPress
		? 0.974
		: isLaunch
			? 1.055
			: isAct
				? 1.022
				: active && !launching.value
					? 0.986
					: 1

	const floatY = reducedMotion.value
		? 0
		: Math.sin(t * 1.65 + (ed === 'java' ? 0 : 1.8)) * (isAct ? 4.4 : 2.6)
	const gCx = isAct && !reducedMotion.value ? st.tx * 11 : 0
	const gCy = (isAct ? -10 : 0) + (isAct && !reducedMotion.value ? st.tty * 7.5 : 0) + floatY
	const gCs = isLaunch ? 1.1 : isAct ? 1.062 : 1
	const gCrot = isAct && !reducedMotion.value ? st.tx * 2.4 : 0

	const gPx = isAct && !reducedMotion.value ? st.tx * 4.2 : 0
	const gPy = isAct && !reducedMotion.value ? st.tty * 2.6 : 0
	const gGx = isAct && !reducedMotion.value ? -st.tx * 7.2 : 0
	const gGy = isAct && !reducedMotion.value ? -st.tty * 6 : 0

	const vRx = stepSpring(st.rx, gRx, 175, 19, dt)
	const vRy = stepSpring(st.ry, gRy, 175, 19, dt)
	const vTy = stepSpring(st.ty, gTy, 175, 19, dt)
	const vSc = stepSpring(st.sc, gSc, 190, 20, dt)

	const vCx = stepSpring(st.cx, gCx, 215, 16, dt)
	const vCy = stepSpring(st.cy, gCy, 215, 16, dt)
	const vCs = stepSpring(st.cs, gCs, 210, 17, dt)
	const vCr = stepSpring(st.crot, gCrot, 195, 16, dt)

	const vPx = stepSpring(st.px, gPx, 240, 20, dt)
	const vPy = stepSpring(st.py, gPy, 240, 20, dt)
	const vGx = stepSpring(st.gx, gGx, 160, 18, dt)
	const vGy = stepSpring(st.gy, gGy, 160, 18, dt)

	if (!isEntering.value) {
		if (el) {
			el.style.transform = `perspective(960px) translate3d(0, ${vTy.toFixed(2)}px, 0) rotateX(${vRx.toFixed(2)}deg) rotateY(${vRy.toFixed(2)}deg) scale(${vSc.toFixed(4)})`
		}
		if (cookieEl) {
			cookieEl.style.transform = `translate3d(${vCx.toFixed(2)}px, ${vCy.toFixed(2)}px, 0) rotate(${vCr.toFixed(2)}deg) scale(${vCs.toFixed(4)})`
		}
	}
	if (plateEl) {
		plateEl.style.transform = `translate3d(${vPx.toFixed(2)}px, ${vPy.toFixed(2)}px, 0)`
	}
	if (gridEl) {
		gridEl.style.transform = `translate3d(${vGx.toFixed(2)}px, ${vGy.toFixed(2)}px, 0)`
	}
	if (spotEl) {
		spotEl.style.transform = `translate3d(calc(-50% + ${(vCx * 1.4).toFixed(2)}px), ${(vCy * 0.4).toFixed(2)}px, 0) scale(${(isAct ? 1.18 : 1).toFixed(3)})`
	}
}

function animate(now: number) {
	if (isUnmounted) return
	const rawDt = now - lastT
	lastT = now
	const dt = Math.min(0.036, Math.max(0.001, rawDt * 0.001))
	const t = now * 0.001

	const curZoom = stepSpring(zoomSpring, targetZoom.value, 190, 22, dt)
	ptr.x = damp(ptr.x, ptr.tx, 4.5, dt)
	ptr.y = damp(ptr.y, ptr.ty, 4.5, dt)

	if (!isEntering.value && bgRef.value) {
		const bgScale = 1.04 + (curZoom - 1) * 0.22
		const bgX = reducedMotion.value ? 0 : -ptr.x * 13
		const bgY = reducedMotion.value ? 0 : -ptr.y * 9
		bgRef.value.style.transform = `translate3d(${bgX.toFixed(2)}px, ${bgY.toFixed(2)}px, 0) scale(${bgScale.toFixed(4)})`
	}
	if (zoomWrapRef.value) {
		zoomWrapRef.value.style.transform = `scale(${curZoom.toFixed(4)})`
	}

	const active = activeEdition.value
	const bGoalX = active === 'java' ? -3 : active === 'bedrock' ? 3 : 0
	const bGoalRot = active ? 135 : 45
	const bx = stepSpring(bridgeX, bGoalX, 180, 18, dt)
	const br = stepSpring(bridgeRot, bGoalRot, 160, 16, dt)
	if (bridgeCrumbRef.value) {
		bridgeCrumbRef.value.style.transform = `translate3d(${bx.toFixed(2)}px, 0, 0) rotate(${br.toFixed(1)}deg)`
	}

	applyEditionVisual(
		'java',
		javaSlabRef.value,
		javaCookieRef.value,
		javaPlateRef.value,
		javaGridRef.value,
		javaSpotRef.value,
		active,
		t,
		dt,
	)
	applyEditionVisual(
		'bedrock',
		bedrockSlabRef.value,
		bedrockCookieRef.value,
		bedrockPlateRef.value,
		bedrockGridRef.value,
		bedrockSpotRef.value,
		active,
		t,
		dt,
	)

	if (canvasCtx) {
		canvasCtx.clearRect(0, 0, stageWidth, stageHeight)
		const speedBoost = launching.value ? 2.6 : 1
		const driftBias = active === 'java' ? -18 : active === 'bedrock' ? 18 : 0
		for (let i = 0; i < particles.length; i++) {
			const p = particles[i]
			if (!reducedMotion.value) {
				p.x += (p.vx + Math.sin(t * 0.9 + p.phase) * 9 + driftBias * 0.25) * dt * speedBoost
				p.y += p.vy * dt * speedBoost
				if (p.y < -14 || p.x < -20 || p.x > stageWidth + 20) {
					seedParticle(p, false)
				}
			}
			const lifeFade = Math.max(0, Math.min(1, p.y / (stageHeight * 0.55)))
			const flicker = reducedMotion.value ? 0.9 : 0.72 + Math.sin(t * 3.1 + p.phase) * 0.28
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

		for (let i = 0; i < MAX_SPARKS; i++) {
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
			sp.vy -= 24 * dt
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
	reducedMotion.value = window.matchMedia('(prefers-reduced-motion: reduce)').matches
	if (!reducedMotion.value) {
		isEntering.value = true
		enterTimer = window.setTimeout(() => {
			if (!isUnmounted) {
				isEntering.value = false
			}
		}, 1150)
	}

	if (canvasRef.value) {
		canvasCtx = canvasRef.value.getContext('2d')
	}
	resizeCanvas()
	if (rootRef.value && typeof ResizeObserver !== 'undefined') {
		resizeObserver = new ResizeObserver(resizeCanvas)
		resizeObserver.observe(rootRef.value)
	}

	rootRef.value?.addEventListener('wheel', onRootWheel, { passive: false })
	window.addEventListener('pointermove', onWindowPointerMove)
	window.addEventListener('pointerup', onWindowPointerUp)
	window.addEventListener('keydown', onWindowKeyDown)

	lastT = performance.now()
	rafId = window.requestAnimationFrame(animate)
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
	rootRef.value?.removeEventListener('wheel', onRootWheel)
	window.removeEventListener('pointermove', onWindowPointerMove)
	window.removeEventListener('pointerup', onWindowPointerUp)
	window.removeEventListener('keydown', onWindowKeyDown)
})
</script>

<template>
	<main
		ref="rootRef"
		class="edition-selector"
		:class="{ 'is-entering': isEntering, 'is-reduced': reducedMotion }"
		aria-label="CookieLauncher Edition Selector"
	>
		<div class="hearth-layer" aria-hidden="true">
			<img ref="bgRef" class="hearth-bg" :src="hearthBgUrl" alt="" />
			<div class="hearth-glow"></div>
			<div class="hearth-vignette"></div>
		</div>
		<div class="hearth-grain" aria-hidden="true"></div>
		<canvas ref="canvasRef" class="hearth-canvas" aria-hidden="true"></canvas>

		<div class="selector-hud">
			<div class="hud-pill zoom-group" role="group" aria-label="Zoom">
				<button
					type="button"
					class="zoom-btn"
					aria-label="Zoom out"
					@click="setZoom(targetZoom - 0.1)"
				>
					&minus;
				</button>
				<button type="button" class="zoom-btn" aria-label="Reset zoom" @click="setZoom(1)">
					{{ zoomLabel }}
				</button>
				<button
					type="button"
					class="zoom-btn"
					aria-label="Zoom in"
					@click="setZoom(targetZoom + 0.1)"
				>
					+
				</button>
			</div>
			<button
				type="button"
				class="hud-pill motion-pill"
				:class="{ 'is-on': !reducedMotion }"
				:aria-pressed="!reducedMotion"
				@click="toggleMotion"
			>
				Motion
			</button>
		</div>

		<div class="stage-root">
			<div ref="zoomWrapRef" class="stage-zoom-wrap">
				<header class="crest-header">
					<div class="crest-shell">
						<div class="crest-core">
							<CookieLogo :size="44" compact />
							<h1 class="crest-title">Cookie<span>Launcher</span></h1>
						</div>
					</div>
					<div class="crest-divider" aria-hidden="true">
						<span class="crest-line"></span>
						<span class="crest-diamond"></span>
						<span class="crest-line right"></span>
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
							'is-launching': launching && selected === 'java',
							'is-receding': launching && selected !== 'java',
						}"
						aria-label="Java"
						@pointerenter="onSlabEnter('java')"
						@pointerdown="onSlabDown('java')"
						@pointermove="onSlabMove('java', $event)"
						@pointerleave="onSlabLeave('java')"
						@click="launchEdition('java')"
					>
						<span class="slab-bezel-glint" aria-hidden="true"></span>
						<span class="rivet tl" aria-hidden="true"></span>
						<span class="rivet tr" aria-hidden="true"></span>
						<span class="rivet bl" aria-hidden="true"></span>
						<span class="rivet br" aria-hidden="true"></span>
						<div class="slab-core">
							<div ref="javaGridRef" class="slab-grid-tex" aria-hidden="true"></div>
							<div ref="javaSpotRef" class="slab-spotlight" aria-hidden="true"></div>
							<div class="slab-rack-bars" aria-hidden="true"></div>
							<div class="slab-top-row">
								<span class="ed-mark" aria-hidden="true">
									<CubeIcon class="ed-mark-icon" />
								</span>
								<span class="ember-pip" aria-hidden="true"></span>
							</div>
							<div class="cookie-stage">
								<div class="cookie-halo" aria-hidden="true"></div>
								<img
									ref="javaCookieRef"
									class="cookie-img"
									:src="javaCookieUrl"
									alt=""
									draggable="false"
								/>
							</div>
							<div ref="javaPlateRef" class="brass-plate">
								<span class="plate-sheen" aria-hidden="true"></span>
								<span class="plate-groove" aria-hidden="true"></span>
								<span class="plate-rivet l" aria-hidden="true"></span>
								<span class="plate-rivet r" aria-hidden="true"></span>
								<span class="plate-title">Java</span>
							</div>
							<p class="edition-caption">Classic PC edition &middot; Endless craft</p>
							<div class="furnace-strip" aria-hidden="true">
								<span class="furnace-fill"></span>
							</div>
						</div>
					</button>

					<div class="center-bridge" aria-hidden="true">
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
							'is-launching': launching && selected === 'bedrock',
							'is-receding': launching && selected !== 'bedrock',
						}"
						aria-label="Bedrock"
						@pointerenter="onSlabEnter('bedrock')"
						@pointerdown="onSlabDown('bedrock')"
						@pointermove="onSlabMove('bedrock', $event)"
						@pointerleave="onSlabLeave('bedrock')"
						@click="launchEdition('bedrock')"
					>
						<span class="slab-bezel-glint" aria-hidden="true"></span>
						<span class="rivet tl" aria-hidden="true"></span>
						<span class="rivet tr" aria-hidden="true"></span>
						<span class="rivet bl" aria-hidden="true"></span>
						<span class="rivet br" aria-hidden="true"></span>
						<div class="slab-core">
							<div ref="bedrockGridRef" class="slab-grid-tex" aria-hidden="true"></div>
							<div ref="bedrockSpotRef" class="slab-spotlight" aria-hidden="true"></div>
							<div class="slab-rack-bars" aria-hidden="true"></div>
							<div class="slab-top-row">
								<span class="ed-mark" aria-hidden="true">
									<LayersIcon class="ed-mark-icon" />
								</span>
								<span class="ember-pip" aria-hidden="true"></span>
							</div>
							<div class="cookie-stage">
								<div class="cookie-halo" aria-hidden="true"></div>
								<img
									ref="bedrockCookieRef"
									class="cookie-img"
									:src="bedrockCookieUrl"
									alt=""
									draggable="false"
								/>
							</div>
							<div ref="bedrockPlateRef" class="brass-plate">
								<span class="plate-sheen" aria-hidden="true"></span>
								<span class="plate-groove" aria-hidden="true"></span>
								<span class="plate-rivet l" aria-hidden="true"></span>
								<span class="plate-rivet r" aria-hidden="true"></span>
								<span class="plate-title">Bedrock</span>
							</div>
							<p class="edition-caption">Cross-play edition &middot; Seamless worlds</p>
							<div class="furnace-strip" aria-hidden="true">
								<span class="furnace-fill"></span>
							</div>
						</div>
					</button>
				</nav>
			</div>
		</div>

		<div class="whisper-hint">&larr; &rarr; &middot; Enter &middot; Scroll Zoom</div>

		<div
			class="launch-veil"
			:class="{ 'is-open': veilOpen }"
			aria-live="polite"
			:aria-hidden="!veilOpen"
		>
			<CookieLogo :size="40" compact />
			<div class="veil-cookie-wrap" aria-hidden="true">
				<div class="veil-cookie-halo"></div>
				<img class="veil-cookie-img" :src="launchCookieUrl" alt="" draggable="false" />
			</div>
			<h2 class="launch-heading">{{ launchTitle }}</h2>
			<div class="furnace-bar" aria-hidden="true">
				<span
					v-for="idx in furnaceCellIndices"
					:key="idx"
					class="furnace-cell"
					:class="{ 'is-lit': idx < litCells }"
				></span>
			</div>
		</div>
	</main>
</template>

<style scoped>
.edition-selector {
	position: relative;
	width: 100%;
	height: 100%;
	min-height: 100%;
	overflow: hidden;
	background-color: #120f0d;
	color: #faf5ef;
	font-family: var(--font-standard, 'IBM Plex Sans', 'Segoe UI', system-ui, sans-serif);
	user-select: none;
}

.hearth-layer {
	position: absolute;
	inset: 0;
	z-index: 0;
	overflow: hidden;
	background-color: #120f0d;
	pointer-events: none;
}

.hearth-bg {
	position: absolute;
	inset: -4%;
	width: 108%;
	height: 108%;
	object-fit: cover;
	object-position: center 54%;
	filter: brightness(1.06) saturate(1.12) contrast(1.06);
	transform: translate3d(0, 0, 0) scale(1.04);
	will-change: transform;
}

.edition-selector.is-entering .hearth-bg {
	animation: bgSettle 1100ms cubic-bezier(0.16, 1, 0.3, 1) both;
}

@keyframes bgSettle {
	from {
		transform: translate3d(0, 0, 0) scale(1.1);
	}
	to {
		transform: translate3d(0, 0, 0) scale(1.04);
	}
}

.hearth-glow {
	position: absolute;
	inset: 0;
	pointer-events: none;
	background:
		radial-gradient(
			64% 52% at 50% 88%,
			rgba(245, 152, 36, 0.28) 0%,
			rgba(194, 65, 12, 0.12) 44%,
			transparent 74%
		),
		radial-gradient(50% 38% at 16% 24%, rgba(253, 214, 134, 0.14) 0%, transparent 68%);
	animation: hearthBreathe 5.6s ease-in-out infinite alternate;
}

@keyframes hearthBreathe {
	from {
		opacity: 0.78;
	}
	to {
		opacity: 1;
	}
}

.hearth-vignette {
	position: absolute;
	inset: 0;
	pointer-events: none;
	background:
		radial-gradient(
			96% 88% at 50% 48%,
			rgba(18, 15, 13, 0.06) 0%,
			rgba(18, 15, 13, 0.34) 68%,
			rgba(12, 9, 7, 0.78) 100%
		),
		linear-gradient(
			180deg,
			rgba(16, 12, 10, 0.56) 0%,
			rgba(16, 12, 10, 0.08) 26%,
			rgba(16, 12, 10, 0.1) 76%,
			rgba(12, 9, 7, 0.68) 100%
		);
}

.hearth-grain {
	position: absolute;
	inset: 0;
	z-index: 2;
	pointer-events: none;
	opacity: 0.032;
	background-image: url("data:image/svg+xml,%3Csvg viewBox='0 0 180 180' xmlns='http://www.w3.org/2000/svg'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.88' numOctaves='2' stitchTiles='stitch'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23n)' opacity='1'/%3E%3C/svg%3E");
}

.hearth-canvas {
	position: absolute;
	inset: 0;
	z-index: 3;
	width: 100%;
	height: 100%;
	pointer-events: none;
}

.selector-hud {
	position: absolute;
	top: 14px;
	right: 18px;
	z-index: 16;
	display: inline-flex;
	align-items: center;
	gap: 8px;
}

.hud-pill {
	height: 28px;
	display: inline-flex;
	align-items: center;
	border-radius: 9999px;
	border: 1px solid rgba(245, 198, 114, 0.22);
	background: rgba(26, 20, 16, 0.68);
	backdrop-filter: blur(10px);
	color: rgba(246, 234, 214, 0.84);
	font-size: 11px;
}

.zoom-group {
	padding: 0 3px;
	gap: 1px;
}

.zoom-btn {
	height: 22px;
	min-width: 24px;
	padding: 0 7px;
	border: none;
	border-radius: 9999px;
	background: transparent;
	color: rgba(246, 234, 214, 0.84);
	font-family: var(--font-mono, 'JetBrains Mono', 'Cascadia Code', Consolas, monospace);
	font-size: 11px;
	cursor: pointer;
	transition:
		background-color 200ms cubic-bezier(0.22, 1, 0.36, 1),
		color 200ms ease,
		transform 140ms ease;
}

.zoom-btn:hover {
	background: rgba(245, 158, 11, 0.18);
	color: #faf5ef;
}

.zoom-btn:active {
	transform: scale(0.93);
}

.motion-pill {
	padding: 0 12px;
	font-weight: 600;
	letter-spacing: 0.01em;
	cursor: pointer;
	transition:
		background-color 220ms cubic-bezier(0.22, 1, 0.36, 1),
		border-color 220ms ease,
		color 220ms ease,
		transform 140ms ease;
}

.motion-pill:hover {
	border-color: rgba(245, 198, 114, 0.5);
	color: #faf5ef;
}

.motion-pill:active {
	transform: scale(0.96);
}

.motion-pill.is-on {
	background: linear-gradient(180deg, #f5b646 0%, #d9821a 100%);
	border-color: rgba(253, 230, 138, 0.72);
	color: #160e08;
}

.stage-root {
	position: relative;
	z-index: 8;
	width: 100%;
	height: 100%;
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: center;
	padding: 36px 24px 48px;
}

.stage-zoom-wrap {
	width: 100%;
	max-width: 960px;
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 26px;
	transform-origin: center center;
	transform: scale(1);
	will-change: transform;
}

.crest-header {
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 14px;
}

.crest-shell {
	padding: 4px;
	border-radius: 9999px;
	background: linear-gradient(
		180deg,
		rgba(253, 230, 138, 0.28) 0%,
		rgba(120, 74, 34, 0.26) 55%,
		rgba(20, 14, 10, 0.72) 100%
	);
	box-shadow:
		0 18px 40px rgba(0, 0, 0, 0.52),
		0 0 36px rgba(245, 158, 11, 0.14);
}

.edition-selector.is-entering .crest-shell {
	animation: crestEnter 680ms cubic-bezier(0.16, 1, 0.3, 1) 80ms both;
}

@keyframes crestEnter {
	from {
		opacity: 0;
		transform: translate3d(0, -18px, 0) scale(0.94);
		filter: blur(6px);
	}
	to {
		opacity: 1;
		transform: translate3d(0, 0, 0) scale(1);
		filter: blur(0);
	}
}

.crest-core {
	display: inline-flex;
	align-items: center;
	gap: 14px;
	padding: 8px 26px 8px 11px;
	border-radius: 9999px;
	background: linear-gradient(180deg, rgba(28, 21, 16, 0.9) 0%, rgba(18, 14, 11, 0.94) 100%);
	border: 1px solid rgba(253, 230, 138, 0.14);
	box-shadow: inset 0 1px 0 rgba(253, 230, 138, 0.14);
}

.crest-title {
	margin: 0;
	font-family: Georgia, 'Palatino Linotype', 'Book Antiqua', serif;
	font-size: clamp(1.55rem, 2.4vw, 1.95rem);
	font-weight: 700;
	letter-spacing: 0.015em;
	line-height: 1;
	color: #faf5ef;
	white-space: nowrap;
}

.crest-title span {
	color: #f59e0b;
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
	transform-origin: right center;
	background: linear-gradient(90deg, transparent, rgba(245, 182, 74, 0.56));
}

.crest-line.right {
	transform-origin: left center;
	background: linear-gradient(270deg, transparent, rgba(245, 182, 74, 0.56));
}

.crest-diamond {
	width: 7px;
	height: 7px;
	background: #f59e0b;
	transform: rotate(45deg);
	box-shadow: 0 0 10px rgba(245, 158, 11, 0.72);
}

.edition-selector.is-entering .crest-line {
	animation: lineDraw 600ms cubic-bezier(0.16, 1, 0.3, 1) 180ms both;
}

@keyframes lineDraw {
	from {
		opacity: 0;
		transform: scaleX(0);
	}
	to {
		opacity: 1;
		transform: scaleX(1);
	}
}

.edition-selector.is-entering .crest-diamond {
	animation: diamondPop 520ms cubic-bezier(0.34, 1.56, 0.64, 1) 240ms both;
}

@keyframes diamondPop {
	from {
		opacity: 0;
		transform: scale(0) rotate(0deg);
	}
	to {
		opacity: 1;
		transform: scale(1) rotate(45deg);
	}
}

.edition-grid {
	width: 100%;
	display: grid;
	grid-template-columns: minmax(0, 1fr) 30px minmax(0, 1fr);
	align-items: stretch;
	gap: 10px;
}

.center-bridge {
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: center;
	gap: 14px;
	pointer-events: none;
}

.bridge-stem {
	width: 1px;
	height: 92px;
	background: linear-gradient(180deg, transparent, rgba(245, 182, 74, 0.36), transparent);
}

.bridge-crumb {
	width: 10px;
	height: 10px;
	border-radius: 2px;
	background: linear-gradient(135deg, #fde68a 0%, #f59e0b 65%, #c2410c 100%);
	transform: translate3d(0, 0, 0) rotate(45deg);
	box-shadow: 0 0 14px rgba(245, 158, 11, 0.55);
	will-change: transform;
}

.edition-slab {
	position: relative;
	--mx: 50%;
	--my: 24%;
	padding: 7px;
	border: none;
	border-radius: 22px;
	overflow: hidden;
	background: linear-gradient(
		180deg,
		rgba(253, 230, 138, 0.24) 0%,
		rgba(108, 72, 42, 0.42) 38%,
		rgba(28, 20, 15, 0.9) 100%
	);
	box-shadow:
		0 26px 54px rgba(0, 0, 0, 0.56),
		0 6px 18px rgba(0, 0, 0, 0.38),
		inset 0 1px 0 rgba(253, 230, 138, 0.28);
	cursor: pointer;
	color: inherit;
	text-align: left;
	outline: none;
	transform-style: preserve-3d;
	will-change: transform, opacity, filter;
	transition:
		opacity 420ms cubic-bezier(0.22, 1, 0.36, 1),
		filter 420ms cubic-bezier(0.22, 1, 0.36, 1),
		box-shadow 420ms cubic-bezier(0.22, 1, 0.36, 1);
}

.edition-selector.is-entering .edition-slab[data-edition='java'] {
	animation: slabEnter 760ms cubic-bezier(0.16, 1, 0.3, 1) 170ms both;
}

.edition-selector.is-entering .edition-slab[data-edition='bedrock'] {
	animation: slabEnter 760ms cubic-bezier(0.16, 1, 0.3, 1) 280ms both;
}

@keyframes slabEnter {
	from {
		opacity: 0;
		transform: perspective(960px) translate3d(0, 34px, 0) scale(0.95);
		filter: blur(6px);
	}
	to {
		opacity: 1;
		transform: perspective(960px) translate3d(0, 0, 0) scale(1);
		filter: blur(0);
	}
}

.slab-bezel-glint {
	position: absolute;
	inset: 0;
	border-radius: 22px;
	pointer-events: none;
	opacity: 0;
	background: radial-gradient(
		280px 220px at var(--mx) var(--my),
		rgba(254, 240, 138, 0.52) 0%,
		rgba(245, 158, 11, 0.16) 40%,
		transparent 72%
	);
	transition: opacity 340ms cubic-bezier(0.22, 1, 0.36, 1);
}

.edition-slab.is-focused .slab-bezel-glint {
	opacity: 1;
}

.edition-slab:focus-visible {
	box-shadow:
		0 28px 60px rgba(0, 0, 0, 0.62),
		0 0 0 2px #fbbf24,
		0 0 38px rgba(245, 158, 11, 0.42);
}

.edition-slab.is-focused {
	background: linear-gradient(
		180deg,
		rgba(253, 230, 138, 0.56) 0%,
		rgba(202, 126, 42, 0.52) 45%,
		rgba(44, 28, 18, 0.94) 100%
	);
	box-shadow:
		0 32px 68px rgba(0, 0, 0, 0.66),
		0 0 42px rgba(245, 158, 11, 0.28),
		inset 0 1px 0 rgba(254, 240, 138, 0.55);
}

.edition-slab.is-dimmed {
	opacity: 0.66;
	filter: saturate(0.76) brightness(0.84);
}

.edition-slab.is-launching {
	z-index: 6;
	box-shadow:
		0 34px 72px rgba(0, 0, 0, 0.72),
		0 0 64px rgba(245, 158, 11, 0.48),
		inset 0 1px 0 rgba(254, 240, 138, 0.75);
}

.edition-slab.is-receding {
	opacity: 0;
	filter: blur(5px) brightness(0.6);
	pointer-events: none;
}

.rivet {
	position: absolute;
	width: 6px;
	height: 6px;
	border-radius: 9999px;
	background: radial-gradient(circle at 35% 32%, #fde68a 0%, #c88b3a 52%, #4a2a0d 100%);
	box-shadow: 0 1px 2px rgba(0, 0, 0, 0.72);
	z-index: 4;
	pointer-events: none;
}

.rivet.tl {
	top: 10px;
	left: 10px;
}

.rivet.tr {
	top: 10px;
	right: 10px;
}

.rivet.bl {
	bottom: 10px;
	left: 10px;
}

.rivet.br {
	bottom: 10px;
	right: 10px;
}

.slab-core {
	position: relative;
	z-index: 1;
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 10px;
	padding: 16px 22px 18px;
	border-radius: 15px;
	overflow: hidden;
	background:
		radial-gradient(
			88% 72% at 50% 34%,
			rgba(245, 166, 56, 0.16) 0%,
			rgba(42, 27, 18, 0.34) 44%,
			rgba(18, 13, 10, 0.8) 86%
		),
		linear-gradient(
			180deg,
			rgba(27, 20, 16, 0.78) 0%,
			rgba(20, 15, 12, 0.74) 58%,
			rgba(16, 12, 9, 0.86) 100%
		);
	backdrop-filter: blur(8px);
	box-shadow:
		inset 0 2px 10px rgba(0, 0, 0, 0.68),
		inset 0 1px 0 rgba(253, 230, 138, 0.1);
}

.slab-grid-tex {
	position: absolute;
	inset: -10px;
	pointer-events: none;
	opacity: 0.045;
	background-image:
		linear-gradient(rgba(253, 230, 138, 0.7) 1px, transparent 1px),
		linear-gradient(90deg, rgba(253, 230, 138, 0.7) 1px, transparent 1px);
	background-size: 24px 24px;
	mask-image: radial-gradient(circle at 50% 42%, #000 18%, transparent 78%);
	will-change: transform;
	transition: opacity 420ms cubic-bezier(0.22, 1, 0.36, 1);
}

.edition-slab.is-focused .slab-grid-tex {
	opacity: 0.12;
}

.slab-rack-bars {
	position: absolute;
	left: 18px;
	right: 18px;
	bottom: 98px;
	height: 54px;
	pointer-events: none;
	opacity: 0.22;
	background: repeating-linear-gradient(
		90deg,
		transparent 0 18px,
		rgba(235, 200, 152, 0.36) 18px 20px
	);
	border-top: 2px solid rgba(235, 200, 152, 0.28);
	border-bottom: 2px solid rgba(235, 200, 152, 0.2);
	mask-image: linear-gradient(180deg, transparent, #000 32%, #000 72%, transparent);
}

.slab-spotlight {
	position: absolute;
	top: -28%;
	left: 50%;
	width: 280px;
	height: 260px;
	transform: translate3d(-50%, 0, 0);
	pointer-events: none;
	opacity: 0.34;
	background: radial-gradient(
		circle at 50% 50%,
		rgba(255, 214, 128, 0.42) 0%,
		rgba(245, 158, 11, 0.14) 44%,
		transparent 72%
	);
	will-change: transform, opacity;
	transition: opacity 420ms cubic-bezier(0.22, 1, 0.36, 1);
}

.edition-slab.is-focused .slab-spotlight {
	opacity: 0.9;
}

.slab-top-row {
	position: relative;
	z-index: 2;
	width: 100%;
	display: flex;
	align-items: center;
	justify-content: space-between;
}

.ed-mark {
	width: 30px;
	height: 30px;
	border-radius: 9px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	background: rgba(38, 28, 20, 0.78);
	border: 1px solid rgba(245, 186, 82, 0.28);
	color: #f4be5e;
	box-shadow: inset 0 1px 0 rgba(253, 230, 138, 0.18);
}

.ed-mark-icon {
	width: 17px;
	height: 17px;
}

.ember-pip {
	width: 8px;
	height: 8px;
	margin-right: 4px;
	border-radius: 9999px;
	background: radial-gradient(circle at 35% 32%, #6e4e34 0%, #2a1d14 78%);
	border: 1px solid rgba(245, 198, 114, 0.24);
	box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.72);
	transition:
		background 300ms ease,
		box-shadow 360ms cubic-bezier(0.22, 1, 0.36, 1),
		border-color 300ms ease,
		transform 300ms cubic-bezier(0.34, 1.56, 0.64, 1);
}

.edition-slab.is-focused .ember-pip {
	background: radial-gradient(circle at 35% 32%, #fef08a 0%, #f59e0b 60%, #c2410c 100%);
	border-color: #fde68a;
	box-shadow:
		0 0 12px rgba(245, 158, 11, 0.92),
		0 0 4px rgba(254, 240, 138, 0.85);
	transform: scale(1.22);
}

.cookie-stage {
	position: relative;
	z-index: 2;
	width: 236px;
	height: 236px;
	display: flex;
	align-items: center;
	justify-content: center;
	margin: -6px 0 0;
}

.cookie-halo {
	position: absolute;
	inset: 14%;
	border-radius: 9999px;
	background: radial-gradient(
		circle,
		rgba(251, 191, 36, 0.38) 0%,
		rgba(234, 88, 12, 0.12) 56%,
		transparent 76%
	);
	filter: blur(12px);
	opacity: 0.56;
	transform: scale(0.94);
	transition:
		opacity 420ms cubic-bezier(0.22, 1, 0.36, 1),
		transform 520ms cubic-bezier(0.22, 1, 0.36, 1);
}

.edition-slab.is-focused .cookie-halo {
	opacity: 1;
	transform: scale(1.18);
}

.cookie-img {
	position: relative;
	width: 228px;
	height: 228px;
	object-fit: contain;
	pointer-events: none;
	filter: drop-shadow(0 18px 22px rgba(0, 0, 0, 0.68));
	transform: translate3d(0, 0, 0) scale(1);
	will-change: transform;
	transition: filter 420ms cubic-bezier(0.22, 1, 0.36, 1);
}

.edition-selector.is-entering .edition-slab[data-edition='java'] .cookie-img {
	animation: cookieRise 760ms cubic-bezier(0.34, 1.48, 0.64, 1) 260ms both;
}

.edition-selector.is-entering .edition-slab[data-edition='bedrock'] .cookie-img {
	animation: cookieRise 760ms cubic-bezier(0.34, 1.48, 0.64, 1) 370ms both;
}

@keyframes cookieRise {
	from {
		opacity: 0;
		transform: translate3d(0, 22px, 0) scale(0.84);
	}
	to {
		opacity: 1;
		transform: translate3d(0, 0, 0) scale(1);
	}
}

.edition-slab.is-focused .cookie-img {
	filter: drop-shadow(0 26px 30px rgba(0, 0, 0, 0.74))
		drop-shadow(0 0 22px rgba(245, 158, 11, 0.28));
}

.brass-plate {
	position: relative;
	z-index: 2;
	width: 100%;
	max-width: 236px;
	height: 48px;
	display: flex;
	align-items: center;
	justify-content: center;
	border-radius: 9px;
	overflow: hidden;
	background: linear-gradient(
		135deg,
		#b87e30 0%,
		#f5d386 24%,
		#be802c 52%,
		#edc170 80%,
		#8f5c1a 100%
	);
	box-shadow:
		0 8px 18px rgba(0, 0, 0, 0.48),
		inset 0 1px 0 rgba(255, 244, 208, 0.72),
		inset 0 -2px 3px rgba(72, 38, 8, 0.56);
	will-change: transform;
	transition:
		filter 320ms cubic-bezier(0.22, 1, 0.36, 1),
		box-shadow 320ms ease;
}

.plate-sheen {
	position: absolute;
	top: -20%;
	bottom: -20%;
	left: -45%;
	width: 42%;
	pointer-events: none;
	background: linear-gradient(
		90deg,
		transparent 0%,
		rgba(255, 250, 228, 0.62) 50%,
		transparent 100%
	);
	transform: skewX(-24deg) translate3d(0, 0, 0);
	transition: transform 720ms cubic-bezier(0.22, 1, 0.36, 1);
}

.edition-slab.is-focused .plate-sheen {
	transform: skewX(-24deg) translate3d(420%, 0, 0);
}

.edition-slab.is-focused .brass-plate {
	filter: brightness(1.09);
	box-shadow:
		0 10px 24px rgba(0, 0, 0, 0.56),
		0 0 22px rgba(245, 158, 11, 0.32),
		inset 0 1px 0 rgba(255, 248, 224, 0.88),
		inset 0 -2px 3px rgba(72, 38, 8, 0.48);
}

.plate-groove {
	position: absolute;
	inset: 4px;
	border-radius: 6px;
	border: 1px solid rgba(58, 32, 10, 0.46);
	box-shadow: inset 0 1px 0 rgba(255, 240, 198, 0.38);
	pointer-events: none;
}

.plate-rivet {
	position: absolute;
	top: 50%;
	width: 5px;
	height: 5px;
	border-radius: 9999px;
	transform: translateY(-50%);
	background: radial-gradient(circle at 35% 30%, #fff0c4 0%, #6b4114 68%, #281606 100%);
	pointer-events: none;
}

.plate-rivet.l {
	left: 10px;
}

.plate-rivet.r {
	right: 10px;
}

.plate-title {
	position: relative;
	z-index: 1;
	font-family: Georgia, 'Palatino Linotype', 'Book Antiqua', serif;
	font-size: 23px;
	font-weight: 700;
	letter-spacing: 0.025em;
	color: #241306;
	text-shadow: 0 1px 0 rgba(255, 238, 196, 0.48);
}

.edition-caption {
	position: relative;
	z-index: 2;
	margin: 2px 0 0;
	font-size: 13px;
	font-weight: 500;
	letter-spacing: 0.025em;
	line-height: 1.35;
	color: rgba(226, 204, 174, 0.78);
	text-align: center;
	white-space: nowrap;
	transition:
		color 360ms cubic-bezier(0.22, 1, 0.36, 1),
		transform 360ms cubic-bezier(0.22, 1, 0.36, 1);
}

.edition-slab.is-focused .edition-caption {
	color: #faebd0;
	transform: translate3d(0, -1px, 0);
}

.edition-selector.is-entering .edition-caption {
	animation: fadeUpSoft 560ms cubic-bezier(0.16, 1, 0.3, 1) 430ms both;
}

@keyframes fadeUpSoft {
	from {
		opacity: 0;
		transform: translate3d(0, 10px, 0);
	}
	to {
		opacity: 1;
		transform: translate3d(0, 0, 0);
	}
}

.furnace-strip {
	position: absolute;
	left: 14%;
	right: 14%;
	bottom: 0;
	height: 4px;
	border-radius: 9999px 9999px 0 0;
	background: rgba(146, 94, 42, 0.24);
	overflow: hidden;
}

.furnace-fill {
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
	box-shadow: 0 0 14px rgba(245, 158, 11, 0.85);
	transform: scaleX(0);
	transform-origin: center center;
	transition: transform 440ms cubic-bezier(0.22, 1, 0.36, 1);
}

.edition-slab.is-focused .furnace-fill {
	transform: scaleX(1);
}

.whisper-hint {
	position: absolute;
	bottom: 14px;
	left: 50%;
	transform: translateX(-50%);
	z-index: 12;
	padding: 4px 14px;
	border-radius: 9999px;
	background: rgba(16, 12, 9, 0.46);
	border: 1px solid rgba(253, 230, 138, 0.08);
	font-family: var(--font-mono, 'JetBrains Mono', 'Cascadia Code', Consolas, monospace);
	font-size: 11px;
	letter-spacing: 0.08em;
	color: rgba(244, 226, 200, 0.56);
	white-space: nowrap;
	pointer-events: none;
}

.edition-selector.is-entering .whisper-hint {
	animation: hintFade 600ms cubic-bezier(0.16, 1, 0.3, 1) 480ms both;
}

@keyframes hintFade {
	from {
		opacity: 0;
	}
	to {
		opacity: 1;
	}
}

.launch-veil {
	position: absolute;
	inset: 0;
	z-index: 30;
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: center;
	gap: 14px;
	background: radial-gradient(
		62% 54% at 50% 48%,
		rgba(68, 36, 14, 0.9) 0%,
		rgba(16, 12, 9, 0.97) 72%
	);
	backdrop-filter: blur(18px);
	opacity: 0;
	pointer-events: none;
	transition: opacity 320ms cubic-bezier(0.22, 1, 0.36, 1);
}

.launch-veil.is-open {
	opacity: 1;
	pointer-events: auto;
}

.veil-cookie-wrap {
	position: relative;
	width: 158px;
	height: 158px;
	display: flex;
	align-items: center;
	justify-content: center;
	margin: 2px 0 -4px;
}

.veil-cookie-halo {
	position: absolute;
	inset: 8%;
	border-radius: 9999px;
	background: radial-gradient(
		circle,
		rgba(251, 191, 36, 0.48) 0%,
		rgba(234, 88, 12, 0.16) 54%,
		transparent 76%
	);
	filter: blur(16px);
	opacity: 0;
	transform: scale(0.75);
	transition:
		opacity 420ms cubic-bezier(0.22, 1, 0.36, 1),
		transform 480ms cubic-bezier(0.16, 1, 0.3, 1);
}

.launch-veil.is-open .veil-cookie-halo {
	opacity: 1;
	transform: scale(1.12);
}

.veil-cookie-img {
	position: relative;
	width: 148px;
	height: 148px;
	object-fit: contain;
	filter: drop-shadow(0 22px 26px rgba(0, 0, 0, 0.72))
		drop-shadow(0 0 24px rgba(245, 158, 11, 0.28));
	opacity: 0;
	transform: translate3d(0, 18px, 0) scale(0.82);
	transition:
		opacity 320ms cubic-bezier(0.22, 1, 0.36, 1),
		transform 420ms cubic-bezier(0.34, 1.42, 0.64, 1);
}

.launch-veil.is-open .veil-cookie-img {
	opacity: 1;
	transform: translate3d(0, 0, 0) scale(1);
}

.launch-heading {
	margin: 0;
	font-family: Georgia, 'Palatino Linotype', 'Book Antiqua', serif;
	font-size: clamp(2.6rem, 5vw, 3.8rem);
	font-weight: 700;
	letter-spacing: 0.02em;
	color: #fae8c2;
	text-shadow: 0 8px 28px rgba(0, 0, 0, 0.6);
}

.furnace-bar {
	width: 248px;
	height: 10px;
	padding: 2px;
	border-radius: 4px;
	background: #140f0c;
	border: 1px solid rgba(245, 198, 114, 0.34);
	display: grid;
	grid-template-columns: repeat(12, 1fr);
	gap: 2px;
}

.furnace-cell {
	border-radius: 1px;
	background: rgba(245, 158, 11, 0.14);
	transition:
		background-color 140ms ease,
		box-shadow 140ms ease;
}

.furnace-cell.is-lit {
	background: linear-gradient(180deg, #fde68a 0%, #f59e0b 65%, #d97706 100%);
	box-shadow: 0 0 8px rgba(245, 158, 11, 0.65);
}

.edition-selector.is-reduced .hearth-glow {
	animation: none;
}

@media (max-width: 820px) {
	.stage-root {
		padding: 46px 16px 48px;
	}

	.stage-zoom-wrap {
		gap: 18px;
		max-width: 720px;
	}

	.edition-grid {
		grid-template-columns: minmax(0, 1fr) 16px minmax(0, 1fr);
		gap: 8px;
	}

	.bridge-stem {
		height: 64px;
	}

	.slab-core {
		padding: 12px 12px 14px;
		gap: 8px;
	}

	.cookie-stage {
		width: 162px;
		height: 162px;
	}

	.cookie-img {
		width: 156px;
		height: 156px;
	}

	.brass-plate {
		height: 42px;
		max-width: 192px;
	}

	.plate-title {
		font-size: 19px;
	}

	.edition-caption {
		font-size: 11.5px;
		letter-spacing: 0.015em;
	}

	.whisper-hint {
		font-size: 10px;
		letter-spacing: 0.04em;
	}
}

@media (max-width: 580px) {
	.edition-selector {
		overflow-y: auto;
	}

	.stage-root {
		justify-content: flex-start;
		padding-bottom: 24px;
	}

	.edition-grid {
		grid-template-columns: minmax(0, 1fr);
		max-width: 360px;
		gap: 14px;
	}

	.center-bridge {
		display: none;
	}

	.whisper-hint {
		position: relative;
		bottom: auto;
		left: auto;
		transform: none;
		margin: 16px auto 12px;
		width: max-content;
	}
}

@media (prefers-reduced-motion: reduce) {
	.hearth-glow {
		animation: none !important;
	}

	.edition-selector.is-entering .hearth-bg,
	.edition-selector.is-entering .crest-shell,
	.edition-selector.is-entering .crest-line,
	.edition-selector.is-entering .crest-diamond,
	.edition-selector.is-entering .edition-slab,
	.edition-selector.is-entering .cookie-img,
	.edition-selector.is-entering .edition-caption,
	.edition-selector.is-entering .whisper-hint {
		animation: none !important;
	}
}
</style>
