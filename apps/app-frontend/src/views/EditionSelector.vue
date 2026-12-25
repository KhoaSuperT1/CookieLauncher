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
				<p class="selector-subtitle">
					Switch cleanly between your Java modpack library and isolated Windows Bedrock Release
					manager.
				</p>
			</header>

			<nav class="edition-grid" aria-label="Minecraft editions">
				<RouterLink
					to="/java"
					class="edition-card edition-card-java"
					aria-labelledby="edition-java-name"
					aria-describedby="edition-java-desc"
				>
					<div class="card-glow card-glow-java" aria-hidden="true"></div>
					<div class="card-top">
						<span class="edition-icon-wrap edition-icon-java" aria-hidden="true">
							<CubeIcon class="edition-icon" />
						</span>
						<span class="edition-chip edition-chip-java">Modrinth Library</span>
					</div>
					<div class="card-body">
						<h2 id="edition-java-name" class="edition-name">Minecraft: Java Edition</h2>
						<p id="edition-java-desc" class="edition-desc">
							Manage instances, Fabric/Forge/NeoForge modpacks, shaders, resource packs, worlds, and
							synced game options.
						</p>
					</div>
					<div class="card-meta">
						<span class="meta-pill">Instances &amp; Modpacks</span>
						<span class="meta-pill">Skins &amp; Screenshots</span>
					</div>
					<div class="card-cta card-cta-java">
						<span>Open Java Edition</span>
						<ArrowRightToLineIcon class="cta-icon" aria-hidden="true" />
					</div>
				</RouterLink>

				<RouterLink
					to="/bedrock/play"
					class="edition-card edition-card-bedrock"
					aria-labelledby="edition-bedrock-name"
					aria-describedby="edition-bedrock-desc"
				>
					<div class="card-glow card-glow-bedrock" aria-hidden="true"></div>
					<div class="card-top">
						<span class="edition-icon-wrap edition-icon-bedrock" aria-hidden="true">
							<LayersIcon class="edition-icon" />
						</span>
						<span class="edition-chip edition-chip-bedrock">Release Track</span>
					</div>
					<div class="card-body">
						<h2 id="edition-bedrock-name" class="edition-name">Minecraft: Bedrock Edition</h2>
						<p id="edition-bedrock-desc" class="edition-desc">
							Official Windows Release version manager with isolated installations, system preflight
							diagnostics, and com.mojang backups.
						</p>
					</div>
					<div class="card-meta">
						<span class="meta-pill">Windows Release Only</span>
						<span class="meta-pill">Isolated Storage</span>
					</div>
					<div class="card-cta card-cta-bedrock">
						<span>Open Bedrock Edition</span>
						<ArrowRightToLineIcon class="cta-icon" aria-hidden="true" />
					</div>
				</RouterLink>
			</nav>

			<footer class="selector-footer">
				<span>CookieLauncher keeps Java and Bedrock databases and game data strictly isolated.</span>
			</footer>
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
	background-color: #141210;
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
		radial-gradient(640px 420px at 18% 22%, rgba(245, 158, 11, 0.14), transparent 70%),
		radial-gradient(640px 420px at 82% 76%, rgba(34, 197, 94, 0.13), transparent 70%),
		linear-gradient(180deg, #171411 0%, #120f0d 100%);
}

.selector-inner {
	position: relative;
	z-index: 1;
	width: 100%;
	max-width: 960px;
	min-width: 0;
	display: flex;
	flex-direction: column;
	gap: 1.85rem;
}

.selector-header {
	display: flex;
	flex-direction: column;
	align-items: center;
	text-align: center;
	gap: 0.75rem;
}

.brand-lockup {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	padding: 0.45rem 0.9rem;
	border-radius: 999px;
	background-color: rgba(29, 26, 23, 0.85);
	border: 1px solid #342e28;
	margin-bottom: 0.35rem;
}

.selector-title {
	margin: 0;
	font-size: clamp(1.9rem, 3vw, 2.5rem);
	font-weight: 700;
	letter-spacing: -0.025em;
	line-height: 1.15;
	color: #faf5ef;
}

.selector-subtitle {
	margin: 0;
	max-width: 580px;
	font-size: 0.98rem;
	line-height: 1.55;
	color: #b8aba0;
}

.edition-grid {
	display: grid;
	grid-template-columns: repeat(2, minmax(0, 1fr));
	gap: 1.35rem;
}

.edition-card {
	position: relative;
	display: flex;
	flex-direction: column;
	gap: 1.15rem;
	min-width: 0;
	min-height: 290px;
	padding: 1.65rem;
	border-radius: 20px;
	background-color: #1d1a17;
	border: 1px solid #342e28;
	color: inherit;
	text-decoration: none;
	overflow: hidden;
	box-sizing: border-box;
	transition:
		transform 0.2s ease,
		border-color 0.2s ease,
		background-color 0.2s ease,
		box-shadow 0.2s ease;
}

