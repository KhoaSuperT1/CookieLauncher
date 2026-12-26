<template>
	<div class="flex flex-col gap-2">
		<div
			v-if="accounts.length === 0"
			class="card-surface flex flex-col gap-3 bg-button-bg border-surface-5 rounded-xl p-3 shadow-none"
		>
			<span>{{ formatMessage(messages.notSignedIn) }}</span>
			<Button type="colored" color="brand" :disabled="loginDisabled" @click="login()">
				<LogInIcon v-if="!loginDisabled" />
				<SpinnerIcon v-else class="animate-spin" />
				{{ formatMessage(messages.signInToMinecraft) }}
			</Button>
			<Button
				v-if="!showOfflineForm"
				type="outlined"
				:disabled="loginDisabled"
				@click="openOfflineForm"
			>
				<PlusIcon />
				{{ formatMessage(messages.addOfflineProfile) }}
			</Button>
		</div>
		<TeleportOverflowMenu
			v-else
			:label="formatMessage(commonMessages.switchAccountButton)"
			:options="menuOptions"
			:icon-only="false"
			type="quiet"
			placement="bottom"
			match-trigger-width
			class="card-surface !h-auto w-full !justify-start gap-2 rounded-xl !border border-surface-5 !bg-button-bg !px-3 !py-2 text-left shadow-none"
			@open="open = true"
			@close="open = false"
		>
			<Avatar size="36px" :src="selectedAccount ? avatarUrl : STEVE_HEAD" />
			<span class="flex w-full min-w-0 flex-col items-start">
				<span class="w-full truncate text-left text-contrast">{{
					selectedAccount ? selectedAccount.profile.name : formatMessage(messages.selectAccount)
				}}</span>
				<span class="flex items-center gap-1.5 text-xs font-normal text-secondary">
					<span>{{
						selectedAccount?.is_offline
							? formatMessage(messages.offlineAccount)
							: formatMessage(messages.minecraftAccount)
					}}</span>
					<span
						v-if="selectedAccount?.is_offline"
						class="rounded bg-brand-highlight px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-brand"
					>
						LOCAL
					</span>
				</span>
			</span>
			<ChevronDownIcon
				class="ml-auto shrink-0 text-secondary transition-transform duration-150"
				:class="{ 'rotate-180': open }"
				aria-hidden="true"
			/>
			<template v-for="account in accounts" :key="account.profile.id" #[accountOptionId(account)]>
				<Avatar :src="getAccountAvatarUrl(account)" size="24px" />
				<span class="truncate">{{ account.profile.name }}</span>
				<span
					v-if="account.is_offline"
					class="ml-auto shrink-0 rounded bg-brand-highlight px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-brand"
				>
					OFFLINE
				</span>
			</template>
		</TeleportOverflowMenu>

		<form
			v-if="showOfflineForm"
			class="card-surface flex flex-col gap-2 rounded-xl border border-surface-5 bg-button-bg p-3 shadow-none"
			@submit.prevent="submitOfflineProfile"
		>
			<label class="text-xs font-semibold text-contrast" for="offline-username-input">
				{{ formatMessage(messages.offlineUsernameLabel) }}
			</label>
			<input
				id="offline-username-input"
				v-model="offlineUsername"
				type="text"
				maxlength="16"
				autocomplete="off"
				spellcheck="false"
				:placeholder="formatMessage(messages.offlineUsernamePlaceholder)"
				class="w-full rounded-lg border border-surface-5 bg-bg px-2.5 py-1.5 text-sm text-contrast outline-none focus:border-brand"
			/>
			<p v-if="offlineError" class="m-0 text-xs text-red">{{ offlineError }}</p>
			<div class="flex items-center justify-end gap-2">
				<Button type="quiet" size="sm" @click="closeOfflineForm">
					{{ formatMessage(messages.cancel) }}
				</Button>
				<Button
					type="colored"
					color="brand"
					size="sm"
					:disabled="offlineSubmitting"
					native-type="submit"
				>
					<SpinnerIcon v-if="offlineSubmitting" class="animate-spin" />
					{{ formatMessage(messages.createOfflineProfile) }}
				</Button>
			</div>
		</form>
	</div>
</template>

<script setup lang="ts">
import { ChevronDownIcon, LogInIcon, PlusIcon, SpinnerIcon, XIcon } from '@modrinth/assets'
import {
	Avatar,
	Button,
	type ButtonMenuOption,
	commonMessages,
	defineMessages,
	injectNotificationManager,
	TeleportOverflowMenu,
	useVIntl,
} from '@modrinth/ui'
import type { Ref } from 'vue'
import { computed, onUnmounted, ref } from 'vue'

