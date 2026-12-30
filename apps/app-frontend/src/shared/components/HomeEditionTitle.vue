<script setup lang="ts">
import { computed } from 'vue'

import bedrockTitleUrl from '@/assets/home/minecraft-bedrock-cookie.webp'
import javaTitleUrl from '@/assets/home/minecraft-java-cookie.webp'

const props = defineProps<{
	edition: 'java' | 'bedrock'
}>()

const imageSrc = computed(() => (props.edition === 'java' ? javaTitleUrl : bedrockTitleUrl))
const accessibleTitle = computed(() =>
	props.edition === 'java' ? 'MINECRAFT JAVA EDITION' : 'MINECRAFT BEDROCK EDITION',
)
</script>

<template>
	<div class="home-edition-title" :data-edition="edition">
		<div class="home-title-bloom" aria-hidden="true"></div>
		<h1 class="home-title-sr-only">{{ accessibleTitle }}</h1>
		<img
			:src="imageSrc"
			:alt="accessibleTitle"
			draggable="false"
			decoding="async"
			class="home-title-art"
		/>
	</div>
</template>

<style scoped>
.home-edition-title {
	--bloom-color: rgba(161, 126, 106, 0.24);
	--bloom-y: 52%;
	--stage-shadow: rgba(15, 16, 12, 0.72);

	position: relative;
	display: inline-flex;
	flex-direction: column;
	align-items: center;
	pointer-events: none;
}

.home-edition-title[data-edition='bedrock'] {
	--bloom-color: rgba(233, 184, 125, 0.28);
	--bloom-y: 62%;
	--stage-shadow: rgba(12, 15, 18, 0.74);
}

.home-title-bloom {
	position: absolute;
	left: 50%;
	top: var(--bloom-y);
	width: clamp(420px, 46vw, 600px);
	height: clamp(160px, 22vh, 220px);
	transform: translate(-50%, -50%);
	background: radial-gradient(ellipse at center, var(--bloom-color) 0%, transparent 70%);
	pointer-events: none;
	z-index: 0;
}

.home-title-sr-only {
	position: absolute;
	width: 1px;
	height: 1px;
	padding: 0;
	margin: -1px;
	overflow: hidden;
	clip: rect(0, 0, 0, 0);
	white-space: nowrap;
	border: 0;
}

.home-title-art {
	position: relative;
	z-index: 1;
	width: clamp(340px, 39vw, 496px);
	height: auto;
	display: block;
	user-select: none;
	filter: drop-shadow(0 18px 34px var(--stage-shadow)) drop-shadow(0 4px 12px rgba(10, 9, 8, 0.55));
}
</style>
