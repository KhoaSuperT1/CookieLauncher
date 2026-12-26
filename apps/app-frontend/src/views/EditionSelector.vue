<script setup lang="ts">
import { ArrowRightToLineIcon, CubeIcon, LayersIcon } from '@modrinth/assets'
import { RouterLink } from 'vue-router'

import CookieLogo from '@/app/shell/CookieLogo.vue'
</script>

<template>
	<main class="edition-selector" aria-labelledby="edition-selector-title">
		<div class="selector-backdrop" aria-hidden="true"></div>
		<div class="selector-inner">
			<header class="selector-header">
				<div class="brand-lockup">
					<CookieLogo :size="38" />
				</div>
				<h1 id="edition-selector-title" class="selector-title">Choose your Minecraft edition</h1>
			</header>

			<nav class="edition-grid" aria-label="Minecraft editions">
				<RouterLink
					to="/java"
					class="edition-card"
					aria-labelledby="edition-java-name"
					aria-describedby="edition-java-desc"
				>
					<div class="card-top">
						<span class="edition-icon-wrap" aria-hidden="true">
							<CubeIcon class="edition-icon" />
						</span>
						<span class="edition-chip">Java</span>
					</div>
					<div class="card-body">
						<h2 id="edition-java-name" class="edition-name">Minecraft: Java Edition</h2>
						<p id="edition-java-desc" class="edition-desc">
							Instances, modpacks, shaders, and worlds.
						</p>
					</div>
					<div class="card-cta">
						<span>Open Java Edition</span>
						<ArrowRightToLineIcon class="cta-icon" aria-hidden="true" />
					</div>
				</RouterLink>

				<RouterLink
					to="/bedrock/play"
					class="edition-card"
					aria-labelledby="edition-bedrock-name"
					aria-describedby="edition-bedrock-desc"
				>
					<div class="card-top">
						<span class="edition-icon-wrap" aria-hidden="true">
							<LayersIcon class="edition-icon" />
						</span>
						<span class="edition-chip">Bedrock</span>
					</div>
					<div class="card-body">
						<h2 id="edition-bedrock-name" class="edition-name">Minecraft: Bedrock Edition</h2>
						<p id="edition-bedrock-desc" class="edition-desc">
							Releases, Previews, Betas, and backups.
						</p>
					</div>
					<div class="card-cta">
						<span>Open Bedrock Edition</span>
						<ArrowRightToLineIcon class="cta-icon" aria-hidden="true" />
					</div>
				</RouterLink>
			</nav>
		</div>
	</main>
</template>

<style scoped>
.edition-selector {
	position: relative;
	min-height: 100%;
	width: 100%;
	display: flex;
	align-items: center;
	justify-content: center;
	overflow-x: hidden;
	overflow-y: auto;
	background-color: #120f0d;
	color: #faf5ef;
	font-family: var(--font-standard, 'IBM Plex Sans', 'Segoe UI', system-ui, sans-serif);
	padding: 2rem;
	box-sizing: border-box;
}

.selector-backdrop {
	position: absolute;
	inset: 0;
	pointer-events: none;
	background:
		radial-gradient(720px 440px at 50% 18%, rgba(245, 158, 11, 0.12), transparent 72%),
		linear-gradient(180deg, #161310 0%, #120f0d 100%);
}

.selector-inner {
	position: relative;
	z-index: 1;
	width: 100%;
	max-width: 920px;
	min-width: 0;
	display: flex;
	flex-direction: column;
	gap: 2rem;
}

.selector-header {
	display: flex;
	flex-direction: column;
	align-items: center;
	text-align: center;
	gap: 0.9rem;
}

.brand-lockup {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	padding: 0.45rem 0.95rem;
	border-radius: 9999px;
	background-color: #1b1714;
	border: 1px solid #332b24;
}

.selector-title {
	margin: 0;
	font-size: clamp(1.85rem, 3vw, 2.35rem);
	font-weight: 700;
	letter-spacing: -0.025em;
	line-height: 1.15;
	color: #faf5ef;
}

.edition-grid {
	display: grid;
	grid-template-columns: repeat(2, minmax(0, 1fr));
	gap: 1.25rem;
}

.edition-card {
	position: relative;
	display: flex;
	flex-direction: column;
	gap: 1.25rem;
	min-width: 0;
	min-height: 238px;
	padding: 1.5rem;
	border-radius: 14px;
	background-color: #1b1714;
	border: 1px solid #332b24;
	color: inherit;
	text-decoration: none;
	overflow: hidden;
	box-sizing: border-box;
	cursor: pointer;
	transition:
		border-color 0.18s ease,
		background-color 0.18s ease,
		box-shadow 0.18s ease;
}

.edition-card:hover {
	background-color: #211c18;
	border-color: rgba(245, 158, 11, 0.55);
	box-shadow: 0 16px 36px rgba(0, 0, 0, 0.42);
}

.edition-card:focus-visible {
	background-color: #211c18;
	border-color: #f59e0b;
	outline: 2px solid #fbbf24;
	outline-offset: 3px;
	box-shadow: 0 16px 36px rgba(0, 0, 0, 0.42);
}

.card-top {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
}

.edition-icon-wrap {
	width: 48px;
	height: 48px;
	border-radius: 12px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
	background-color: #27211c;
	border: 1px solid #332b24;
	color: #f59e0b;
}

.edition-icon {
	width: 24px;
	height: 24px;
}

.edition-chip {
	padding: 0.25rem 0.65rem;
	border-radius: 9999px;
	font-size: 0.72rem;
	font-weight: 600;
	letter-spacing: 0.03em;
	background-color: #27211c;
	border: 1px solid #332b24;
	color: #e6ddd2;
}

.card-body {
	display: flex;
	flex-direction: column;
	gap: 0.45rem;
	flex: 1;
}

.edition-name {
	margin: 0;
	font-size: 1.35rem;
	font-weight: 700;
	letter-spacing: -0.02em;
	color: #faf5ef;
}

.edition-desc {
	margin: 0;
	font-size: 0.92rem;
	line-height: 1.5;
	color: #b0a395;
}

.card-cta {
	display: inline-flex;
	align-items: center;
	justify-content: space-between;
	min-height: 42px;
	padding: 0 1rem;
	border-radius: 10px;
	font-size: 0.9rem;
	font-weight: 600;
	background-color: #27211c;
	border: 1px solid #332b24;
	color: #faf5ef;
	transition:
		background-color 0.16s ease,
		border-color 0.16s ease,
		color 0.16s ease;
}

.edition-card:hover .card-cta,
.edition-card:focus-visible .card-cta {
	background-color: #f59e0b;
	border-color: #f59e0b;
	color: #120f0d;
}

.cta-icon {
	width: 18px;
	height: 18px;
}

@media (max-width: 820px) {
	.edition-grid {
		grid-template-columns: 1fr;
	}

	.edition-card {
		min-height: 210px;
	}
}

@media (max-height: 720px) {
	.edition-selector {
		padding: 1.5rem 2rem;
	}

	.selector-inner {
		gap: 1.5rem;
	}

	.edition-card {
		min-height: 220px;
		padding: 1.35rem;
		gap: 1rem;
	}
}

@media (prefers-reduced-motion: reduce) {
	.edition-card,
	.card-cta {
		transition: none;
	}
}
</style>
