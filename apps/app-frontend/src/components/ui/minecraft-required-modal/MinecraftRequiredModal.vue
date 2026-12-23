<template>
	<NewModal ref="modal" :header="formatMessage(messages.header)" max-width="544px" no-padding>
		<div class="grid grid-cols-[1fr_auto] gap-2.5 h-[154px] px-7 pt-4 pb-1 pr-9">
			<div class="flex flex-col gap-2.5 items-start justify-center h-min mt-5">
				<div class="font-semibold text-xl text-contrast">
					{{ formatMessage(messages.descriptionHeader) }}
				</div>
				<div class="text-secondary leading-6">
					{{ formatMessage(messages.description) }}
				</div>
			</div>
			<div class="relative h-full w-[96px] overflow-hidden mx-3">
				<div class="absolute top-0 left-0 z-0 w-full flex grow-0 flex-col items-end p-0">
					<img :src="steveImage" alt="" class="self-stretch" />
				</div>
				<div
					class="absolute left-0 bottom-0 z-10 order-1 h-6 w-[120px] shrink-0 grow-0 bg-[linear-gradient(180deg,rgba(39,41,46,0)_0%,#27292E_80%,#27292E_100%)]"
				></div>
			</div>
		</div>

		<div class="flex flex-col gap-6 px-6 pb-6">
			<div class="grid grid-cols-2 gap-2">
				<ButtonLink href="https://support.modrinth.com" @click="modal?.hide()">
					<MessagesSquareIcon />
					{{ formatMessage(messages.getSupport) }}
				</ButtonLink>
				<Button type="colored" color="brand" :disabled="loadingSignIn" @click="signIn">
					<SpinnerIcon v-if="loadingSignIn" class="animate-spin" />
					<svg
						v-else
						width="20"
						height="20"
						viewBox="0 0 20 20"
						fill="none"
						xmlns="http://www.w3.org/2000/svg"
					>
						<rect width="9.25" height="9.25" fill="black" fill-opacity="0.9" />
						<rect x="10.75" width="9.25" height="9.25" fill="black" fill-opacity="0.9" />
						<rect y="10.75" width="9.25" height="9.25" fill="black" fill-opacity="0.9" />
						<rect x="10.75" y="10.75" width="9.25" height="9.25" fill="black" fill-opacity="0.9" />
					</svg>
					{{ formatMessage(messages.signIn) }}
				</Button>
			</div>
			<p class="m-0 text-center text-sm text-secondary">
				{{ formatMessage(messages.dontHaveAccount) }}
				<a
					class="text-blue font-medium hover:underline"
					href="https://www.minecraft.net/en-us/store/minecraft-java-bedrock-edition-pc"
				>
					{{ formatMessage(messages.getMinecraft) }}
				</a>
			</p>
			<form
				class="flex flex-col gap-2 rounded-xl border border-surface-5 bg-button-bg p-3"
				@submit.prevent="createOffline"
			>
				<label class="text-xs font-semibold text-contrast" for="modal-offline-username">
					{{ formatMessage(messages.offlineHeader) }}
				</label>
				<div class="flex items-center gap-2">
					<input
						id="modal-offline-username"
						v-model="offlineUsername"
						type="text"
						maxlength="16"
						autocomplete="off"
						spellcheck="false"
						:placeholder="formatMessage(messages.offlinePlaceholder)"
						class="min-w-0 flex-1 rounded-lg border border-surface-5 bg-bg px-2.5 py-1.5 text-sm text-contrast outline-none focus:border-brand"
					/>
					<Button type="outlined" :disabled="loadingOffline" native-type="submit">
						<SpinnerIcon v-if="loadingOffline" class="animate-spin" />
						{{ formatMessage(messages.offlineCreate) }}
					</Button>
				</div>
				<p v-if="offlineError" class="m-0 text-xs text-red">{{ offlineError }}</p>
			</form>
		</div>
	</NewModal>
</template>

<script setup lang="ts">
import { MessagesSquareIcon, SpinnerIcon } from '@modrinth/assets'
import { Button, ButtonLink, defineMessages, NewModal, useVIntl } from '@modrinth/ui'
import { ref } from 'vue'

import steveImage from '@/assets/steve-look-up-left.webp'
import { handleSevereError } from '@/composables/use-error.js'
import { injectMinecraftAccounts } from '@/features/minecraft-accounts/context'
import { loginMicrosoft, loginOffline, setDefaultUser } from '@/platform/app-lib/auth/commands'

const { formatMessage } = useVIntl()
const minecraftAccounts = injectMinecraftAccounts()

const messages = defineMessages({
	header: {
		id: 'minecraft-required.header',
		defaultMessage: 'Minecraft required',
	},
	descriptionHeader: {
		id: 'minecraft-required.description-header',
		defaultMessage: 'Sign in to a Microsoft account',
	},
	description: {
		id: 'minecraft-required.description',
		defaultMessage:
			'You need a Microsoft account that owns Minecraft before you can launch and play.',
	},
	getSupport: {
		id: 'minecraft-required.get-support',
		defaultMessage: 'Get support',
	},
	signIn: {
		id: 'minecraft-required.sign-in',
		defaultMessage: 'Sign in to Microsoft',
	},
	dontHaveAccount: {
		id: 'minecraft-required.dont-have-account',
		defaultMessage: 'Don’t have an account?',
	},
	getMinecraft: {
		id: 'minecraft-required.get-minecraft',
		defaultMessage: 'Get Minecraft',
	},
	offlineHeader: {
		id: 'minecraft-required.offline-header',
		defaultMessage: 'Or use a local / offline testing profile (online-mode=false)',
	},
	offlinePlaceholder: {
		id: 'minecraft-required.offline-placeholder',
		defaultMessage: 'Username (3–16 chars)',
	},
	offlineCreate: {
		id: 'minecraft-required.offline-create',
		defaultMessage: 'Use Offline',
	},
	invalidOfflineUsername: {
		id: 'minecraft-required.offline-invalid',
		defaultMessage: 'Use 3–16 ASCII letters, numbers, or underscores.',
	},
})

const OFFLINE_USERNAME_PATTERN = /^[A-Za-z0-9_]{3,16}$/
const modal = ref<InstanceType<typeof NewModal>>()
const loadingSignIn = ref(false)
const offlineUsername = ref('')
const offlineError = ref('')
const loadingOffline = ref(false)

function show() {
	offlineError.value = ''
	modal.value?.show()
}

async function signIn() {
	loadingSignIn.value = true

	try {
		const loggedIn = await loginMicrosoft()
		if (!loggedIn) return

		await setDefaultUser(loggedIn.profile.id)
		await minecraftAccounts.value?.refreshValues()
		modal.value?.hide()
	} catch (error) {
		handleSevereError(error)
	} finally {
		loadingSignIn.value = false
	}
}

async function createOffline() {
	const trimmed = offlineUsername.value.trim()
	if (!OFFLINE_USERNAME_PATTERN.test(trimmed)) {
		offlineError.value = formatMessage(messages.invalidOfflineUsername)
		return
	}
	offlineError.value = ''
	loadingOffline.value = true

	try {
		const created = await loginOffline(trimmed)
		await setDefaultUser(created.profile.id)
		await minecraftAccounts.value?.refreshValues()
		offlineUsername.value = ''
		modal.value?.hide()
	} catch (error) {
		offlineError.value = error instanceof Error ? error.message : String(error)
	} finally {
		loadingOffline.value = false
	}
}

defineExpose({
	show,
})
</script>