.edition-card:hover {
	transform: translateY(-3px);
	background-color: #221e1a;
}

.edition-card-java:hover,
.edition-card-java:focus-visible {
	border-color: rgba(245, 158, 11, 0.65);
	box-shadow: 0 20px 44px rgba(0, 0, 0, 0.35);
}

.edition-card-bedrock:hover,
.edition-card-bedrock:focus-visible {
	border-color: rgba(34, 197, 94, 0.65);
	box-shadow: 0 20px 44px rgba(0, 0, 0, 0.35);
}

.edition-card-java:focus-visible {
	background-color: #221e1a;
	outline: 2px solid #f59e0b;
	outline-offset: 4px;
}

.edition-card-bedrock:focus-visible {
	background-color: #221e1a;
	outline: 2px solid #22c55e;
	outline-offset: 4px;
}

.card-glow {
	position: absolute;
	top: -90px;
	right: -70px;
	width: 240px;
	height: 240px;
	border-radius: 999px;
	pointer-events: none;
	opacity: 0.7;
}

.card-glow-java {
	background: radial-gradient(circle, rgba(245, 158, 11, 0.2) 0%, transparent 70%);
}

.card-glow-bedrock {
	background: radial-gradient(circle, rgba(34, 197, 94, 0.2) 0%, transparent 70%);
}

.card-top,
.card-body,
.card-meta,
.card-cta {
	position: relative;
	z-index: 1;
}

.card-top {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 0.75rem;
}

.edition-icon-wrap {
	width: 52px;
	height: 52px;
	border-radius: 14px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
}

.edition-icon-java {
	background-color: rgba(245, 158, 11, 0.16);
	border: 1px solid rgba(245, 158, 11, 0.38);
	color: #fbbf24;
}

.edition-icon-bedrock {
	background-color: rgba(34, 197, 94, 0.16);
	border: 1px solid rgba(34, 197, 94, 0.38);
	color: #4ade80;
}

.edition-icon {
	width: 26px;
	height: 26px;
}

.edition-chip {
	padding: 0.28rem 0.65rem;
	border-radius: 999px;
	font-size: 0.72rem;
	font-weight: 700;
	letter-spacing: 0.04em;
	text-transform: uppercase;
}

.edition-chip-java {
	background-color: rgba(245, 158, 11, 0.14);
	border: 1px solid rgba(245, 158, 11, 0.34);
	color: #fcd34d;
}

.edition-chip-bedrock {
	background-color: rgba(34, 197, 94, 0.14);
	border: 1px solid rgba(34, 197, 94, 0.34);
	color: #86efac;
}

.card-body {
	display: flex;
	flex-direction: column;
	gap: 0.55rem;
	flex: 1;
}

.edition-name {
	margin: 0;
	font-size: 1.45rem;
	font-weight: 700;
	letter-spacing: -0.02em;
	color: #faf5ef;
}

.edition-desc {
	margin: 0;
	font-size: 0.92rem;
	line-height: 1.55;
	color: #b8aba0;
}

.card-meta {
	display: flex;
	flex-wrap: wrap;
	gap: 0.5rem;
}

.meta-pill {
	padding: 0.26rem 0.62rem;
	border-radius: 8px;
	font-size: 0.78rem;
	font-weight: 500;
	color: #e6ddd2;
	background-color: #26221e;
	border: 1px solid #342e28;
}

.card-cta {
	display: inline-flex;
	align-items: center;
	justify-content: space-between;
	padding: 0.8rem 1rem;
	border-radius: 12px;
	font-size: 0.9rem;
	font-weight: 700;
	margin-top: 0.25rem;
	transition: background-color 0.15s ease;
}

.card-cta-java {
	background-color: rgba(245, 158, 11, 0.16);
	color: #fde68a;
	border: 1px solid rgba(245, 158, 11, 0.32);
}

.edition-card-java:hover .card-cta-java,
.edition-card-java:focus-visible .card-cta-java {
	background-color: #f59e0b;
	color: #141210;
	border-color: #f59e0b;
}

.card-cta-bedrock {
	background-color: rgba(34, 197, 94, 0.16);
	color: #bbf7d0;
	border: 1px solid rgba(34, 197, 94, 0.32);
}

.edition-card-bedrock:hover .card-cta-bedrock,
.edition-card-bedrock:focus-visible .card-cta-bedrock {
	background-color: #22c55e;
	color: #0b1910;
	border-color: #22c55e;
}

.cta-icon {
	width: 18px;
	height: 18px;
}

.selector-footer {
	text-align: center;
	font-size: 0.82rem;
	color: #8f8276;
}

@media (max-width: 820px) {
	.edition-grid {
		grid-template-columns: 1fr;
	}

	.edition-card {
		min-height: 250px;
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
		min-height: 268px;
		padding: 1.4rem;
		gap: 1rem;
	}
}
</style>
