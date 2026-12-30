<script setup lang="ts">
import { DiscordIcon, ExternalIcon } from '@modrinth/assets'
import { computed, onMounted, onUnmounted, ref } from 'vue'

import cappyBannerUrl from '@/assets/banners/cappy-banner.webp'
import furiousBannerUrl from '@/assets/banners/furious-banner.webp'
import { config } from '@/config'
import { openExternalUrl } from '@/platform/external-links'

const optionalThirdBannerModules = import.meta.glob<string>(
	'@/assets/banners/featured-banner-3.webp',
	{ eager: true, import: 'default' },
)
const thirdBannerUrl = Object.values(optionalThirdBannerModules)[0] ?? ''

defineProps<{
	edition: 'java' | 'bedrock'
}>()

interface BannerSlide {
	id: 'cappy' | 'furious' | 'featured-3'
	name: string
	image: string
	url: string
	displayUrl: string
}

const SLIDE_INTERVAL_MS = 10000
const SLIDE_TRANSITION_MS = 700
const CONFIRM_DURATION_MS = 5000
const TICK_MS = 100

function parseHttpsUrl(raw: string): { href: string; display: string } | null {
	const trimmed = raw.trim()
	if (!trimmed) return null
	try {
		const parsed = new URL(trimmed)
		if (parsed.protocol !== 'https:') return null
		return {
			href: parsed.href,
			display: `${parsed.host}${parsed.pathname}`.replace(/\/$/, ''),
		}
	} catch {
		return null
	}
}

const slides = computed<BannerSlide[]>(() => {
	const list: BannerSlide[] = []
	const cappy = parseHttpsUrl(config.discordBannerCappyUrl)
	if (cappy) {
		list.push({
			id: 'cappy',
			name: 'Cappy Studio',
			image: cappyBannerUrl,
			url: cappy.href,
			displayUrl: cappy.display,
		})
	}
	const furious = parseHttpsUrl(config.discordBannerFuriousUrl)
	if (furious) {
		list.push({
			id: 'furious',
			name: 'Furious Studios',
			image: furiousBannerUrl,
			url: furious.href,
			displayUrl: furious.display,
		})
	}
	const third = parseHttpsUrl(config.featuredBanner3Url)
	if (third && thirdBannerUrl) {
		list.push({
			id: 'featured-3',
			name: 'Featured',
			image: thirdBannerUrl,
			url: third.href,
			displayUrl: third.display,
		})
	}
	return list
})

const rootRef = ref<HTMLElement | null>(null)
const activeIndex = ref(0)
const enteringIndex = ref<number | null>(null)
const leavingIndex = ref<number | null>(null)
const elapsedMs = ref(0)
const isBannerHovered = ref(false)
const isConfirmHovered = ref(false)
const isConfirmOpen = ref(false)
const confirmRemainingMs = ref(0)
const confirmSlide = ref<BannerSlide | null>(null)

let tickTimer: ReturnType<typeof setInterval> | null = null
let transitionTimer: ReturnType<typeof setTimeout> | null = null

const isTransitioning = computed(() => enteringIndex.value !== null || leavingIndex.value !== null)
const slideProgressPct = computed(() => Math.min(100, (elapsedMs.value / SLIDE_INTERVAL_MS) * 100))

function slideClass(idx: number) {
	if (enteringIndex.value === idx) return 'is-entering'
	if (leavingIndex.value === idx) return 'is-leaving'
	if (activeIndex.value === idx && leavingIndex.value === null) return 'is-active'
	return ''
}

function isPlaybackPaused() {
	if (document.hidden) return true
	return document.documentElement.classList.contains('game-running-hibernated')
}

function openConfirm(slide: BannerSlide) {
	confirmSlide.value = slide
	confirmRemainingMs.value = CONFIRM_DURATION_MS
	isConfirmOpen.value = true
}

function hideConfirm() {
	isConfirmOpen.value = false
	confirmRemainingMs.value = 0
	confirmSlide.value = null
}

