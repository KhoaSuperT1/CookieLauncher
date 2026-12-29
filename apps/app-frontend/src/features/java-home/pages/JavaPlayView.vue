<script setup lang="ts">
import {
	ArrowLeftRightIcon,
	CheckIcon,
	ChevronDownIcon,
	CompassIcon,
	FolderOpenIcon,
	ImageIcon,
	LibraryIcon,
	LogInIcon,
	PlayIcon,
	PlusIcon,
	SettingsIcon,
	ShirtIcon,
	SpinnerIcon,
	StopCircleIcon,
} from '@modrinth/assets'
import { Avatar, injectNotificationManager } from '@modrinth/ui'
import { useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { RouterLink, useRouter } from 'vue-router'

import CookieLogo from '@/app/shell/CookieLogo.vue'
import javaPanoramaUrl from '@/assets/java/java-panorama.jpg'
import { useAppEvent } from '@/composables/use-app-event'
import { useAppSettings } from '@/composables/use-app-settings.ts'
import { handleSevereError } from '@/composables/use-error.js'
import { injectInstanceCreation } from '@/features/instances/instance-creation-context'
import { injectInstanceLaunchState } from '@/features/instances/launch-state'
import {
	instanceListQueryOptions,
	processKeys,
	processListQueryOptions,
} from '@/features/instances/queries'
import { useHiddenInstances } from '@/features/library/hidden-instances/use-hidden-instances'
import { injectMinecraftAccounts } from '@/features/minecraft-accounts/context'
import { injectSettingsActions } from '@/features/settings/settings-actions'
import { getInstanceIconUrl, kill, run } from '@/helpers/instance'
import { get_available_skins, type Skin } from '@/helpers/skins'
import { globalSyncedOptionsQueryOptions } from '@/helpers/synced-options'
import type { GameInstance } from '@/helpers/types'
import { showInstanceInFolder } from '@/helpers/utils.js'
import {
	getDefaultUser,
	getUsers,
	loginMicrosoft,
	loginOffline,
	type MinecraftCredential,
	setDefaultUser,
} from '@/platform/app-lib/auth/commands'
import { renderSkinHead } from '@/platform/app-lib/skins/commands'

const SELECTED_INSTANCE_KEY = 'cookielauncher.java.selectedInstanceId'
const OFFLINE_USERNAME_PATTERN = /^[A-Za-z0-9_]{3,16}$/
const STEVE_HEAD =
	"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8' shape-rendering='crispEdges'%3E%3Crect width='8' height='8' fill='%2327211C'/%3E%3Crect x='1' y='1' width='6' height='6' fill='%23F59E0B'/%3E%3Crect x='2' y='2' width='1' height='1' fill='%231B1714'/%3E%3Crect x='5' y='2' width='1' height='1' fill='%231B1714'/%3E%3Crect x='3' y='4' width='2' height='1' fill='%23453A30'/%3E%3Crect x='2' y='5' width='1' height='1' fill='%2327211C'/%3E%3Crect x='5' y='5' width='1' height='1' fill='%2327211C'/%3E%3C/svg%3E"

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

const router = useRouter()
const queryClient = useQueryClient()
const appSettings = useAppSettings()
const instanceCreation = injectInstanceCreation()
const instanceLaunchState = injectInstanceLaunchState()
const settingsActions = injectSettingsActions()
const minecraftAccounts = injectMinecraftAccounts()
const { handleError } = injectNotificationManager()
const { hiddenIds: hiddenInstanceIds } = useHiddenInstances()

const instancesQuery = useQuery(instanceListQueryOptions())
const processesQuery = useQuery(processListQueryOptions())
const globalSyncedOptionsQuery = useQuery(globalSyncedOptionsQueryOptions())

const stageRef = ref<HTMLElement | null>(null)
const bgRef = ref<HTMLImageElement | null>(null)
const cloudsRef = ref<HTMLDivElement | null>(null)
const heroRef = ref<HTMLElement | null>(null)
const railRef = ref<HTMLElement | null>(null)
const topPillsRef = ref<HTMLElement | null>(null)
const bridgeRef = ref<HTMLDivElement | null>(null)
const canvasRef = ref<HTMLCanvasElement | null>(null)
const pickerWrapRef = ref<HTMLElement | null>(null)
const accountWrapRef = ref<HTMLElement | null>(null)

const selectorOpen = ref(false)
const accountOpen = ref(false)
const showOfflineForm = ref(false)
const offlineUsername = ref('')
const offlineError = ref('')
const offlineSubmitting = ref(false)
const loginBusy = ref(false)
const revealActive = ref(true)

const selectedInstanceId = ref<string | null>(
	typeof window !== 'undefined' ? window.localStorage.getItem(SELECTED_INSTANCE_KEY) : null,
)

const accounts = ref<MinecraftCredential[]>([])
const defaultUserId = ref<string | undefined>()
const equippedSkin = ref<Skin | null>(null)
const equippedHeadUrl = ref<string | undefined>()

const sortedInstances = computed<GameInstance[]>(() => {
	const list = (instancesQuery.data.value ?? []).filter(
		(inst) => !hiddenInstanceIds.value.has(inst.id),
	)
	list.sort((a, b) => {
		const aPlayed = a.last_played ? new Date(a.last_played).getTime() : 0
		const bPlayed = b.last_played ? new Date(b.last_played).getTime() : 0
		if (bPlayed !== aPlayed) return bPlayed - aPlayed
		const aCreated = a.created ? new Date(a.created).getTime() : 0
		const bCreated = b.created ? new Date(b.created).getTime() : 0
		return bCreated - aCreated
	})
	return list
})

const isLoadingInstances = computed(
	() => instancesQuery.isPending.value && sortedInstances.value.length === 0,
)

const runningProcesses = computed(() => processesQuery.data.value ?? [])
const runningCount = computed(() => runningProcesses.value.length)
const runningInstanceIds = computed(
	() => new Set(runningProcesses.value.map((proc) => proc.instance_id)),
)

const activeInstance = computed<GameInstance | null>(() => {
	const list = sortedInstances.value
	if (list.length === 0) return null
	if (selectedInstanceId.value) {
		const match = list.find((item) => item.id === selectedInstanceId.value)
		if (match) return match
	}
	return list[0]
})

const isActiveRunning = computed(() =>
	Boolean(activeInstance.value && runningInstanceIds.value.has(activeInstance.value.id)),
)
const isActiveStarting = computed(() =>
	Boolean(activeInstance.value && instanceLaunchState.isStarting(activeInstance.value.id)),
)
const isActiveInstalling = computed(() =>
	Boolean(activeInstance.value?.install_stage?.includes('installing')),
)

const selectedAccount = computed(
	() =>
		accounts.value.find((acc) => acc.profile.id === defaultUserId.value) ??
		accounts.value[0] ??
		null,
)

const activeAvatarUrl = computed(() => getAccountAvatarUrl(selectedAccount.value))

const runningStatusLabel = computed(() => {
	if (runningCount.value === 0) return 'No instances running'
	if (runningCount.value === 1) return '1 instance running'
	return `${runningCount.value} instances running`
})

const heroMetaLabel = computed(() => {
	if (isLoadingInstances.value) return 'Loading instances...'
	const inst = activeInstance.value
	if (!inst) return 'No instances yet'
	const loaderLabel = formatLoader(inst.loader)
	const loaderText =
		inst.loader !== 'vanilla' && inst.loader_version
			? `${loaderLabel} ${inst.loader_version}`
			: loaderLabel
	return `${loaderText} · MC ${inst.game_version}`
})

const playButtonLabel = computed(() => {
	if (isLoadingInstances.value) return 'Loading...'
	if (!activeInstance.value) return 'Create Instance'
	if (isActiveRunning.value) return 'Stop'
	if (isActiveStarting.value) return 'Launching...'
	if (isActiveInstalling.value) return 'Installing...'
	return 'Play'
})

const showSkinsLink = computed(() => appSettings.showSkinSelectorInSidebar)
const showScreenshotsLink = computed(() =>
	Boolean(globalSyncedOptionsQuery.data.value?.screenshots),
)

watch(selectedInstanceId, (id) => {
	if (typeof window === 'undefined') return
	if (id) {
		window.localStorage.setItem(SELECTED_INSTANCE_KEY, id)
	} else {
		window.localStorage.removeItem(SELECTED_INSTANCE_KEY)
	}
})

function formatLoader(loader: string): string {
	if (!loader) return 'Vanilla'
	const lower = loader.toLowerCase()
	if (lower === 'neoforge') return 'NeoForge'
	return lower.charAt(0).toUpperCase() + lower.slice(1)
}

function getAccountAvatarUrl(account: MinecraftCredential | null): string {
	if (!account) return STEVE_HEAD
	if (
		account.profile.id === selectedAccount.value?.profile?.id &&
		equippedSkin.value?.texture_key &&
		equippedHeadUrl.value
	) {
		return equippedHeadUrl.value
	}
	if (account.is_offline) return STEVE_HEAD
	return `https://mc-heads.net/avatar/${account.profile.id}/128`
}

let headRequest = 0
let skinRequest = 0

async function updateHeadUrl(skin: Skin | null) {
	const request = ++headRequest
	equippedHeadUrl.value = undefined
	if (!skin) return
	const url = await renderSkinHead(skin)
	if (request === headRequest) equippedHeadUrl.value = url
}

async function refreshAccounts() {
	const [def, list] = await Promise.all([
		getDefaultUser().catch(() => undefined),
		getUsers().catch(() => []),
	])
	defaultUserId.value = def
	accounts.value = Array.isArray(list)
		? [...list].sort((a, b) => (a.profile?.name ?? '').localeCompare(b.profile?.name ?? ''))
		: []
}

async function refreshEquippedSkin() {
	const request = ++skinRequest
	if (!selectedAccount.value) {
		equippedSkin.value = null
		void updateHeadUrl(null)
		return
	}
	try {
		const skins = await get_available_skins()
		if (request !== skinRequest) return
		equippedSkin.value = skins.find((skin) => skin.is_equipped) ?? null
		await updateHeadUrl(equippedSkin.value)
	} catch {
		if (request !== skinRequest) return
		equippedSkin.value = null
		void updateHeadUrl(null)
	}
}

async function refreshAccountState() {
	await refreshAccounts()
	await refreshEquippedSkin()
}

async function selectAccount(account: MinecraftCredential) {
	defaultUserId.value = account.profile.id
	accountOpen.value = false
	await setDefaultUser(account.profile.id).catch(handleError)
	await refreshAccountState()
	await minecraftAccounts.value?.refreshValues()
}

async function signInMicrosoft() {
	if (loginBusy.value) return
	loginBusy.value = true
	try {
		const loggedIn = await loginMicrosoft().catch(handleSevereError)
		if (loggedIn) {
			await selectAccount(loggedIn)
		}
	} finally {
		loginBusy.value = false
	}
}

async function submitOfflineProfile() {
	const trimmed = offlineUsername.value.trim()
	if (!OFFLINE_USERNAME_PATTERN.test(trimmed)) {
		offlineError.value = 'Use 3-16 letters, numbers, or underscores.'
		return
	}
	offlineError.value = ''
	offlineSubmitting.value = true
	try {
		const created = await loginOffline(trimmed)
		offlineUsername.value = ''
		showOfflineForm.value = false
		await selectAccount(created)
	} catch (err) {
		offlineError.value = err instanceof Error ? err.message : String(err)
	} finally {
		offlineSubmitting.value = false
	}
}

function togglePicker() {
	if (sortedInstances.value.length === 0) {
		instanceCreation.showCreationModal()
		return
	}
	selectorOpen.value = !selectorOpen.value
	if (selectorOpen.value) {
		accountOpen.value = false
	}
}

function toggleAccountMenu() {
	accountOpen.value = !accountOpen.value
	if (accountOpen.value) {
		selectorOpen.value = false
		showOfflineForm.value = false
		offlineError.value = ''
	}
}

function chooseInstance(inst: GameInstance) {
	selectedInstanceId.value = inst.id
	selectorOpen.value = false
}

function openCreateInstanceModal() {
	selectorOpen.value = false
	instanceCreation.showCreationModal()
}

async function handlePrimaryAction() {
	const inst = activeInstance.value
	if (!inst) {
		instanceCreation.showCreationModal()
		return
	}
	if (isActiveRunning.value) {
		await kill(inst.id).catch(handleError)
		await queryClient.invalidateQueries({ queryKey: processKeys.list() })
		return
	}
	if (inst.launch_blocked || isActiveStarting.value || isActiveInstalling.value) return
	burstFromBridge(28)
	await instanceLaunchState.run(inst.id, async () => {
		await run(inst.id).catch((err) => handleSevereError(err, { instanceId: inst.id }))
		await queryClient.invalidateQueries({ queryKey: processKeys.list() })
	})
}

async function openInstancePage() {
	if (!activeInstance.value) {
		settingsActions.openSettings()
		return
	}
	await router.push(`/instance/${encodeURIComponent(activeInstance.value.id)}`)
}

async function openActiveFolder() {
	if (!activeInstance.value) return
	await showInstanceInFolder(activeInstance.value.id).catch(handleError)
}

function onDocumentClick(e: MouseEvent) {
	const target = e.target as Node | null
	if (
		selectorOpen.value &&
		pickerWrapRef.value &&
		target &&
		!pickerWrapRef.value.contains(target)
	) {
		selectorOpen.value = false
	}
	if (
		accountOpen.value &&
		accountWrapRef.value &&
		target &&
		!accountWrapRef.value.contains(target)
	) {
		accountOpen.value = false
	}
}

function onDocumentKeyDown(e: KeyboardEvent) {
	if (e.key === 'Escape') {
		selectorOpen.value = false
		accountOpen.value = false
	}
}

useAppEvent('process', (e: { event?: string } | null | undefined) => {
	void queryClient.invalidateQueries({ queryKey: processKeys.list() })
	if (e?.event === 'launched') {
		void refreshAccountState()
	}
})

let revealRafId: number | null = null
let rafId: number | null = null
let resizeObserver: ResizeObserver | null = null
let hibernationObserver: MutationObserver | null = null
let canvasCtx: CanvasRenderingContext2D | null = null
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
const heroX = makeSpring(0)
const heroY = makeSpring(0)

const FIREFLY_COUNT = 34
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
	p.vy = -(13 + Math.random() * 26)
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
	if (isPageHidden || isHibernated) return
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
	if (isPageHidden || isHibernated) return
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

function resizeCanvas() {
	const stage = stageRef.value
	const canvas = canvasRef.value
	if (!stage || !canvas) return
	const rect = stage.getBoundingClientRect()
	const dpr = 1
	stageWidth = Math.max(1, rect.width)
	stageHeight = Math.max(1, rect.height)
	canvas.width = Math.floor(stageWidth * dpr)
	canvas.height = Math.floor(stageHeight * dpr)
	if (canvasCtx) {
		canvasCtx.setTransform(dpr, 0, 0, dpr, 0, 0)
	}
}

function onPointerMove(e: PointerEvent) {
	const rect = stageRef.value?.getBoundingClientRect()
	if (!rect) return
	ptr.tx = ((e.clientX - rect.left) / Math.max(1, rect.width)) * 2 - 1
	ptr.ty = ((e.clientY - rect.top) / Math.max(1, rect.height)) * 2 - 1
}

function animate(now: number) {
	if (isUnmounted || isPageHidden || isHibernated) {
		rafId = null
		return
	}
	const rawDt = now - lastT
	lastT = now
	const dt = Math.min(0.036, Math.max(0.001, rawDt * 0.001))
	const t = now * 0.001

	ptr.x += (ptr.tx - ptr.x) * (1 - Math.exp(-4.5 * dt))
	ptr.y += (ptr.ty - ptr.y) * (1 - Math.exp(-4.5 * dt))

	const vBgX = stepSpring(bgX, -ptr.x * 16, 130, 20, dt)
	const vBgY = stepSpring(bgY, -ptr.y * 10, 130, 20, dt)
	const vCloudX = stepSpring(cloudX, -ptr.x * 26, 110, 19, dt)
	const vCloudY = stepSpring(cloudY, -ptr.y * 14, 110, 19, dt)
	const vHeroX = stepSpring(heroX, ptr.x * 9, 150, 20, dt)
	const vHeroY = stepSpring(heroY, ptr.y * 5, 150, 20, dt)

	if (bgRef.value) {
		bgRef.value.style.transform = `translate3d(${vBgX.toFixed(2)}px, ${vBgY.toFixed(2)}px, 0) scale(1.045)`
	}
	if (cloudsRef.value) {
		cloudsRef.value.style.transform = `translate3d(${vCloudX.toFixed(2)}px, ${vCloudY.toFixed(2)}px, 0)`
	}
	if (heroRef.value && !revealActive.value) {
		heroRef.value.style.transform = `translate3d(calc(-50% + ${vHeroX.toFixed(2)}px), ${vHeroY.toFixed(2)}px, 0)`
	}

	if (canvasCtx) {
		canvasCtx.clearRect(0, 0, stageWidth, stageHeight)
		for (let i = 0; i < fireflies.length; i += 1) {
			const p = fireflies[i]
			p.x += (p.vx + Math.sin(t * 0.9 + p.phase) * 9) * dt
			p.y += p.vy * dt
			if (p.y < -14 || p.x < -20 || p.x > stageWidth + 20) {
				seedFirefly(p, false)
			}
			const fade = Math.max(0, Math.min(1, p.y / (stageHeight * 0.55)))
			const flicker = 0.72 + Math.sin(t * 3 + p.phase) * 0.28
			canvasCtx.globalAlpha = p.alpha * fade * flicker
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
			sp.vy -= 22 * dt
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

function syncLoopState() {
	const shouldRun = !isUnmounted && !isPageHidden && !isHibernated && !revealActive.value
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
	syncLoopState()
}

function easeOutCubic(t: number): number {
	return 1 - Math.pow(1 - t, 3)
}

function clamp01(v: number): number {
	return v < 0 ? 0 : v > 1 ? 1 : v
}

function runStaggerReveal() {
	const totalMs = 660
	const startTime = performance.now()
	const heroEl = heroRef.value
	const railEl = railRef.value
	const topEl = topPillsRef.value
	const bridgeEl = bridgeRef.value

	const step = (now: number) => {
		if (isUnmounted) {
			revealRafId = null
			return
		}
		const elapsed = Math.max(0, now - startTime)
		const hP = easeOutCubic(clamp01((elapsed - 50) / 380))
		const rP = easeOutCubic(clamp01((elapsed - 130) / 380))
		const tP = easeOutCubic(clamp01((elapsed - 190) / 360))
		const bP = easeOutCubic(clamp01((elapsed - 240) / 400))

		if (heroEl) {
			heroEl.style.opacity = hP.toFixed(3)
			heroEl.style.transform = `translate3d(-50%, ${(18 * (1 - hP)).toFixed(2)}px, 0)`
		}
		if (railEl) {
			railEl.style.opacity = rP.toFixed(3)
			railEl.style.transform = `translate3d(${(-28 * (1 - rP)).toFixed(2)}px, -50%, 0)`
		}
		if (topEl) {
			topEl.style.opacity = tP.toFixed(3)
			topEl.style.transform = `translate3d(0, ${(-14 * (1 - tP)).toFixed(2)}px, 0)`
		}
		if (bridgeEl) {
			bridgeEl.style.opacity = bP.toFixed(3)
			bridgeEl.style.transform = `translate3d(-50%, ${(34 * (1 - bP)).toFixed(2)}px, 0) scale(${(0.96 + 0.04 * bP).toFixed(4)})`
		}

		if (elapsed < totalMs) {
			revealRafId = window.requestAnimationFrame(step)
			return
		}
		revealRafId = null
		revealActive.value = false
		for (const el of [heroEl, railEl, topEl, bridgeEl]) {
			if (el) {
				el.style.opacity = ''
				el.style.transform = ''
			}
		}
		syncLoopState()
	}

	revealRafId = window.requestAnimationFrame(step)
}

onMounted(() => {
	isPageHidden = document.hidden
	isHibernated = document.documentElement.classList.contains('game-running-hibernated')
	runStaggerReveal()

	if (canvasRef.value) {
		canvasCtx = canvasRef.value.getContext('2d')
	}
	resizeCanvas()
	if (stageRef.value && typeof ResizeObserver !== 'undefined') {
		resizeObserver = new ResizeObserver(resizeCanvas)
		resizeObserver.observe(stageRef.value)
	}

	hibernationObserver = new MutationObserver(() => {
		isHibernated = document.documentElement.classList.contains('game-running-hibernated')
		syncLoopState()
	})
	hibernationObserver.observe(document.documentElement, {
		attributes: true,
		attributeFilter: ['class'],
	})

	document.addEventListener('visibilitychange', onVisibilityChange)
	document.addEventListener('click', onDocumentClick)
	document.addEventListener('keydown', onDocumentKeyDown)
	stageRef.value?.addEventListener('pointermove', onPointerMove)

	void refreshAccountState()
})

onUnmounted(() => {
	isUnmounted = true
	headRequest += 1
	skinRequest += 1
	if (revealRafId !== null) {
		window.cancelAnimationFrame(revealRafId)
		revealRafId = null
	}
	if (rafId !== null) {
		window.cancelAnimationFrame(rafId)
		rafId = null
	}
	resizeObserver?.disconnect()
	resizeObserver = null
	hibernationObserver?.disconnect()
	hibernationObserver = null
	document.removeEventListener('visibilitychange', onVisibilityChange)
	document.removeEventListener('click', onDocumentClick)
	document.removeEventListener('keydown', onDocumentKeyDown)
	stageRef.value?.removeEventListener('pointermove', onPointerMove)
})
</script>

<template>
	<main ref="stageRef" class="java-play-stage" :class="{ 'is-pre-reveal': revealActive }">
		<div class="pano-backdrop" aria-hidden="true">
			<img ref="bgRef" class="pano-img" :src="javaPanoramaUrl" alt="" draggable="false" />
			<div ref="cloudsRef" class="pano-clouds">
				<span class="mc-cloud c1"></span>
				<span class="mc-cloud c2"></span>
				<span class="mc-cloud c3"></span>
			</div>
			<div class="pano-scrim"></div>
		</div>

		<canvas ref="canvasRef" class="embers-canvas" aria-hidden="true"></canvas>

		<nav ref="railRef" class="java-pill-rail" aria-label="Java Edition navigation">
			<RouterLink
				v-tooltip.right="'Minecraft: Java Edition'"
				to="/java"
				class="rail-brand"
				aria-label="Java Home"
			>
				<CookieLogo compact :size="28" />
			</RouterLink>
			<span class="rail-sep" aria-hidden="true"></span>
			<RouterLink v-tooltip.right="'Play'" to="/java" class="rail-btn is-active" aria-label="Play">
				<PlayIcon class="rail-icon" />
			</RouterLink>
			<RouterLink
				v-tooltip.right="'Library'"
				to="/java/library"
				class="rail-btn"
				aria-label="Library"
			>
				<LibraryIcon class="rail-icon" />
			</RouterLink>
			<RouterLink
				v-tooltip.right="'Discover'"
				to="/browse/modpack"
				class="rail-btn"
				aria-label="Discover"
			>
				<CompassIcon class="rail-icon" />
			</RouterLink>
			<RouterLink
				v-if="showSkinsLink"
				v-tooltip.right="'Skins'"
				to="/skins"
				class="rail-btn"
				aria-label="Skins"
			>
				<ShirtIcon class="rail-icon" />
			</RouterLink>
			<RouterLink
				v-if="showScreenshotsLink"
				v-tooltip.right="'Screenshots'"
				to="/screenshots"
				class="rail-btn"
				aria-label="Screenshots"
			>
				<ImageIcon class="rail-icon" />
			</RouterLink>
			<button
				v-tooltip.right="'Create instance'"
				type="button"
				class="rail-btn"
				aria-label="Create instance"
				@click="instanceCreation.showCreationModal()"
			>
				<PlusIcon class="rail-icon" />
			</button>
			<span class="rail-sep" aria-hidden="true"></span>
			<button
				v-tooltip.right="'Settings'"
				type="button"
				class="rail-btn"
				aria-label="Settings"
				@click="settingsActions.openSettings()"
			>
				<SettingsIcon class="rail-icon" />
			</button>
			<RouterLink
				v-tooltip.right="'Switch edition'"
				to="/?switch=1"
				class="rail-btn"
				aria-label="Switch edition"
			>
				<ArrowLeftRightIcon class="rail-icon" />
			</RouterLink>
		</nav>

		<div ref="topPillsRef" class="top-right-pills">
			<div class="running-pill">
				<span class="running-dot" :class="{ 'is-active': runningCount > 0 }"></span>
				<span>{{ runningStatusLabel }}</span>
			</div>

			<div ref="accountWrapRef" class="account-wrap">
				<button type="button" class="account-pill" @click="toggleAccountMenu">
					<Avatar :src="activeAvatarUrl" size="26px" circle />
					<span class="account-name">{{
						selectedAccount ? selectedAccount.profile.name : 'Sign in'
					}}</span>
					<span v-if="selectedAccount" class="account-badge">
						{{ selectedAccount.is_offline ? 'Offline' : 'Microsoft' }}
					</span>
					<ChevronDownIcon
						class="pill-chevron"
						:class="{ 'is-open': accountOpen }"
						aria-hidden="true"
					/>
				</button>

				<div v-if="accountOpen" class="account-popover">
					<div class="popover-heading">Minecraft Accounts</div>
					<button
						v-for="acc in accounts"
						:key="acc.profile.id"
						type="button"
						class="account-opt"
						:class="{ 'is-selected': selectedAccount?.profile.id === acc.profile.id }"
						@click="selectAccount(acc)"
					>
						<Avatar :src="getAccountAvatarUrl(acc)" size="28px" circle />
						<span class="account-opt-meta">
							<span class="account-opt-name">{{ acc.profile.name }}</span>
							<span class="account-opt-sub">
								{{ acc.is_offline ? 'Offline Profile' : 'Microsoft Account' }}
							</span>
						</span>
						<CheckIcon
							v-if="selectedAccount?.profile.id === acc.profile.id"
							class="opt-check"
							aria-hidden="true"
						/>
					</button>

					<div class="popover-divider"></div>
					<button
						type="button"
						class="account-action-btn"
						:disabled="loginBusy"
						@click="signInMicrosoft"
					>
						<SpinnerIcon v-if="loginBusy" class="btn-icon is-spin" />
						<LogInIcon v-else class="btn-icon" />
						<span>Add Microsoft account</span>
					</button>
					<button
						v-if="!showOfflineForm"
						type="button"
						class="account-action-btn"
						@click="showOfflineForm = true"
					>
						<PlusIcon class="btn-icon" />
						<span>Add offline profile</span>
					</button>

					<form v-else class="offline-form" @submit.prevent="submitOfflineProfile">
						<input
							v-model="offlineUsername"
							type="text"
							maxlength="16"
							autocomplete="off"
							spellcheck="false"
							placeholder="Username (3-16 chars)"
							class="offline-input"
						/>
						<p v-if="offlineError" class="offline-error">{{ offlineError }}</p>
						<div class="offline-actions">
							<button type="button" class="offline-cancel" @click="showOfflineForm = false">
								Cancel
							</button>
							<button type="submit" class="offline-submit" :disabled="offlineSubmitting">
								Create
							</button>
						</div>
					</form>
				</div>
			</div>
		</div>

		<section ref="heroRef" class="hero-lockup">
			<h1 class="hero-wordmark">MINECRAFT</h1>
			<div class="hero-rule" aria-hidden="true">
				<span class="rule-line"></span>
				<span class="rule-gem"></span>
				<span class="rule-line right"></span>
			</div>
			<div class="hero-edition">JAVA EDITION</div>
			<div class="hero-meta-pill">
				<span class="hero-meta-dot" :class="{ 'is-empty': !activeInstance }"></span>
				<span>{{ heroMetaLabel }}</span>
			</div>
		</section>

		<div ref="bridgeRef" class="launch-bridge">
			<span class="rivet tl" aria-hidden="true"></span>
			<span class="rivet tr" aria-hidden="true"></span>
			<span class="rivet bl" aria-hidden="true"></span>
			<span class="rivet br" aria-hidden="true"></span>

			<div ref="pickerWrapRef" class="picker-wrap">
				<button
					type="button"
					class="instance-picker"
					:disabled="isLoadingInstances"
					@click="togglePicker"
				>
					<template v-if="isLoadingInstances">
						<span class="inst-empty-icon">
							<SpinnerIcon class="btn-icon is-spin" />
						</span>
						<span class="inst-text">
							<span class="inst-name">Loading instances...</span>
							<span class="inst-sub">Syncing Java library</span>
						</span>
					</template>
					<template v-else-if="activeInstance">
						<Avatar
							:key="activeInstance.id"
							:src="getInstanceIconUrl(activeInstance.icon_path)"
							:tint-by="activeInstance.id"
							size="38px"
							pad-transparent-corners
							class="inst-avatar"
						/>
						<span class="inst-text">
							<span class="inst-name">{{ activeInstance.name }}</span>
							<span class="inst-sub">
								{{ formatLoader(activeInstance.loader) }} · {{ activeInstance.game_version }}
							</span>
						</span>
					</template>
					<template v-else>
						<span class="inst-empty-icon">
							<PlusIcon class="btn-icon" />
						</span>
						<span class="inst-text">
							<span class="inst-name">Create an instance</span>
							<span class="inst-sub">No Java instances yet</span>
						</span>
					</template>
					<ChevronDownIcon
						v-if="!isLoadingInstances"
						class="pill-chevron"
						:class="{ 'is-open': selectorOpen }"
						aria-hidden="true"
					/>
				</button>

				<div v-if="selectorOpen" class="instance-popover">
					<div class="popover-heading">Java Instances</div>
					<div class="instance-list">
						<button
							v-for="inst in sortedInstances"
							:key="inst.id"
							type="button"
							class="instance-opt"
							:class="{ 'is-selected': activeInstance?.id === inst.id }"
							@click="chooseInstance(inst)"
						>
							<Avatar
								:src="getInstanceIconUrl(inst.icon_path)"
								:tint-by="inst.id"
								size="36px"
								pad-transparent-corners
								class="inst-avatar"
							/>
							<span class="inst-text">
								<span class="inst-name">{{ inst.name }}</span>
								<span class="inst-sub">
									{{ formatLoader(inst.loader) }} · {{ inst.game_version }}
								</span>
							</span>
							<span v-if="runningInstanceIds.has(inst.id)" class="inst-running-chip">
								Running
							</span>
							<CheckIcon
								v-else-if="activeInstance?.id === inst.id"
								class="opt-check"
								aria-hidden="true"
							/>
						</button>
					</div>
					<div class="popover-divider"></div>
					<button type="button" class="account-action-btn" @click="openCreateInstanceModal">
						<PlusIcon class="btn-icon" />
						<span>Create new instance</span>
					</button>
				</div>
			</div>

			<button
				type="button"
				class="java-play-btn"
				:class="{ 'is-running': isActiveRunning }"
				:disabled="
					isLoadingInstances ||
					Boolean(
						activeInstance &&
						(isActiveStarting || isActiveInstalling || activeInstance.launch_blocked),
					)
				"
				@click="handlePrimaryAction"
			>
				<StopCircleIcon v-if="isActiveRunning" class="play-icon" />
				<SpinnerIcon
					v-else-if="isLoadingInstances || isActiveStarting || isActiveInstalling"
					class="play-icon is-spin"
				/>
				<PlusIcon v-else-if="!activeInstance" class="play-icon" />
				<PlayIcon v-else class="play-icon" />
				<span>{{ playButtonLabel }}</span>
			</button>

			<div class="bridge-actions">
				<RouterLink to="/java/library" class="bridge-sec-btn">
					<LibraryIcon class="btn-icon" />
					<span>Library</span>
				</RouterLink>
				<button
					type="button"
					class="bridge-icon-btn"
					:title="activeInstance ? 'Instance settings' : 'Settings'"
					@click="openInstancePage"
				>
					<SettingsIcon class="btn-icon" />
				</button>
				<button
					type="button"
					class="bridge-icon-btn"
					title="Open folder"
					:disabled="!activeInstance"
					@click="openActiveFolder"
				>
					<FolderOpenIcon class="btn-icon" />
				</button>
			</div>

			<span class="bridge-strip" aria-hidden="true"></span>
		</div>
	</main>
</template>

<style scoped>
.java-play-stage {
	position: relative;
	width: 100%;
	height: 100%;
	overflow: hidden;
	background: #0f0c09;
	color: #f7efe5;
	font-family: var(--font-standard, 'IBM Plex Sans', 'Segoe UI', system-ui, sans-serif);
	user-select: none;
}

.pano-backdrop {
	position: absolute;
	inset: 0;
	overflow: hidden;
	pointer-events: none;
	z-index: 0;
}

.pano-img {
	position: absolute;
	inset: -3%;
	width: 106%;
	height: 106%;
	object-fit: cover;
	object-position: center 44%;
	transform: scale(1.045);
	will-change: transform;
}

.pano-clouds {
	position: absolute;
	inset: 0;
	pointer-events: none;
	will-change: transform;
}

.mc-cloud {
	position: absolute;
	height: 14px;
	background: rgba(255, 240, 214, 0.08);
	border: 1px solid rgba(255, 232, 190, 0.08);
	border-radius: 2px;
}

.mc-cloud.c1 {
	top: 16%;
	left: 14%;
	width: 120px;
}

.mc-cloud.c2 {
	top: 21%;
	right: 16%;
	width: 160px;
}

.mc-cloud.c3 {
	top: 12%;
	left: 42%;
	width: 92px;
}

.pano-scrim {
	position: absolute;
	inset: 0;
	background:
		linear-gradient(
			180deg,
			rgba(11, 8, 6, 0.72) 0%,
			rgba(11, 8, 6, 0.14) 34%,
			rgba(11, 8, 6, 0.08) 64%,
			rgba(10, 7, 5, 0.84) 100%
		),
		radial-gradient(66% 58% at 50% 42%, rgba(245, 158, 11, 0) 0%, rgba(10, 7, 5, 0.44) 100%);
}

.embers-canvas {
	position: absolute;
	inset: 0;
	z-index: 6;
	width: 100%;
	height: 100%;
	pointer-events: none;
}

.java-pill-rail {
	position: absolute;
	left: 18px;
	top: 50%;
	transform: translateY(-50%);
	width: 56px;
	padding: 12px 0;
	border-radius: 28px;
	background: rgba(20, 15, 11, 0.74);
	border: 1px solid rgba(252, 206, 118, 0.24);
	backdrop-filter: blur(18px);
	box-shadow:
		0 20px 50px rgba(0, 0, 0, 0.62),
		inset 0 0 0 1px rgba(255, 255, 255, 0.04);
	display: flex;
	flex-direction: column;
	align-items: center;
	gap: 8px;
	z-index: 20;
}

.rail-brand {
	width: 40px;
	height: 40px;
	border-radius: 999px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	transition: transform 180ms ease;
}

.rail-brand:hover {
	transform: scale(1.06);
}

.rail-btn {
	width: 40px;
	height: 40px;
	border-radius: 999px;
	border: 1px solid transparent;
	background: transparent;
	color: #cbbba6;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
	transition:
		background-color 180ms ease,
		color 180ms ease,
		border-color 180ms ease,
		transform 160ms ease;
}

.rail-btn:hover {
	background: rgba(245, 158, 11, 0.14);
	color: #fef3c7;
	transform: scale(1.04);
}

.rail-btn.is-active {
	background: rgba(245, 158, 11, 0.2);
	border-color: rgba(251, 191, 36, 0.72);
	color: #fcd34d;
	box-shadow: 0 0 16px rgba(245, 158, 11, 0.28);
}

.rail-icon {
	width: 18px;
	height: 18px;
}

.rail-sep {
	width: 24px;
	height: 1px;
	background: rgba(255, 224, 170, 0.14);
	margin: 3px 0;
}

.top-right-pills {
	position: absolute;
	top: 18px;
	right: 22px;
	display: flex;
	align-items: center;
	gap: 10px;
	z-index: 26;
}

.running-pill {
	height: 36px;
	padding: 0 14px;
	border-radius: 999px;
	background: rgba(22, 16, 12, 0.8);
	border: 1px solid rgba(255, 220, 170, 0.18);
	backdrop-filter: blur(14px);
	color: #ded2c4;
	font-size: 12px;
	font-weight: 600;
	display: inline-flex;
	align-items: center;
	gap: 8px;
	white-space: nowrap;
}

.running-dot {
	width: 7px;
	height: 7px;
	border-radius: 999px;
	background: #8a7f74;
}

.running-dot.is-active {
	background: #34d399;
	box-shadow: 0 0 8px rgba(52, 211, 153, 0.8);
}

.account-wrap {
	position: relative;
}

.account-pill {
	height: 36px;
	padding: 0 12px 0 6px;
	border-radius: 999px;
	background: rgba(22, 16, 12, 0.82);
	border: 1px solid rgba(252, 206, 118, 0.28);
	backdrop-filter: blur(14px);
	color: #f6efe6;
	font-size: 13px;
	font-weight: 600;
	display: inline-flex;
	align-items: center;
	gap: 8px;
	cursor: pointer;
	transition:
		border-color 180ms ease,
		background-color 180ms ease;
}

.account-pill:hover {
	border-color: rgba(251, 191, 36, 0.68);
	background: rgba(34, 25, 18, 0.92);
}

.account-name {
	max-width: 140px;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.account-badge {
	padding: 2px 8px;
	border-radius: 999px;
	background: rgba(245, 158, 11, 0.18);
	border: 1px solid rgba(245, 158, 11, 0.36);
	color: #fcd34d;
	font-size: 11px;
	font-weight: 600;
}

.pill-chevron {
	width: 15px;
	height: 15px;
	color: #c8b8a4;
	flex-shrink: 0;
	transition: transform 180ms ease;
}

.pill-chevron.is-open {
	transform: rotate(180deg);
}

.account-popover {
	position: absolute;
	top: 44px;
	right: 0;
	width: 268px;
	padding: 10px;
	border-radius: 16px;
	background: rgba(21, 16, 12, 0.96);
	border: 1px solid rgba(245, 182, 76, 0.34);
	backdrop-filter: blur(18px);
	box-shadow: 0 24px 60px rgba(0, 0, 0, 0.78);
	display: flex;
	flex-direction: column;
	gap: 5px;
	z-index: 40;
}

.popover-heading {
	padding: 4px 8px 6px;
	font-size: 11px;
	font-weight: 700;
	color: #b7a592;
	letter-spacing: 0.04em;
	text-transform: uppercase;
}

.popover-divider {
	height: 1px;
	background: rgba(255, 224, 170, 0.12);
	margin: 4px 2px;
}

.account-opt {
	width: 100%;
	padding: 8px 9px;
	border-radius: 10px;
	border: 1px solid transparent;
	background: transparent;
	color: inherit;
	display: flex;
	align-items: center;
	gap: 10px;
	text-align: left;
	cursor: pointer;
	transition: background-color 160ms ease;
}

.account-opt:hover {
	background: rgba(245, 158, 11, 0.1);
}

.account-opt.is-selected {
	background: rgba(245, 158, 11, 0.16);
	border-color: rgba(251, 191, 36, 0.42);
}

.account-opt-meta {
	flex: 1;
	min-width: 0;
	display: flex;
	flex-direction: column;
}

.account-opt-name {
	font-size: 13px;
	font-weight: 600;
	color: #f8f1e7;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.account-opt-sub {
	font-size: 11px;
	color: #b7a796;
}

.opt-check {
	width: 15px;
	height: 15px;
	color: #fbbf24;
	flex-shrink: 0;
}

.account-action-btn {
	width: 100%;
	height: 36px;
	padding: 0 10px;
	border-radius: 10px;
	border: 1px solid transparent;
	background: transparent;
	color: #efe2d1;
	font-size: 13px;
	font-weight: 600;
	display: flex;
	align-items: center;
	gap: 8px;
	cursor: pointer;
	transition:
		background-color 160ms ease,
		color 160ms ease;
}

.account-action-btn:hover:not(:disabled) {
	background: rgba(245, 158, 11, 0.14);
	color: #fde68a;
}

.account-action-btn:disabled {
	opacity: 0.5;
	cursor: not-allowed;
}

.offline-form {
	display: flex;
	flex-direction: column;
	gap: 8px;
	padding: 4px 2px 2px;
}

.offline-input {
	width: 100%;
	min-height: 34px;
	padding: 0 10px;
	border-radius: 9px;
	border: 1px solid rgba(255, 224, 170, 0.22);
	background: rgba(14, 10, 8, 0.9);
	color: #f8f1e7;
	font-size: 13px;
	outline: none;
}

.offline-input:focus {
	border-color: #f59e0b;
}

.offline-error {
	margin: 0;
	font-size: 12px;
	color: #fca5a5;
}

.offline-actions {
	display: flex;
	justify-content: flex-end;
	gap: 6px;
}

.offline-cancel,
.offline-submit {
	height: 30px;
	padding: 0 12px;
	border-radius: 8px;
	border: none;
	font-size: 12px;
	font-weight: 600;
	cursor: pointer;
}

.offline-cancel {
	background: transparent;
	color: #cbbba6;
}

.offline-submit {
	background: #f59e0b;
	color: #16110d;
}

.hero-lockup {
	position: absolute;
	top: clamp(72px, 12vh, 118px);
	left: 50%;
	transform: translate3d(-50%, 0, 0);
	z-index: 12;
	display: flex;
	flex-direction: column;
	align-items: center;
	text-align: center;
	pointer-events: none;
	will-change: transform;
}

.hero-wordmark {
	margin: 0;
	font-size: clamp(42px, 5vw, 60px);
	font-weight: 900;
	letter-spacing: 0.16em;
	text-indent: 0.16em;
	line-height: 1;
	color: #fffaf2;
	text-shadow:
		0 10px 30px rgba(0, 0, 0, 0.72),
		0 2px 0 rgba(70, 44, 14, 0.55);
}

.hero-rule {
	display: flex;
	align-items: center;
	gap: 14px;
	width: 248px;
	margin-top: 10px;
}

.rule-line {
	flex: 1;
	height: 1px;
	background: linear-gradient(90deg, transparent 0%, rgba(245, 182, 76, 0.8) 100%);
}

.rule-line.right {
	background: linear-gradient(90deg, rgba(245, 182, 76, 0.8) 0%, transparent 100%);
}

.rule-gem {
	width: 8px;
	height: 8px;
	background: linear-gradient(135deg, #fde68a 0%, #f59e0b 55%, #b45309 100%);
	transform: rotate(45deg);
	box-shadow: 0 0 12px rgba(245, 158, 11, 0.78);
}

.hero-edition {
	margin-top: 8px;
	font-size: 14px;
	font-weight: 800;
	letter-spacing: 0.34em;
	text-indent: 0.34em;
	color: #fbbf24;
	text-shadow: 0 2px 12px rgba(0, 0, 0, 0.85);
}

.hero-meta-pill {
	margin-top: 14px;
	padding: 6px 15px;
	border-radius: 999px;
	background: rgba(18, 13, 10, 0.72);
	border: 1px solid rgba(255, 224, 170, 0.22);
	backdrop-filter: blur(12px);
	color: #f0e4d4;
	font-size: 12px;
	font-weight: 600;
	display: inline-flex;
	align-items: center;
	gap: 8px;
}

.hero-meta-dot {
	width: 7px;
	height: 7px;
	border-radius: 999px;
	background: #f59e0b;
	box-shadow: 0 0 8px rgba(245, 158, 11, 0.85);
}

.hero-meta-dot.is-empty {
	background: #8a7f74;
	box-shadow: none;
}

.launch-bridge {
	position: absolute;
	bottom: 28px;
	left: 50%;
	transform: translateX(-50%);
	width: min(836px, calc(100% - 148px));
	height: 82px;
	padding: 0 22px;
	border-radius: 20px;
	background: linear-gradient(180deg, rgba(24, 18, 13, 0.84) 0%, rgba(14, 10, 8, 0.92) 100%);
	border: 1.5px solid rgba(235, 179, 86, 0.44);
	backdrop-filter: blur(18px);
	box-shadow:
		0 24px 60px rgba(0, 0, 0, 0.74),
		inset 0 0 0 1px rgba(255, 224, 170, 0.08),
		0 0 36px rgba(245, 158, 11, 0.14);
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 16px;
	z-index: 25;
}

.rivet {
	position: absolute;
	width: 6px;
	height: 6px;
	border-radius: 999px;
	background: radial-gradient(circle at 35% 32%, #fff0bf 0%, #d49635 55%, #5c3b10 100%);
	box-shadow:
		0 1px 2px rgba(0, 0, 0, 0.78),
		0 0 0 1px rgba(0, 0, 0, 0.45);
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

.bridge-strip {
	position: absolute;
	left: 56px;
	right: 56px;
	bottom: 0;
	height: 3px;
	border-radius: 999px 999px 0 0;
	background: linear-gradient(90deg, transparent 0%, #f59e0b 50%, transparent 100%);
	box-shadow: 0 -2px 14px rgba(245, 158, 11, 0.72);
	pointer-events: none;
}

.picker-wrap {
	position: relative;
	flex: 1 1 220px;
	min-width: 170px;
	max-width: 286px;
}

.instance-picker {
	width: 100%;
	height: 54px;
	padding: 0 13px 0 9px;
	border-radius: 13px;
	background: rgba(34, 26, 20, 0.84);
	border: 1px solid rgba(255, 224, 170, 0.18);
	color: inherit;
	display: flex;
	align-items: center;
	gap: 11px;
	text-align: left;
	cursor: pointer;
	transition:
		border-color 180ms ease,
		background-color 180ms ease;
}

.instance-picker:hover {
	border-color: rgba(251, 191, 36, 0.56);
	background: rgba(45, 34, 25, 0.92);
}

.inst-avatar {
	flex-shrink: 0;
	border-radius: 10px;
}

.inst-empty-icon {
	width: 38px;
	height: 38px;
	border-radius: 10px;
	background: rgba(245, 158, 11, 0.14);
	border: 1px solid rgba(251, 191, 36, 0.36);
	color: #fcd34d;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	flex-shrink: 0;
}

.inst-text {
	flex: 1;
	min-width: 0;
	display: flex;
	flex-direction: column;
}

.inst-name {
	font-size: 13px;
	font-weight: 700;
	color: #fbf4ea;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.inst-sub {
	font-size: 12px;
	color: #c2b29f;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.instance-popover {
	position: absolute;
	bottom: 66px;
	left: 0;
	width: 320px;
	padding: 10px;
	border-radius: 16px;
	background: rgba(21, 16, 12, 0.96);
	border: 1px solid rgba(245, 182, 76, 0.36);
	backdrop-filter: blur(18px);
	box-shadow: 0 24px 60px rgba(0, 0, 0, 0.78);
	display: flex;
	flex-direction: column;
	gap: 5px;
	z-index: 40;
}

.instance-list {
	max-height: 260px;
	overflow-y: auto;
	display: flex;
	flex-direction: column;
	gap: 4px;
}

.instance-opt {
	width: 100%;
	padding: 8px 9px;
	border-radius: 11px;
	border: 1px solid transparent;
	background: transparent;
	color: inherit;
	display: flex;
	align-items: center;
	gap: 11px;
	text-align: left;
	cursor: pointer;
	transition:
		background-color 160ms ease,
		border-color 160ms ease;
}

.instance-opt:hover {
	background: rgba(245, 158, 11, 0.1);
}

.instance-opt.is-selected {
	background: rgba(245, 158, 11, 0.16);
	border-color: rgba(251, 191, 36, 0.44);
}

.inst-running-chip {
	padding: 2px 7px;
	border-radius: 6px;
	background: rgba(16, 185, 129, 0.18);
	color: #6ee7b7;
	font-size: 11px;
	font-weight: 600;
	flex-shrink: 0;
}

.java-play-btn {
	flex: 0 1 196px;
	min-width: 148px;
	width: 196px;
	height: 48px;
	border-radius: 16px;
	border: 1px solid #b45309;
	background: linear-gradient(180deg, #fbbf24 0%, #f59e0b 65%, #d97706 100%);
	color: #16110d;
	font-size: 16px;
	font-weight: 800;
	letter-spacing: 0.01em;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	gap: 9px;
	cursor: pointer;
	box-shadow:
		0 8px 24px rgba(245, 158, 11, 0.36),
		inset 0 1px 0 rgba(255, 245, 200, 0.65);
	transition:
		transform 160ms ease,
		filter 180ms ease,
		box-shadow 180ms ease;
}

.java-play-btn:hover:not(:disabled) {
	filter: brightness(1.06);
	transform: translateY(-1px);
	box-shadow:
		0 12px 28px rgba(245, 158, 11, 0.48),
		inset 0 1px 0 rgba(255, 248, 220, 0.78);
}

.java-play-btn:disabled {
	opacity: 0.65;
	cursor: not-allowed;
}

.java-play-btn.is-running {
	background: linear-gradient(180deg, #f87171 0%, #dc2626 100%);
	border-color: #991b1b;
	color: #fff5f5;
	box-shadow: 0 8px 24px rgba(220, 38, 38, 0.38);
}

.play-icon {
	width: 17px;
	height: 17px;
}

.bridge-actions {
	display: flex;
	align-items: center;
	gap: 8px;
	flex-shrink: 0;
}

.bridge-sec-btn {
	height: 44px;
	padding: 0 15px;
	border-radius: 12px;
	background: rgba(34, 26, 20, 0.82);
	border: 1px solid rgba(255, 224, 170, 0.18);
	color: #f0e4d4;
	font-size: 13px;
	font-weight: 600;
	display: inline-flex;
	align-items: center;
	gap: 8px;
	transition:
		background-color 180ms ease,
		border-color 180ms ease,
		color 180ms ease;
}

.bridge-sec-btn:hover {
	background: rgba(48, 36, 26, 0.92);
	border-color: rgba(251, 191, 36, 0.46);
	color: #fde68a;
}

.bridge-icon-btn {
	width: 44px;
	height: 44px;
	border-radius: 12px;
	background: rgba(34, 26, 20, 0.82);
	border: 1px solid rgba(255, 224, 170, 0.18);
	color: #e4d6c4;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
	transition:
		background-color 180ms ease,
		border-color 180ms ease,
		color 180ms ease;
}

.bridge-icon-btn:hover:not(:disabled) {
	background: rgba(48, 36, 26, 0.92);
	border-color: rgba(251, 191, 36, 0.46);
	color: #fde68a;
}

.bridge-icon-btn:disabled {
	opacity: 0.45;
	cursor: not-allowed;
}

.btn-icon {
	width: 17px;
	height: 17px;
	flex-shrink: 0;
}

.is-spin {
	animation: spin 900ms linear infinite;
}

@keyframes spin {
	from {
		transform: rotate(0deg);
	}
	to {
		transform: rotate(360deg);
	}
}

.java-play-stage.is-pre-reveal .hero-lockup,
.java-play-stage.is-pre-reveal .java-pill-rail,
.java-play-stage.is-pre-reveal .top-right-pills,
.java-play-stage.is-pre-reveal .launch-bridge {
	opacity: 0;
	will-change: transform, opacity;
}

@media (max-width: 960px) {
	.launch-bridge {
		width: calc(100% - 104px);
		padding: 0 16px;
		gap: 12px;
	}
}

@media (max-width: 860px) {
	.bridge-sec-btn {
		width: 44px;
		padding: 0;
		justify-content: center;
	}
	.bridge-sec-btn span {
		display: none;
	}
}

@media (max-height: 640px) {
	.java-pill-rail {
		padding: 8px 0;
		gap: 4px;
	}
	.hero-lockup {
		top: 48px;
	}
}
</style>
