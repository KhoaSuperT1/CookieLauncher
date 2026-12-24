<script setup lang="ts">
import { useId } from 'vue'

withDefaults(
	defineProps<{
		compact?: boolean
		size?: number
	}>(),
	{
		compact: false,
		size: 24,
	},
)

const idPrefix = useId()
const bgId = `${idPrefix}-bg`
const goldId = `${idPrefix}-gold`
const maskId = `${idPrefix}-mask`
</script>

<template>
	<span class="inline-flex items-center gap-2 select-none" :aria-label="'CookieLauncher'">
		<svg
			:width="size"
			:height="size"
			viewBox="0 0 64 64"
			fill="none"
			xmlns="http://www.w3.org/2000/svg"
			class="shrink-0"
			aria-hidden="true"
		>
			<defs>
				<radialGradient :id="bgId" cx="42%" cy="34%" r="72%">
					<stop offset="0%" stop-color="#2A2018" />
					<stop offset="55%" stop-color="#19130F" />
					<stop offset="100%" stop-color="#0F0B09" />
				</radialGradient>
				<linearGradient :id="goldId" x1="12" y1="10" x2="52" y2="54" gradientUnits="userSpaceOnUse">
					<stop offset="0%" stop-color="#FDE68A" />
					<stop offset="38%" stop-color="#F59E0B" />
					<stop offset="100%" stop-color="#C2410C" />
				</linearGradient>
				<mask :id="maskId">
					<rect width="64" height="64" fill="white" />
					<circle cx="46" cy="19" r="7.5" fill="black" />
					<circle cx="49.5" cy="25.8" r="4.6" fill="black" />
				</mask>
			</defs>
			<circle cx="32" cy="32" r="31" :fill="`url(#${bgId})`" />
			<circle cx="32" cy="32" r="29" stroke="#F59E0B" stroke-opacity="0.32" stroke-width="1" />
			<path
				d="M12.5 16.5 A25 25 0 0 1 25.5 7.9"
				stroke="#F59E0B"
				stroke-opacity="0.55"
				stroke-width="1.4"
				stroke-linecap="round"
			/>
			<path
				d="M51.5 47.5 A25 25 0 0 1 38.5 56.1"
				stroke="#F59E0B"
				stroke-opacity="0.55"
				stroke-width="1.4"
				stroke-linecap="round"
			/>
			<g :mask="`url(#${maskId})`">
				<circle cx="32" cy="32" r="19.5" :fill="`url(#${goldId})`" />
				<path
					d="M18.2 21.8 A16.8 16.8 0 0 1 33.8 15.3"
					stroke="#18120E"
					stroke-width="1.8"
					stroke-linecap="round"
					stroke-opacity="0.82"
				/>
				<path
					d="M45.8 42.2 A16.8 16.8 0 0 1 18.8 42.8"
					stroke="#18120E"
					stroke-width="1.8"
					stroke-linecap="round"
					stroke-opacity="0.82"
				/>
				<path d="M23 24 L29 29" stroke="#18120E" stroke-width="2" stroke-linecap="round" />
				<path
					d="M22 38 L26 35 L29 35"
					stroke="#18120E"
					stroke-width="2"
					stroke-linecap="round"
					stroke-linejoin="round"
				/>
				<path d="M38.2 42 L35 35.5" stroke="#18120E" stroke-width="2" stroke-linecap="round" />
				<path d="M43 32 L36 32" stroke="#18120E" stroke-width="2" stroke-linecap="round" />
				<rect x="28" y="28" width="8" height="8" rx="2" fill="#18120E" />
				<rect x="30.25" y="30.25" width="3.5" height="3.5" rx="0.9" fill="#FDE68A" />
				<circle cx="23" cy="24" r="2.7" fill="#18120E" />
				<circle cx="22" cy="38" r="2.2" fill="#18120E" />
				<circle cx="38.2" cy="42" r="2.8" fill="#18120E" />
				<circle cx="43" cy="32" r="2" fill="#18120E" />
				<circle cx="29" cy="44.2" r="1.9" fill="#18120E" />
				<circle cx="23" cy="24" r="0.95" fill="#F59E0B" />
				<circle cx="38.2" cy="42" r="1" fill="#F59E0B" />
			</g>
			<rect x="45.2" y="16.2" width="3.4" height="3.4" rx="0.8" fill="#FDE68A" />
			<rect x="49.4" y="21.4" width="2.3" height="2.3" rx="0.6" fill="#F59E0B" />
		</svg>
		<span
			v-if="!compact"
			class="text-[15px] font-semibold tracking-tight text-contrast whitespace-nowrap"
		>
			Cookie<span class="text-brand">Launcher</span>
		</span>
	</span>
</template>