function triggerSlideTo(nextIdx: number) {
	if (slides.value.length < 2 || isTransitioning.value || nextIdx === activeIndex.value) return
	hideConfirm()
	const prevIdx = activeIndex.value
	leavingIndex.value = prevIdx
	enteringIndex.value = nextIdx
	activeIndex.value = nextIdx
	elapsedMs.value = 0

	if (transitionTimer) clearTimeout(transitionTimer)
	transitionTimer = setTimeout(() => {
		leavingIndex.value = null
		enteringIndex.value = null
		transitionTimer = null
	}, SLIDE_TRANSITION_MS)
}

async function handleConfirmOpen() {
	if (!isConfirmOpen.value) return
	const target = confirmSlide.value
	hideConfirm()
	if (!target) return
	await openExternalUrl(target.url)
}

function handleBannerClick(slide: BannerSlide) {
	openConfirm(slide)
}

function handleBannerKeydown(event: KeyboardEvent, slide: BannerSlide) {
	if (event.key === 'Enter' || event.key === ' ') {
		event.preventDefault()
		openConfirm(slide)
	}
}

function handleDocumentClick(event: MouseEvent) {
	if (!isConfirmOpen.value) return
	const target = event.target as Node | null
	if (rootRef.value && target && rootRef.value.contains(target)) return
	hideConfirm()
}

function handleDocumentKeydown(event: KeyboardEvent) {
	if (event.key === 'Escape' && isConfirmOpen.value) {
		hideConfirm()
	}
}

onMounted(() => {
	document.addEventListener('click', handleDocumentClick)
	document.addEventListener('keydown', handleDocumentKeydown)

	tickTimer = setInterval(() => {
		if (isPlaybackPaused()) return

		if (isConfirmOpen.value && !isConfirmHovered.value) {
			confirmRemainingMs.value = Math.max(0, confirmRemainingMs.value - TICK_MS)
			if (confirmRemainingMs.value <= 0) {
				hideConfirm()
			}
		}

		if (
			slides.value.length < 2 ||
			isBannerHovered.value ||
			isConfirmOpen.value ||
			isTransitioning.value
		) {
			return
		}

		elapsedMs.value += TICK_MS
		if (elapsedMs.value >= SLIDE_INTERVAL_MS) {
			triggerSlideTo((activeIndex.value + 1) % slides.value.length)
		}
	}, TICK_MS)
})

onUnmounted(() => {
	document.removeEventListener('click', handleDocumentClick)
	document.removeEventListener('keydown', handleDocumentKeydown)
	if (tickTimer) {
		clearInterval(tickTimer)
		tickTimer = null
	}
	if (transitionTimer) {
		clearTimeout(transitionTimer)
		transitionTimer = null
	}
})
</script>

<template>
	<div v-if="slides.length > 0" ref="rootRef" class="partner-banner-root" :data-edition="edition">
		<div
			class="discord-banner-bezel"
			role="region"
			aria-label="Discord partner banners"
			@mouseenter="isBannerHovered = true"
			@mouseleave="isBannerHovered = false"
		>
			<div class="discord-banner-core">
				<div class="banner-track">
					<button
						v-for="(slide, idx) in slides"
						:key="slide.id"
						type="button"
						class="banner-slide"
						:class="slideClass(idx)"
						:aria-label="`Open ${slide.name} Discord`"
						:tabindex="activeIndex === idx ? 0 : -1"
						@click.stop="handleBannerClick(slide)"
						@keydown="handleBannerKeydown($event, slide)"
					>
						<img :src="slide.image" :alt="slide.name" draggable="false" decoding="async" />
						<span class="banner-vignette" aria-hidden="true"></span>
					</button>
				</div>

				<div v-if="slides.length > 1" class="banner-dots">
					<button
						v-for="(slide, idx) in slides"
						:key="`${slide.id}-dot`"
						type="button"
						class="banner-dot"
						:class="{ 'is-active': activeIndex === idx }"
						:aria-label="`Show ${slide.name} banner`"
						@click.stop="triggerSlideTo(idx)"
					></button>
				</div>

				<div v-if="slides.length > 1" class="banner-progress-track" aria-hidden="true">
					<div class="banner-progress-fill" :style="{ width: `${slideProgressPct}%` }"></div>
				</div>
			</div>
		</div>

		<div
			class="confirm-bezel"
			:class="{ 'is-hidden': !isConfirmOpen }"
			:aria-hidden="!isConfirmOpen"
			:inert="!isConfirmOpen || undefined"
			role="alertdialog"
			aria-live="polite"
			aria-label="Confirm opening Discord link"
			@mouseenter="isConfirmHovered = true"
			@mouseleave="isConfirmHovered = false"
			@click.stop
		>
			<div class="confirm-core">
				<div class="confirm-copy-wrap">
					<span class="confirm-discord-badge" aria-hidden="true">
						<DiscordIcon class="confirm-discord-icon" />
					</span>
					<div class="confirm-text-col">
						<div class="confirm-title">
							<span class="confirm-label">Open Link</span>
							<span v-if="confirmSlide" class="confirm-link">{{ confirmSlide.displayUrl }}</span>
						</div>
					</div>
				</div>

				<button
					type="button"
					class="open-island-btn"
					:tabindex="isConfirmOpen ? 0 : -1"
					@click="handleConfirmOpen"
				>
					<span>Yes</span>
					<span class="open-icon-bubble" aria-hidden="true">
						<ExternalIcon class="open-arrow-icon" />
					</span>
				</button>
			</div>
		</div>
	</div>
