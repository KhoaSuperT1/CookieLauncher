<script setup>
import {
	defineMessages,
	LoadingBar,
	NotificationPanel,
	PopupNotificationPanel,
	provideLoadingState,
	provideModalBehavior,
	provideNotificationManager,
	providePopupNotificationManager,
	TooltipDirective,
	useVIntl,
} from '@modrinth/ui'
import { getVersion } from '@tauri-apps/api/app'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { openUrl } from '@tauri-apps/plugin-opener'
import { type } from '@tauri-apps/plugin-os'
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { RouterView, useRoute, useRouter } from 'vue-router'

import { useAppZoom } from '@/app/runtime/use-app-zoom'
import { useRouteLoading } from '@/app/runtime/use-route-loading'
import RouteScope from '@/app/shell/RouteScope.vue'
import AppTitleBar from '@/app/shell/title-bar/index.vue'
import ErrorModal from '@/components/ui/ErrorModal.vue'
import SplashScreen from '@/components/ui/SplashScreen.vue'
import { useCheckDisableMouseover } from '@/composables/macCssFix.js'
import { useAppEvent } from '@/composables/use-app-event'
import { useAppSettings } from '@/composables/use-app-settings.ts'
import { useError } from '@/composables/use-error.js'
import { useTheme } from '@/composables/use-theme.ts'
import GithubUpdateModal from '@/features/updater/GithubUpdateModal.vue'
import { useGithubUpdater } from '@/features/updater/use-github-updater'
import { debugStartup, traceStartupStep } from '@/helpers/startup-debug'
import { getOS, isDev } from '@/helpers/utils.js'
import { showMainWindow } from '@/platform/webview'
import { appUpdateState } from '@/providers/app-update.ts'
import { provideAppUpdateDownloadProgress } from '@/providers/download-progress.ts'
import { setupAppEventsProvider } from '@/providers/setup/app-events'

import { AppNotificationManager } from './providers/app-notifications'
import { AppPopupNotificationManager } from './providers/app-popup-notifications'

const JavaEditionShell = defineAsyncComponent(() => import('@/app/shell/JavaEditionShell.vue'))

debugStartup('App setup entered')
const githubUpdater = useGithubUpdater()
const appSettings = useAppSettings()
const appTheme = useTheme()
const router = useRouter()
const route = useRoute()
const { channel: appEventChannel, events: appEvents } = setupAppEventsProvider()
const { formatMessage } = useVIntl()

const messages = defineMessages({
	warning: { id: 'app.notification.warning', defaultMessage: 'Warning' },
})

const currentEdition = computed(() => {
	if (route.matched.length === 0) {
		const initialPath = window.location.pathname
		if (initialPath === '/' || initialPath === '/index.html') {
			return 'selector'
		}
		if (initialPath.startsWith('/bedrock')) {
			return 'bedrock'
		}
		return 'java'
	}
	return String(route.meta?.edition ?? 'java')
})
const isJavaRoute = computed(() => currentEdition.value === 'java')
const shellReady = ref(false)
const javaStateInitialized = ref(false)
const stateFailed = ref(false)
const stateInitialized = computed(
	() => shellReady.value && (!isJavaRoute.value || javaStateInitialized.value),
)
const sidebarLayout = ref({ visible: false, widthPx: '0px' })
const pendingCommand = ref(null)

let externalLinkHandler = null
function setExternalLinkHandler(handler) {
	externalLinkHandler = handler
}

watch(isJavaRoute, (active) => {
	if (!active) {
		javaStateInitialized.value = false
		sidebarLayout.value = { visible: false, widthPx: '0px' }
	}
})

function onJavaReadyChange(ready) {
	javaStateInitialized.value = ready
}

function onJavaStateFailed(failed) {
	stateFailed.value = failed
}

function onSidebarLayoutChange(layout) {
	sidebarLayout.value = layout
}

const notificationManager = new AppNotificationManager()
provideNotificationManager(notificationManager)
const { handleError, addNotification } = notificationManager
useAppZoom(handleError)

