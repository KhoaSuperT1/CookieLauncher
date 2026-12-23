<script setup lang="ts">
import { defineMessages, injectNotificationManager, Toggle, useVIntl } from '@modrinth/ui'
import { ref, watch } from 'vue'

import { get, set } from '@/helpers/settings.ts'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const settings = ref(await get())

const messages = defineMessages({
	discordRichPresenceTitle: {
		id: 'app.settings.privacy.discord-rich-presence.title',
		defaultMessage: 'Discord Rich Presence',
	},
	discordRichPresenceDescription: {
		id: 'app.settings.privacy.discord-rich-presence.description',
		defaultMessage:
			'Show CookieLauncher as your current activity on Discord. This does not affect Rich Presence added to instances by mods. Requires an app restart.',
	},
	privacyDisabledTitle: {
		id: 'app.settings.privacy.disabled.title',
		defaultMessage: 'Ads & telemetry disabled',
	},
	privacyDisabledDescription: {
		id: 'app.settings.privacy.disabled.description',
		defaultMessage:
			'CookieLauncher disables built-in advertising, crash reporting, and usage analytics at build time.',
	},
})

watch(
	settings,
	async () => {
		try {
			await set(settings.value)
		} catch (error) {
			handleError(error as Error)
		}
	},
	{ deep: true },
)
</script>

<template>
	<div class="flex items-center justify-between gap-4">
		<div>
			<h2 class="m-0 text-lg font-semibold text-contrast">
				{{ formatMessage(messages.discordRichPresenceTitle) }}
			</h2>
			<p class="m-0 mt-1">
				{{ formatMessage(messages.discordRichPresenceDescription) }}
			</p>
		</div>
		<Toggle id="disable-discord-rpc" v-model="settings.discord_rpc" />
	</div>

	<section class="mt-8 border-0 border-t border-divider pt-6">
		<h2 class="m-0 text-lg font-semibold text-contrast">
			{{ formatMessage(messages.privacyDisabledTitle) }}
		</h2>
		<p class="m-0 mt-1 text-secondary">
			{{ formatMessage(messages.privacyDisabledDescription) }}
		</p>
	</section>
</template>