</template>

<style scoped>
.partner-banner-root {
	--glass-bg: rgba(19, 16, 15, 0.84);
	--glass-border: rgba(214, 166, 114, 0.26);
	--glass-highlight-top: rgba(255, 232, 200, 0.14);
	--glass-highlight-bottom: rgba(161, 126, 106, 0.1);
	--bezel-outer: linear-gradient(
		180deg,
		rgba(226, 184, 134, 0.22) 0%,
		rgba(161, 126, 106, 0.06) 100%
	);
	--stage-shadow: rgba(15, 16, 12, 0.72);
	--bloom-color: rgba(161, 126, 106, 0.22);
	--banner-filter: brightness(0.86) saturate(0.88) contrast(1.03);
	--banner-filter-hover: brightness(0.98) saturate(0.98) contrast(1.02);

	position: absolute;
	inset: 0;
	pointer-events: none;
}

.partner-banner-root[data-edition='bedrock'] {
	--glass-bg: rgba(14, 15, 21, 0.84);
	--glass-border: rgba(233, 184, 125, 0.26);
	--glass-highlight-top: rgba(182, 198, 236, 0.14);
	--glass-highlight-bottom: rgba(255, 204, 118, 0.16);
	--bezel-outer: linear-gradient(
		180deg,
		rgba(166, 184, 224, 0.2) 0%,
		rgba(233, 184, 125, 0.14) 100%
	);
	--stage-shadow: rgba(12, 15, 18, 0.74);
	--bloom-color: rgba(233, 184, 125, 0.26);
	--banner-filter: brightness(0.88) saturate(0.9) contrast(1.04);
	--banner-filter-hover: brightness(0.99) saturate(1) contrast(1.02);
}

.discord-banner-bezel {
	position: absolute;
	top: 64px;
	right: 22px;
	z-index: 20;
	width: 324px;
	height: 182px;
	padding: 3px;
	border-radius: 16px;
	background: var(--bezel-outer);
	border: 1px solid var(--glass-border);
	backdrop-filter: blur(12px);
	box-shadow: 0 18px 42px var(--stage-shadow);
	pointer-events: auto;
	transition:
		transform 280ms cubic-bezier(0.32, 0.72, 0, 1),
		border-color 280ms cubic-bezier(0.32, 0.72, 0, 1),
		box-shadow 280ms cubic-bezier(0.32, 0.72, 0, 1);
}

.discord-banner-bezel:hover {
	transform: translateY(-2px);
	border-color: rgba(233, 184, 125, 0.58);
	box-shadow:
		0 22px 48px var(--stage-shadow),
		0 0 24px var(--bloom-color);
}

.discord-banner-bezel:active {
	transform: translateY(0) scale(0.985);
}

