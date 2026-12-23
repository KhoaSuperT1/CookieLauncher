<script setup lang="ts">
defineProps<{
	compact?: boolean
}>()
</script>

<template>
	<span class="inline-flex items-center gap-2 select-none" :aria-label="'CookieLauncher'">
		<svg
			width="24"
			height="24"
			viewBox="0 0 24 24"
			fill="none"
			xmlns="http://www.w3.org/2000/svg"
			class="shrink-0"
			aria-hidden="true"
		>
			<path
				d="M12 2.25C6.615 2.25 2.25 6.615 2.25 12C2.25 17.385 6.615 21.75 12 21.75C17.385 21.75 21.75 17.385 21.75 12C21.75 11.42 21.698 10.852 21.6 10.3C20.25 10.42 18.92 9.7 18.3 8.48C17.9 7.68 17.92 6.75 18.34 5.97C16.75 3.72 14.55 2.25 12 2.25Z"
				fill="#F59E0B"
				stroke="#B45309"
				stroke-width="1.5"
				stroke-linejoin="round"
			/>
			<circle cx="8.5" cy="9.25" r="1.45" fill="#27211C" />
			<circle cx="13.2" cy="8.1" r="1.1" fill="#27211C" />
			<circle cx="10.2" cy="14.7" r="1.65" fill="#27211C" />
			<circle cx="15.8" cy="13.9" r="1.35" fill="#27211C" />
			<circle cx="7.4" cy="13.2" r="0.85" fill="#453A30" />
			<path
				d="M6.4 6.8C7.6 5.4 9.3 4.6 11.2 4.45"
				stroke="#FDE68A"
				stroke-width="1.2"
				stroke-linecap="round"
				stroke-opacity="0.7"
			/>
		</svg>
		<span
			v-if="!compact"
			class="text-[15px] font-semibold tracking-tight text-contrast whitespace-nowrap"
		>
			Cookie<span class="text-brand">Launcher</span>
		</span>
	</span>
</template>