useAppEvent(
	'warning',
	(event) =>
		addNotification({
			title: formatMessage(messages.warning),
			text: event.message,
			type: 'warning',
		}),
	appEvents,
)

useAppEvent(
	'command',
	(e) => {
		if (!e) return
		if (!isJavaRoute.value) {
			pendingCommand.value = e
			void router.push('/java')
		} else if (!javaStateInitialized.value) {
			pendingCommand.value = e
		}
	},
	appEvents,
)

const popupNotificationManager = new AppPopupNotificationManager()
providePopupNotificationManager(popupNotificationManager)

provideModalBehavior({
	noblur: computed(() => !appTheme.advancedRendering),
})

const os = ref('')
const isDevEnvironment = ref(false)
const isMaximized = ref(false)
const isFullscreen = ref(false)

watch([os, isFullscreen], ([osName, fullscreen]) => {
	document.documentElement.classList.toggle('mac-traffic-lights', osName === 'MacOS' && !fullscreen)
})

let unlistenEditMenu
let unlistenResize
let isUnmounted = false

function handleEditMenuAction(action) {
	const event = new CustomEvent(`edit-menu:${action}`, { cancelable: true })
	if (document.dispatchEvent(event)) document.execCommand(action)
}

onMounted(async () => {
	void showMainWindow()
	error.setErrorModal(errorModal.value)

	try {
		const listeners = await Promise.all([
			listen('edit-menu://undo', () => handleEditMenuAction('undo')),
			listen('edit-menu://redo', () => handleEditMenuAction('redo')),
		])
		if (isUnmounted) {
			listeners.forEach((unlisten) => unlisten())
			return
		}
		unlistenEditMenu = () => listeners.forEach((unlisten) => unlisten())
	} catch (err) {
		handleError(err)
	}

	await useCheckDisableMouseover()

	document.querySelector('body').addEventListener('click', handleClick)
	document.querySelector('body').addEventListener('auxclick', handleAuxClick)
	document.querySelector('body').addEventListener('contextmenu', handleContextMenu)

	checkUpdates()
})

onUnmounted(() => {
	isUnmounted = true
	document.querySelector('body').removeEventListener('click', handleClick)
	document.querySelector('body').removeEventListener('auxclick', handleAuxClick)
	document.querySelector('body').removeEventListener('contextmenu', handleContextMenu)
	delete document.documentElement.dataset.javaRunning
	document.documentElement.classList.toggle(
		'game-running-hibernated',
		document.documentElement.dataset.bedrockRunning === '1',
	)
	unlistenEditMenu?.()
	unlistenResize?.()
})

async function setupShell() {
	const [maximized, fullscreen, operatingSystem, dev, osType] = await Promise.all([
		traceStartupStep('Read window maximized state', () => getCurrentWindow().isMaximized()),
		traceStartupStep('Read window fullscreen state', () => getCurrentWindow().isFullscreen()),
		traceStartupStep('Read operating system', getOS),
		traceStartupStep('Read development mode', isDev),
		traceStartupStep('Read operating system type', async () => type()),
		traceStartupStep('Read app version', getVersion),
	])
	isMaximized.value = maximized
	isFullscreen.value = fullscreen
	os.value = operatingSystem
	isDevEnvironment.value = dev

	if (osType === 'macos') {
		document.getElementsByTagName('html')[0].classList.add('mac')
	} else {
		document.getElementsByTagName('html')[0].classList.add('windows')
	}

	shellReady.value = true
	debugStartup('Shell ready')
	void githubUpdater.checkForUpdates()
	await traceStartupStep('Render initialized shell', nextTick)

	const stopResizeListener = await traceStartupStep('Register window resize listener', () =>
		getCurrentWindow().onResized(async () => {
			isMaximized.value = await getCurrentWindow().isMaximized()
			isFullscreen.value = await getCurrentWindow().isFullscreen()
		}),
	)
	if (isUnmounted) {
		stopResizeListener()
	} else {
		unlistenResize = stopResizeListener
	}
}