.discord-banner-core {
	position: relative;
	width: 100%;
	height: 100%;
	border-radius: 13px;
	overflow: hidden;
	background: #14120f;
	box-shadow:
		inset 0 1px 0 var(--glass-highlight-top),
		inset 0 -1px 0 var(--glass-highlight-bottom);
}

.banner-track {
	position: relative;
	width: 100%;
	height: 100%;
	overflow: hidden;
}

.banner-slide {
	position: absolute;
	inset: 0;
	width: 100%;
	height: 100%;
	padding: 0;
	border: 0;
	background: transparent;
	cursor: pointer;
	transform: translate3d(-100%, 0, 0);
	opacity: 0;
	pointer-events: none;
}

.banner-slide:focus-visible {
	outline: 2px solid #e9b87d;
	outline-offset: -2px;
}

.banner-slide.is-active {
	transform: translate3d(0, 0, 0);
	opacity: 1;
	pointer-events: auto;
	z-index: 2;
}

@keyframes partner-slide-in-right {
	from {
		transform: translate3d(-100%, 0, 0);
		opacity: 0.92;
	}
	to {
		transform: translate3d(0, 0, 0);
		opacity: 1;
	}
}

@keyframes partner-slide-out-right {
	from {
		transform: translate3d(0, 0, 0);
		opacity: 1;
	}
	to {
		transform: translate3d(100%, 0, 0);
		opacity: 0.35;
	}
}

.banner-slide.is-entering {
	opacity: 1;
	pointer-events: auto;
	z-index: 3;
	animation: partner-slide-in-right 680ms cubic-bezier(0.32, 0.72, 0, 1) forwards;
}

.banner-slide.is-leaving {
	opacity: 1;
	pointer-events: none;
	z-index: 2;
	animation: partner-slide-out-right 680ms cubic-bezier(0.32, 0.72, 0, 1) forwards;
}

.banner-slide img {
	width: 100%;
	height: 100%;
	object-fit: cover;
	object-position: center;
	display: block;
	filter: var(--banner-filter);
	transition: filter 280ms cubic-bezier(0.32, 0.72, 0, 1);
}

.discord-banner-bezel:hover .banner-slide img {
	filter: var(--banner-filter-hover);
}

.banner-vignette {
	position: absolute;
	inset: 0;
	background: linear-gradient(
		180deg,
		rgba(16, 15, 14, 0.14) 0%,
		rgba(16, 15, 14, 0) 56%,
		rgba(14, 12, 10, 0.56) 100%
	);
	pointer-events: none;
}

.banner-dots {
	position: absolute;
	right: 9px;
	bottom: 8px;
	display: flex;
	align-items: center;
	gap: 5px;
	z-index: 6;
}

.banner-dot {
	width: 6px;
	height: 6px;
	border-radius: 999px;
	background: rgba(246, 236, 220, 0.44);
	border: none;
	padding: 0;
	cursor: pointer;
	transition:
		width 260ms cubic-bezier(0.32, 0.72, 0, 1),
		background-color 260ms ease;
}

.banner-dot.is-active {
	width: 16px;
	background: #e9b87d;
}

.banner-dot:focus-visible {
	outline: 2px solid #e9b87d;
	outline-offset: 2px;
}

.banner-progress-track {
	position: absolute;
	left: 0;
	right: 0;
	bottom: 0;
	height: 2px;
	background: rgba(255, 240, 220, 0.14);
	z-index: 6;
	pointer-events: none;
}

