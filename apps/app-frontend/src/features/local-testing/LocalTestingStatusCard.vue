<script setup lang="ts">
import { CheckIcon, CopyIcon } from '@modrinth/assets'
import { computed, onUnmounted, ref } from 'vue'

import {
	getDefaultUser,
	getUsers,
	type MinecraftCredential,
} from '@/platform/app-lib/auth/commands'

const accounts = ref<MinecraftCredential[]>([])
const defaultUserId = ref<string | undefined>()
const copied = ref(false)
let copyTimer: ReturnType<typeof setTimeout> | undefined

async function refresh() {
	try {
		const [activeId, list] = await Promise.all([getDefaultUser(), getUsers()])
		defaultUserId.value = activeId
		accounts.value = Array.isArray(list) ? list : []
	} catch {
		defaultUserId.value = undefined
		accounts.value = []
	}
}

const activeAccount = computed(() =>
	accounts.value.find((account) => account.profile.id === defaultUserId.value),
)

const modeLabel = computed(() => {
	if (!activeAccount.value) return 'No profile'
	return activeAccount.value.is_offline ? 'LOCAL OFFLINE' : 'MICROSOFT'
})

const shortUuid = computed(() => activeAccount.value?.profile.id ?? '—')

async function copyUuid() {
	const uuid = activeAccount.value?.profile.id
	if (!uuid || !navigator.clipboard) return
	try {
		await navigator.clipboard.writeText(uuid)
		copied.value = true
		if (copyTimer) clearTimeout(copyTimer)
		copyTimer = setTimeout(() => {
			copied.value = false
		}, 1800)
	} catch {
		copied.value = false
	}
}

onUnmounted(() => {
	if (copyTimer) clearTimeout(copyTimer)
})

defineExpose({ refresh })
await refresh()
</script>

<template>
	<section class="flex flex-col gap-3 px-4 py-2">
		<div class="flex items-center justify-between gap-2">
			<h3 class="m-0 text-sm font-semibold text-contrast">Local Testing Status</h3>
			<span
				class="rounded px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide"
				:class="
					activeAccount?.is_offline
						? 'bg-brand-highlight text-brand'
						: 'bg-surface-4 text-secondary'
				"
			>
				{{ modeLabel }}
			</span>
		</div>

		<div class="flex flex-col gap-2 rounded-xl border border-surface-5 bg-button-bg p-3">
			<div class="flex items-center justify-between gap-2">
				<span class="text-xs font-medium text-secondary">Active UUID</span>
				<button
					v-if="activeAccount"
					type="button"
					class="inline-flex cursor-pointer items-center gap-1 rounded border border-surface-5 bg-surface-2 px-1.5 py-0.5 text-[11px] font-medium text-contrast transition-colors duration-150 hover:border-brand hover:text-brand"
					@click="copyUuid"
				>
					<CheckIcon v-if="copied" class="size-3 text-brand" aria-hidden="true" />
					<CopyIcon v-else class="size-3" aria-hidden="true" />
					{{ copied ? 'Copied' : 'Copy' }}
				</button>
			</div>
			<code
				class="block break-all rounded-lg bg-bg px-2 py-1.5 font-mono text-[11px] leading-relaxed text-primary"
			>
				{{ shortUuid }}
			</code>
			<div class="grid grid-cols-2 gap-1.5 pt-1">
				<div
					class="flex items-center justify-between rounded-lg border border-surface-5 bg-bg px-2 py-1 text-[11px]"
				>
					<span class="text-secondary">UUID v3</span>
					<span class="font-mono font-semibold text-brand">ON</span>
				</div>
				<div
					class="flex items-center justify-between rounded-lg border border-surface-5 bg-bg px-2 py-1 text-[11px]"
				>
					<span class="text-secondary">API v2</span>
					<span class="font-mono font-semibold text-brand">ON</span>
				</div>
				<div
					class="flex items-center justify-between rounded-lg border border-surface-5 bg-bg px-2 py-1 text-[11px]"
				>
					<span class="text-secondary">Updater</span>
					<span class="font-mono font-semibold text-secondary">OFF</span>
				</div>
				<div
					class="flex items-center justify-between rounded-lg border border-surface-5 bg-bg px-2 py-1 text-[11px]"
				>
					<span class="text-secondary">Telemetry</span>
					<span class="font-mono font-semibold text-secondary">OFF</span>
				</div>
			</div>
		</div>
	</section>
</template>