import { useAppEvent } from '@/composables/use-app-event'
import { handleSevereError } from '@/composables/use-error.js'
import type { Skin } from '@/helpers/skins'
import { get_available_skins } from '@/helpers/skins'
import {
	getDefaultUser,
	getUsers,
	loginMicrosoft,
	loginOffline,
	type MinecraftCredential,
	removeUser,
	setDefaultUser,
} from '@/platform/app-lib/auth/commands'
import { renderSkinHead } from '@/platform/app-lib/skins/commands'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()

const emit = defineEmits<{
	change: []
}>()

const STEVE_HEAD =
	"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8' shape-rendering='crispEdges'%3E%3Crect width='8' height='8' fill='%2327211C'/%3E%3Crect x='1' y='1' width='6' height='6' fill='%23F59E0B'/%3E%3Crect x='2' y='2' width='1' height='1' fill='%231B1714'/%3E%3Crect x='5' y='2' width='1' height='1' fill='%231B1714'/%3E%3Crect x='3' y='4' width='2' height='1' fill='%23453A30'/%3E%3Crect x='2' y='5' width='1' height='1' fill='%2327211C'/%3E%3Crect x='5' y='5' width='1' height='1' fill='%2327211C'/%3E%3C/svg%3E"
const OFFLINE_USERNAME_PATTERN = /^[A-Za-z0-9_]{3,16}$/

const accounts: Ref<MinecraftCredential[]> = ref([])
const open = ref(false)
const showOfflineForm = ref(false)
const offlineUsername = ref('')
const offlineError = ref('')
const offlineSubmitting = ref(false)

const loginDisabled = ref(false)
const defaultUser = ref<string | undefined>()
const equippedSkin = ref<Skin | null>(null)
const equippedHeadUrl = ref<string>()
let headRequest = 0
let skinRequest = 0

async function updateHeadUrl(skin: Skin | null) {
	const request = ++headRequest
	equippedHeadUrl.value = undefined
	if (!skin) return
	const url = await renderSkinHead(skin)
	if (request === headRequest) equippedHeadUrl.value = url
}

onUnmounted(() => {
	headRequest++
	skinRequest++
})