.banner-progress-fill {
	height: 100%;
	width: 0%;
	background: linear-gradient(90deg, #b87333 0%, #f0cfa0 100%);
	transition: width 80ms linear;
}

.confirm-bezel {
	position: absolute;
	top: 256px;
	right: 22px;
	z-index: 30;
	width: min(392px, calc(100% - 44px));
	padding: 4px;
	border-radius: 18px;
	background: var(--bezel-outer);
	border: 1px solid var(--glass-border);
	backdrop-filter: blur(20px);
	box-shadow: 0 24px 56px var(--stage-shadow);
	pointer-events: auto;
	opacity: 1;
	transform: translate3d(0, 0, 0) scale(1);
	transition:
		opacity 280ms cubic-bezier(0.32, 0.72, 0, 1),
		transform 280ms cubic-bezier(0.32, 0.72, 0, 1);
}

.confirm-bezel.is-hidden {
	opacity: 0;
	transform: translate3d(0, -8px, 0) scale(0.97);
	pointer-events: none;
}

.confirm-core {
	position: relative;
	overflow: hidden;
	padding: 11px 11px 11px 13px;
	border-radius: 14px;
	background: var(--glass-bg);
	box-shadow:
		inset 0 1px 0 var(--glass-highlight-top),
		inset 0 -1px 0 var(--glass-highlight-bottom);
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
}

.confirm-copy-wrap {
	display: flex;
	align-items: center;
	gap: 10px;
	min-width: 0;
}

.confirm-discord-badge {
	width: 28px;
	height: 28px;
	border-radius: 999px;
	background: rgba(233, 184, 125, 0.14);
	border: 1px solid rgba(233, 184, 125, 0.3);
	color: #f0cfa0;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	flex-shrink: 0;
}

.confirm-discord-icon {
	width: 14px;
	height: 14px;
}

.confirm-text-col {
	min-width: 0;
}

.confirm-title {
	display: flex;
	align-items: baseline;
	gap: 6px;
	min-width: 0;
	font-size: 12px;
	font-weight: 600;
	line-height: 1.38;
	color: #f3ece2;
}

.confirm-label {
	flex-shrink: 0;
	white-space: nowrap;
}

.confirm-link {
	font-size: 11.5px;
	font-family: var(--font-mono, ui-monospace, monospace);
	font-weight: 500;
	color: #f0cfa0;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.open-island-btn {
	flex-shrink: 0;
	height: 36px;
	padding: 0 4px 0 14px;
	border-radius: 999px;
	background: linear-gradient(180deg, #ecc58c 0%, #bf7a34 100%);
	border: 1px solid rgba(254, 238, 206, 0.44);
	color: #16100a;
	font-size: 12px;
	font-weight: 800;
	letter-spacing: 0.02em;
	cursor: pointer;
	display: inline-flex;
	align-items: center;
	gap: 8px;
	white-space: nowrap;
	box-shadow:
		0 8px 20px rgba(130, 74, 24, 0.34),
		inset 0 1px 0 rgba(255, 248, 230, 0.42);
	transition:
		transform 220ms cubic-bezier(0.32, 0.72, 0, 1),
		filter 220ms ease;
}

.open-island-btn:hover {
	filter: brightness(1.06);
}

.open-island-btn:active {
	transform: scale(0.96);
}

.open-island-btn:focus-visible {
	outline: 2px solid #f0cfa0;
	outline-offset: 2px;
}

.open-icon-bubble {
	width: 26px;
	height: 26px;
	border-radius: 999px;
	background: rgba(22, 16, 10, 0.16);
	display: inline-flex;
	align-items: center;
	justify-content: center;
	transition: transform 260ms cubic-bezier(0.32, 0.72, 0, 1);
}

.open-island-btn:hover .open-icon-bubble {
	transform: translate(1px, -1px) scale(1.06);
}

.open-arrow-icon {
	width: 12px;
	height: 12px;
}

@media (max-width: 1080px) {
	.discord-banner-bezel {
		width: 268px;
		height: 151px;
	}
	.confirm-bezel {
		top: 225px;
	}
}

@media (prefers-reduced-motion: reduce) {
	.banner-slide.is-entering,
	.banner-slide.is-leaving {
		animation: none;
	}
	.banner-slide.is-entering {
		transform: translate3d(0, 0, 0);
		opacity: 1;
	}
	.banner-slide.is-leaving {
		transform: translate3d(100%, 0, 0);
		opacity: 0;
	}
	.discord-banner-bezel,
	.banner-slide img,
	.banner-dot,
	.banner-progress-fill,
	.confirm-bezel,
	.open-island-btn,
	.open-icon-bubble {
		transition-duration: 0.01ms !important;
	}
}
</style>