const {
	loading,
	canNavigateBack,
	canNavigateForward,
	onboardingPageReady,
	onSuspensePending,
	onSuspenseResolve,
} = useRouteLoading({ stateInitialized, stateFailed })
provideLoadingState(loading)

const error = useError()
const errorModal = ref()

traceStartupStep('Initialize shell', setupShell).catch((err) => {
	stateFailed.value = true
	console.error('Failed to initialize shell', err)
	error.showError(err, null, false, 'state_init')
})

const appUpdateDownload = {
	progress: appUpdateState.progress,
	version: ref(),
}
appUpdateState.updatesEnabled.value = false
appUpdateState.availableUpdate.value = null

async function checkUpdates() {
	appUpdateState.updatesEnabled.value = false
	appUpdateState.availableUpdate.value = null
}

function handleClick(e) {
	let target = e.target
	while (target != null) {
		if (target.matches('a')) {
			if (
				target.href &&
				['http://', 'https://', 'mailto:', 'tel:'].some((v) => target.href.startsWith(v)) &&
				!target.classList.contains('router-link-active') &&
				!target.href.startsWith('http://localhost') &&
				!target.href.startsWith('https://tauri.localhost') &&
				!target.href.startsWith('http://tauri.localhost')
			) {
				if (!externalLinkHandler?.(target)) {
					openUrl(target.href)
				}
			}
			e.preventDefault()
			break
		}
		target = target.parentElement
	}
}

function handleAuxClick(e) {
	if (e.button === 1) {
		e.preventDefault()
		const event = new MouseEvent('click', {
			view: window,
			bubbles: true,
			cancelable: true,
		})
		e.target.dispatchEvent(event)
	}
}

function handleContextMenu(event) {
	const target = event.target
	if (target instanceof Element) {
		if (target.closest('img, textarea, [contenteditable="true"]')) return
		const input = target.closest('input')
		if (
			input &&
			!['button', 'checkbox', 'radio', 'submit', 'reset', 'file', 'range'].includes(input.type)
		) {
			return
		}
	}

	const selection = window.getSelection()
	if (
		target instanceof Node &&
		selection &&
		!selection.isCollapsed &&
		selection.containsNode(target, true)
	) {
		return
	}

	event.preventDefault()
}

provideAppUpdateDownloadProgress(appUpdateDownload)
</script>

<template>
	<TooltipDirective />
	<SplashScreen v-if="!stateFailed" ref="splashScreen" data-tauri-drag-region />
	<div id="teleports"></div>
	<template v-if="shellReady">
		<JavaEditionShell
			v-if="isJavaRoute"
			:app-event-channel="appEventChannel"
			:can-navigate-back="canNavigateBack"
			:can-navigate-forward="canNavigateForward"
			:onboarding-page-ready="onboardingPageReady"
			:pending-command="pendingCommand"
			:os="os"
			@java-ready-change="onJavaReadyChange"
			@state-failed="onJavaStateFailed"
			@sidebar-layout-change="onSidebarLayoutChange"
			@suspense-pending="onSuspensePending"
			@suspense-resolve="onSuspenseResolve"
			@command-handled="pendingCommand = null"
			@set-link-handler="setExternalLinkHandler"
		/>
		<template v-else>
			<div
				class="app-grid-layout relative"
				:class="{ 'disable-advanced-rendering': !appTheme.advancedRendering }"
				style="--right-bar-width: 0px"
			>
				<AppTitleBar
					:can-navigate-back="canNavigateBack"
					:can-navigate-forward="canNavigateForward"
					:show-sidebar-toggle="false"
					:sidebar-toggled="false"
					:show-action-bar="false"
					:java-ready="false"
				/>
			</div>
			<div
				class="app-contents edition-full-bleed"
				:class="{ 'disable-advanced-rendering': !appTheme.advancedRendering }"
				style="--right-bar-width: 0px"
			>
				<div class="app-viewport flex-grow router-view">
					<div
						class="loading-indicator-container h-8 fixed z-50 pointer-events-none"
						:style="{
							top: 'calc(var(--top-bar-height))',
							left: 'calc(var(--left-bar-width))',
							width: 'calc(100% - var(--left-bar-width))',
						}"
					>
						<LoadingBar position="absolute" />
					</div>
					<div
						v-if="appSettings.featureFlags.page_path"
						class="absolute bottom-0 left-0 m-2 bg-tooltip-bg text-tooltip-text font-semibold rounded-full px-2 py-1 text-xs z-50"
					>
						{{ route.fullPath }}
					</div>
					<div
						id="background-teleport-target"
						class="absolute h-full -z-10 rounded-tl-[--radius-xl] overflow-hidden"
						style="width: 100%"
					></div>
					<RouterView v-slot="{ Component, route: viewRoute }">
						<template v-if="Component">
							<Suspense @pending="onSuspensePending" @resolve="onSuspenseResolve">
								<RouteScope :key="viewRoute.matched[0]?.path" :route="viewRoute">
									<component :is="Component"></component>
								</RouteScope>
							</Suspense>
						</template>
					</RouterView>
				</div>
			</div>
		</template>
	</template>
	<NotificationPanel
		:has-sidebar="sidebarLayout.visible"
		:style="{ '--right-bar-width': sidebarLayout.widthPx }"
	/>
	<PopupNotificationPanel :has-sidebar="sidebarLayout.visible" />
	<ErrorModal ref="errorModal" />
	<GithubUpdateModal />