async function refreshAccounts() {
	defaultUser.value = await getDefaultUser().catch(handleError)
	const userList = await getUsers().catch(handleError)
	accounts.value = Array.isArray(userList) ? [...userList] : []
	accounts.value.sort((a, b) => (a.profile?.name ?? '').localeCompare(b.profile?.name ?? ''))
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

async function refreshValues() {
	await refreshAccounts()
	await refreshEquippedSkin()
}

async function setEquippedSkin(skin: Skin) {
	skinRequest++
	equippedSkin.value = skin

	try {
		await updateHeadUrl(skin)
	} catch (error) {
		console.warn('Failed to get head render for equipped skin:', error)
	}
}

function setLoginDisabled(value: boolean) {
	loginDisabled.value = value
}

function openOfflineForm() {
	offlineError.value = ''
	showOfflineForm.value = true
}

function closeOfflineForm() {
	showOfflineForm.value = false
	offlineUsername.value = ''
	offlineError.value = ''
}

async function submitOfflineProfile() {
	const trimmed = offlineUsername.value.trim()
	if (!OFFLINE_USERNAME_PATTERN.test(trimmed)) {
		offlineError.value = formatMessage(messages.invalidOfflineUsername)
		return
	}
	offlineError.value = ''
	offlineSubmitting.value = true
	try {
		const created = await loginOffline(trimmed)
		closeOfflineForm()
		await setAccount(created)
	} catch (error) {
		offlineError.value = error instanceof Error ? error.message : String(error)
	} finally {
		offlineSubmitting.value = false
	}
}

defineExpose({
	refreshValues,
	setEquippedSkin,
	setLoginDisabled,
	login,
	loginDisabled,
})

await refreshAccounts()
void refreshEquippedSkin()

const selectedAccount = computed(() =>
	accounts.value.find((account) => account.profile.id === defaultUser.value),
)

const avatarUrl = computed(() => {
	if (equippedSkin.value?.texture_key) {
		const cachedUrl = equippedHeadUrl.value
		if (cachedUrl) {
			return cachedUrl
		}
		if (selectedAccount.value?.is_offline) {
			return STEVE_HEAD
		}
		return `https://mc-heads.net/avatar/${equippedSkin.value.texture_key}/128`
	}
	if (selectedAccount.value?.is_offline) {
		return STEVE_HEAD
	}
	if (selectedAccount.value?.profile?.id) {
		return `https://mc-heads.net/avatar/${selectedAccount.value.profile.id}/128`
	}
	return STEVE_HEAD
})

function isSelected(account: MinecraftCredential) {
	return selectedAccount.value?.profile.id === account.profile.id
}

function accountOptionId(account: MinecraftCredential) {
	return `account-${account.profile.id}`
}

const menuOptions = computed<ButtonMenuOption[]>(() => [
	...accounts.value.map((account) => ({
		id: accountOptionId(account),
		label: account.profile.name,
		selected: isSelected(account),
		action: () => {
			if (!isSelected(account)) void setAccount(account)
		},
		trailingAction: {
			label: formatMessage(messages.removeAccount),
			icon: XIcon,
			color: 'red' as const,
			action: () => void logout(account.profile.id),
		},
	})),
	{ type: 'divider' },
	{
		id: 'add-account',
		label: formatMessage(messages.addAccount),
		icon: PlusIcon,
		disabled: loginDisabled.value,
		action: () => void login(),
	},
	{
		id: 'add-offline-profile',
		label: formatMessage(messages.addOfflineProfile),
		icon: PlusIcon,
		disabled: loginDisabled.value,
		action: () => openOfflineForm(),
	},
])

function getAccountAvatarUrl(account: MinecraftCredential) {
	if (
		account.profile.id === selectedAccount.value?.profile?.id &&
		equippedSkin.value?.texture_key
	) {
		const cachedUrl = equippedHeadUrl.value
		if (cachedUrl) {
			return cachedUrl
		}
	}
	if (account.is_offline) {
		return STEVE_HEAD
	}
	return `https://mc-heads.net/avatar/${account.profile.id}/128`
}

async function setAccount(account: MinecraftCredential) {
	defaultUser.value = account.profile.id
	await setDefaultUser(account.profile.id).catch(handleError)
	await refreshValues()
	emit('change')
}

async function login() {
	loginDisabled.value = true
	const loggedIn = await loginMicrosoft().catch(handleSevereError)

	if (loggedIn) {
		await setAccount(loggedIn)
	}

	loginDisabled.value = false
}

async function logout(id: string) {
	await removeUser(id).catch(handleError)
	await refreshValues()
	if (!selectedAccount.value && accounts.value.length > 0) {
		await setAccount(accounts.value[0])
	} else {
		emit('change')
	}
}

useAppEvent('process', async (e) => {
	if (e.event === 'launched') {
		await refreshValues()
	}
})

const messages = defineMessages({
	notSignedIn: {
		id: 'minecraft-account.not-signed-in',
		defaultMessage: 'Not signed in',
	},
	addAccount: {
		id: 'minecraft-account.add-account',
		defaultMessage: 'Add account',
	},
	addOfflineProfile: {
		id: 'minecraft-account.add-offline-profile',
		defaultMessage: 'Add offline profile',
	},
	removeAccount: {
		id: 'minecraft-account.remove-account',
		defaultMessage: 'Remove account',
	},
	selectAccount: {
		id: 'minecraft-account.select-account',
		defaultMessage: 'Select account',
	},
	minecraftAccount: {
		id: 'minecraft-account.label',
		defaultMessage: 'Minecraft account',
	},
	offlineAccount: {
		id: 'minecraft-account.offline-label',
		defaultMessage: 'Local offline profile',
	},
	offlineUsernameLabel: {
		id: 'minecraft-account.offline-username-label',
		defaultMessage: 'Offline username (3–16 chars)',
	},
	offlineUsernamePlaceholder: {
		id: 'minecraft-account.offline-username-placeholder',
		defaultMessage: 'e.g. DevPlayer',
	},
	invalidOfflineUsername: {
		id: 'minecraft-account.offline-username-invalid',
		defaultMessage: 'Use 3–16 ASCII letters, numbers, or underscores.',
	},
	createOfflineProfile: {
		id: 'minecraft-account.create-offline-profile',
		defaultMessage: 'Create profile',
	},
	cancel: {
		id: 'minecraft-account.cancel',
		defaultMessage: 'Cancel',
	},
	signInToMinecraft: {
		id: 'minecraft-account.sign-in',
		defaultMessage: 'Sign in to Minecraft',
	},
})
</script>