</template>

<style scoped>
.app-grid-layout,
.app-contents {
	--top-bar-height: 3rem;
	--left-bar-width: 4rem;
}

.app-grid-layout {
	display: grid;
	grid-template: 'status status' 'nav dummy';
	grid-template-columns: auto 1fr;
	grid-template-rows: auto minmax(0, 1fr);
	position: relative;
	background-color: var(--color-raised-bg);
	height: 100vh;
}

[data-tauri-drag-region-exclude] {
	-webkit-app-region: no-drag;
}

.app-contents {
	position: absolute;
	z-index: 1;
	left: var(--left-bar-width);
	top: var(--top-bar-height);
	right: 0;
	bottom: 0;
	height: calc(100vh - var(--top-bar-height));
	background-color: var(--color-bg);
	border-top-left-radius: var(--radius-xl);

	display: grid;
	grid-template-columns: 1fr 0px;

	&.edition-full-bleed {
		--left-bar-width: 0px;
		border-top-left-radius: 0;
		grid-template-columns: 1fr 0px;
	}

	&.edition-full-bleed::before {
		display: none;
	}

	&.edition-full-bleed .app-viewport {
		scrollbar-gutter: auto;
	}
}

.loading-indicator-container {
	border-top-left-radius: var(--radius-xl);
	overflow: hidden;
}

.disable-advanced-rendering {
	&.app-contents::before {
		box-shadow: none;
	}

	& *,
	& :deep(*) {
		box-shadow: none !important;
		--tw-drop-shadow:;
	}
}

.app-viewport {
	flex-grow: 1;
	height: 100%;
	overflow: auto;
	overflow-x: hidden;
	overscroll-behavior: none;
	scrollbar-gutter: stable;
}

.app-contents::before {
	z-index: 30;
	content: '';
	position: fixed;
	left: var(--left-bar-width);
	top: var(--top-bar-height);
	right: calc(-1 * var(--left-bar-width));
	bottom: calc(-1 * var(--left-bar-width));
	border-radius: var(--radius-xl);
	box-shadow: 1px 1px 15px rgba(0, 0, 0, 0.1) inset;
	border-color: var(--surface-5);
	border-width: 1px;
	border-style: solid;
	pointer-events: none;
}
</style>
<style>
.os-theme-dark,
.os-theme-light {
	--os-handle-bg: var(--color-scrollbar) !important;
	--os-handle-bg-hover: var(--color-scrollbar) !important;
	--os-handle-bg-active: var(--color-scrollbar) !important;
}

.windows {
	.fake-appbar {
		height: 2.5rem !important;
	}

	.info-card {
		right: 22rem;
	}

	.profile-card {
		right: 8rem;
	}
}
</style>
