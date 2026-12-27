<script setup>
import { ModrinthApiError } from '@modrinth/api-client'
import {
	ArrowLeftRightIcon,
	CompassIcon,
	ImageIcon,
	PlayIcon,
	PlusIcon,
	RefreshCwIcon,
	SettingsIcon,
	ShirtIcon,
} from '@modrinth/assets'
import {
	Admonition,
	commonMessages,
	createServerInviteHandoff,
	createServerOnboardingFlow,
	defineMessages,
	LoadingBar,
	NotificationPanel,
	PopupNotificationPanel,
	provideFileDownload,
	provideIconCache,
	provideLoadingState,
	provideModalBehavior,
	provideModrinthClient,
	provideNotificationManager,
	providePageContext,
	providePopupNotificationManager,
	provideServerInviteHandoff,
	provideServerOnboardingFlow,
	provideServerPlay,
	TooltipDirective,
	useDebugLogger,
	useHostingIntercom,
	useVIntl,
} from '@modrinth/ui'
import { useQueries, useQuery, useQueryClient } from '@tanstack/vue-query'
import { getVersion } from '@tauri-apps/api/app'
import { convertFileSrc } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { openUrl } from '@tauri-apps/plugin-opener'
import { type } from '@tauri-apps/plugin-os'
import {
	computed,
	defineAsyncComponent,
	defineComponent,
	nextTick,
	onMounted,
	onUnmounted,
	ref,
	watch,
} from 'vue'
import { RouterView, useRoute, useRouter } from 'vue-router'

import { useAppZoom } from '@/app/runtime/use-app-zoom'
import { useRouteLoading } from '@/app/runtime/use-route-loading'
import { useSharedInstanceLockSync } from '@/app/runtime/use-shared-instance-lock-sync'
import RouteScope from '@/app/shell/RouteScope.vue'
import { useSidebarSize } from '@/app/shell/sidebar/sidebar-size'
import AppTitleBar from '@/app/shell/title-bar/index.vue'
import { trackExternalFileDownload } from '@/components/ui/download-manager/external-file-downloads'
import ErrorModal from '@/components/ui/ErrorModal.vue'
import NavButton from '@/components/ui/NavButton.vue'
import SplashScreen from '@/components/ui/SplashScreen.vue'
import { useCheckDisableMouseover } from '@/composables/macCssFix.js'
import { useAppEvent } from '@/composables/use-app-event'
import { useAppSettings } from '@/composables/use-app-settings.ts'
import { useError } from '@/composables/use-error.js'
import { useInstanceMetadataRefresh } from '@/composables/use-instance-metadata-refresh'
import { useTheme } from '@/composables/use-theme.ts'
import { useBrowseRoutePrefetch } from '@/features/browse/use-browse-route-prefetch'
import {
	createInstanceLaunchState,
	provideInstanceLaunchState,
} from '@/features/instances/launch-state'
import { instanceListQueryOptions } from '@/features/instances/queries'
import { maxMemoryQueryOptions } from '@/features/java/queries'
import { provideMinecraftAccounts } from '@/features/minecraft-accounts/context'
import { provideSettingsActions } from '@/features/settings/settings-actions'
import GithubUpdateModal from '@/features/updater/GithubUpdateModal.vue'
import { useGithubUpdater } from '@/features/updater/use-github-updater'
import { check_reachable } from '@/helpers/auth.js'
import { get_user, get_version } from '@/helpers/cache.js'
import { gameSettingsQueryOptions } from '@/helpers/game-options'
import { install_create_modpack_instance, install_get_modpack_preview } from '@/helpers/install'
import { get as getInstance, run } from '@/helpers/instance'
import { get_all as getRunningProcesses } from '@/helpers/process'
import { mergeUrlQuery, parseModrinthLink } from '@/helpers/project-links.ts'
import {
	appSettingsQueryOptions,
	get as getSettings,
	set as setSettings,
} from '@/helpers/settings.ts'
import { debugStartup, traceStartupStep } from '@/helpers/startup-debug'
import { get_opening_command, initialize_state } from '@/helpers/state'
import {
	gameOptionsSyncSourcesQueryOptions,
	globalSyncedOptionsQueryOptions,
	initializedSyncedOptionsQueryOptions,
	syncedServersQueryOptions,
} from '@/helpers/synced-options'
import { syncedPackQueryOptions } from '@/helpers/synced-packs'
import { parse_modrinth_user_link } from '@/helpers/users'
import { getOS, isDev } from '@/helpers/utils.js'
import { setLocale } from '@/i18n.config'
import { createFileDownload } from '@/platform/adapters/file-download'
import { createIconCache } from '@/platform/adapters/icon-cache'
import { startJoinServer, startJoinSingleplayerWorld } from '@/platform/app-lib/worlds/commands'
import { createAppClient } from '@/platform/modrinth-client'
import { showMainWindow } from '@/platform/webview'
import { appUpdateState } from '@/providers/app-update.ts'
import { createContentInstall, provideContentInstall } from '@/providers/content-install'
import { provideAppUpdateDownloadProgress } from '@/providers/download-progress.ts'
import { createServerInstall, provideServerInstall } from '@/providers/server-install'
import { setupProviders } from '@/providers/setup'
import { setupAppEventsProvider } from '@/providers/setup/app-events'
import { setupAuthProvider } from '@/providers/setup/auth'
import { setupAppUserPreferencesProvider } from '@/providers/setup/user-preferences.ts'
import { createBreadcrumbManager, provideBreadcrumbManager } from '@/shared/breadcrumbs'
import { appMessages } from '@/utils/app-messages'

import { AppNotificationManager } from './providers/app-notifications'
import { AppPopupNotificationManager } from './providers/app-popup-notifications'

const AppSidebar = defineAsyncComponent(() => import('@/app/shell/sidebar/index.vue'))
const AppSettingsModal = defineAsyncComponent(
	() => import('@/features/settings/app-settings-modal/index.vue'),
)
const AddServerToInstanceModal = defineAsyncComponent(
	() => import('@/components/ui/install_flow/AddServerToInstanceModal.vue'),
)
const UnknownPackWarningModal = defineAsyncComponent(
	() => import('@/components/ui/install_flow/UnknownPackWarningModal.vue'),
)
const IconEditorModal = defineAsyncComponent(
	() => import('@/components/ui/instance_settings/InstanceIconEditorModal.vue'),
)
const MinecraftAuthErrorModal = defineAsyncComponent(
	() => import('@/components/ui/minecraft-auth-error-modal/MinecraftAuthErrorModal.vue'),
)
const MinecraftRequiredModal = defineAsyncComponent(
	() => import('@/components/ui/minecraft-required-modal/MinecraftRequiredModal.vue'),
)
const InstallToPlayModal = defineAsyncComponent(
	() => import('@/components/ui/modal/InstallToPlayModal.vue'),
)
const ModpackAlreadyInstalledModal = defineAsyncComponent(
	() => import('@/components/ui/modal/ModpackAlreadyInstalledModal.vue'),
)
const UpdateToPlayModal = defineAsyncComponent(
	() => import('@/components/ui/modal/UpdateToPlayModal.vue'),
)
const QuickInstanceSwitcher = defineAsyncComponent(
	() => import('@/components/ui/QuickInstanceSwitcher.vue'),
)
const SharedInstanceInviteHandler = defineAsyncComponent(
	() => import('@/components/ui/shared-instances/shared-instance-invite-handler/index.vue'),
)
const ServerPlayHandler = defineAsyncComponent(() => import('@/features/hosting/play-handler.vue'))
const InstanceActionModals = defineAsyncComponent(
	() => import('@/features/instances/instance-actions/instance-action-modals.vue'),
)
const SharedInstanceLockNotice = defineAsyncComponent(
	() => import('@/features/instances/SharedInstanceLockNotice.vue'),
)
const SharedInstanceModals = defineAsyncComponent(
	() => import('@/features/library/shared-instances/SharedInstanceModals.vue'),
)
const CreationFlowModal = defineAsyncComponent(
	() => import('@modrinth/ui/src/components/flows/creation-flow-modal/index.vue'),
)
const ContentInstallModal = defineAsyncComponent(
	() => import('@modrinth/ui/src/layouts/shared/content-tab/components/modals/ContentInstallModal.vue'),
)
const ContentUpdaterModal = defineAsyncComponent(
	() =>
		import('@modrinth/ui/src/layouts/shared/content-tab/components/modals/content-updater-modal/index.vue'),
)
const ServerOnboardingModal = defineAsyncComponent(
	() => import('@modrinth/ui/src/components/servers/onboarding/index.vue'),
)
const I18nDebugPanel = defineAsyncComponent(
	() => import('@modrinth/ui/src/components/base/I18nDebugPanel.vue'),
)

debugStartup('App setup entered')
const githubUpdater = useGithubUpdater()
const appSettings = useAppSettings()
const appTheme = useTheme()
const router = useRouter()
const route = useRoute()
const { channel: appEventChannel, events: appEvents } = setupAppEventsProvider()
useInstanceMetadataRefresh(appEvents)
const breadcrumbManager = createBreadcrumbManager()
provideBreadcrumbManager(breadcrumbManager)

const APP_LEFT_NAV_WIDTH = '4rem'
const INTERCOM_BUBBLE_DEFAULT_PADDING = 20
const sidebarToggled = ref(true)
watch(
	() => appSettings.toggleSidebar,
	(toggleSidebar) => {
		sidebarToggled.value = !toggleSidebar
	},
)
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
const stateInitialized = computed(
	() => shellReady.value && (!isJavaRoute.value || javaStateInitialized.value),
)
const javaReady = computed(() => isJavaRoute.value && javaStateInitialized.value)
const forceSidebar = computed(
	() =>
		route.path.startsWith('/browse') ||
		route.path.startsWith('/project') ||
		route.path.startsWith('/user'),
)
const sidebarVisible = computed(
	() => javaReady.value && (sidebarToggled.value || forceSidebar.value),
)
const hostingIntercom = useHostingIntercom({
	enabled: computed(() => false),
	appId: '',
	fetchToken: async () => {
		throw new Error('Disabled')
	},
	identityKey: computed(() => 'anonymous'),
	horizontalPadding: computed(() => INTERCOM_BUBBLE_DEFAULT_PADDING),
})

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

const popupNotificationManager = new AppPopupNotificationManager()
providePopupNotificationManager(popupNotificationManager)
const { addPopupNotification } = popupNotificationManager

const tauriApiClient = createAppClient()
provideModrinthClient(tauriApiClient)
const JavaRuntimeHooks = defineComponent({
	name: 'JavaRuntimeHooks',
	setup() {
		useBrowseRoutePrefetch(tauriApiClient)
		useSharedInstanceLockSync()
		return () => null
	},
})
provideServerOnboardingFlow(createServerOnboardingFlow())
provideServerInviteHandoff(createServerInviteHandoff())
provideFileDownload(createFileDownload(tauriApiClient, trackExternalFileDownload))
const iconCache = createIconCache()
provideIconCache(iconCache)
provideInstanceLaunchState(createInstanceLaunchState())
const serverPlayHandler = ref()
const serverPlay = {
	async play(target) {
		if (!serverPlayHandler.value) throw new Error('Server play handler is not ready.')
		await serverPlayHandler.value.play(target)
	},
}
provideServerPlay(serverPlay)
const { animatedWidth: animatedSidebarWidth } = useSidebarSize(false)
const sidebarWidthPx = computed(() => `${animatedSidebarWidth.value}px`)
const offline = ref(!navigator.onLine)
function handleOffline() {
	offline.value = true
}
function handleOnline() {
	offline.value = false
}
window.addEventListener('offline', handleOffline)
window.addEventListener('online', handleOnline)

const showAd = computed(() => false)
const adConsentAvailable = computed(() => false)
providePageContext({
	hierarchicalSidebarAvailable: ref(true),
	showAds: showAd,
	adConsentAvailable,
	floatingActionBarOffsets: {
		left: ref(APP_LEFT_NAV_WIDTH),
		right: computed(() => (sidebarVisible.value ? sidebarWidthPx.value : '0px')),
	},
	intercomBubble: hostingIntercom.intercomBubble,
	featureFlags: {
		serverRamAsBytesAlwaysOn: computed(() =>
			appSettings.getFeatureFlag('server_ram_as_bytes_always_on'),
		),
	},
	openExternalUrl: (url) => void openUrl(url),
})
provideModalBehavior({
	noblur: computed(() => !appTheme.advancedRendering),
})

const creationIconEditorModal = ref(null)
const creationGeneratedIcon = ref(null)
const creationIconTarget = ref('creation-flow')

const {
	installationModal,
	unknownPackWarningModal,
	fetchExistingInstanceNames,
	handleCreate,
	handleBrowseModpacks,
	searchProjects,
	getLoaderManifest,
	setModpackAlreadyInstalledModal,
	handleModpackDuplicateCreateAnyway,
	handleModpackDuplicateGoToInstance,
	onboardingChecklist,
	tags,
} = setupProviders(
	tauriApiClient,
	notificationManager,
	popupNotificationManager,
	appEvents,
	(iconPath) =>
		creationGeneratedIcon.value?.path === iconPath ? creationGeneratedIcon.value.config : null,
)

async function randomizeCreationIcon() {
	const generated = await creationIconEditorModal.value?.randomizeAndSave()
	if (!generated) return null

	creationGeneratedIcon.value = { path: generated.iconPath, config: generated.config }
	return {
		path: generated.iconPath,
		previewUrl: convertFileSrc(generated.iconPath),
	}
}

function customizeCreationIcon() {
	creationIconTarget.value = 'creation-flow'
	creationIconEditorModal.value?.show()
}

function customizeContentInstallIcon() {
	creationIconTarget.value = 'content-install'
	creationIconEditorModal.value?.show()
}

function onCreationIconSaved(iconPath, config) {
	creationGeneratedIcon.value = { path: iconPath, config }
	if (creationIconTarget.value === 'content-install') {
		modInstallModal.value?.setIcon(iconPath, convertFileSrc(iconPath))
		return
	}

	const context = installationModal.value?.ctx
	if (!context) return

	context.instanceIcon.value = null
	context.instanceIconUrl.value = convertFileSrc(iconPath)
	context.instanceIconPath.value = iconPath
}

const displayedServerInviteNotifications = new Set()
const serverInvitePopupNotificationIds = new Set()
const liveNotificationGeneration = 0
const liveNotificationsEnabled = false

const os = ref('')
const isDevEnvironment = ref(false)

const globalSyncedOptionsQuery = useQuery({
	...globalSyncedOptionsQueryOptions(),
	enabled: javaReady,
})
useQueries({
	queries: computed(() =>
		[
			appSettingsQueryOptions(),
			instanceListQueryOptions(),
			maxMemoryQueryOptions(),
			gameSettingsQueryOptions(),
			initializedSyncedOptionsQueryOptions(),
			gameOptionsSyncSourcesQueryOptions(),
			syncedServersQueryOptions(),
			syncedPackQueryOptions('resourcepack'),
			syncedPackQueryOptions('datapack'),
		].map((options) => ({
			...options,
			enabled: javaReady.value && options.enabled !== false,
		})),
	),
})

const criticalErrorMessage = ref()

const isMaximized = ref(false)
const isFullscreen = ref(false)

watch([os, isFullscreen], ([osName, fullscreen]) => {
	document.documentElement.classList.toggle('mac-traffic-lights', osName === 'MacOS' && !fullscreen)
})

const authUnreachableDebug = useDebugLogger('AuthReachableChecker')
const authServerQuery = useQuery({
	queryKey: ['authServerReachability'],
	queryFn: async () => {
		await check_reachable()
		authUnreachableDebug('Auth servers are reachable')
		return true
	},
	refetchInterval: 5 * 60 * 1000, // 5 minutes
	retry: false,
	refetchOnWindowFocus: false,
	enabled: javaReady,
})

const authUnreachable = computed(() => {
	if (authServerQuery.isError.value && !authServerQuery.isLoading.value) {
		console.warn('Failed to reach auth servers', authServerQuery.error.value)
		return true
	}
	return false
})

let unlistenEditMenu
let unlistenResize
let isUnmounted = false

function handleEditMenuAction(action) {
	const event = new CustomEvent(`edit-menu:${action}`, { cancelable: true })
	if (document.dispatchEvent(event)) document.execCommand(action)
}

async function syncRunningProcessHibernation() {
	try {
		const processes = await getRunningProcesses()
		const running = Array.isArray(processes) && processes.length > 0
		document.documentElement.dataset.javaRunning = running ? '1' : '0'
	} catch {
		document.documentElement.dataset.javaRunning = '0'
	}
	document.documentElement.classList.toggle(
		'game-running-hibernated',
		document.documentElement.dataset.javaRunning === '1' ||
			document.documentElement.dataset.bedrockRunning === '1',
	)
}

useAppEvent(
	'process',
	() => {
		if (javaStateInitialized.value) {
			void syncRunningProcessHibernation()
		}
	},
	appEvents,
)

onMounted(async () => {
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
	} catch (error) {
		handleError(error)
	}

	await useCheckDisableMouseover()

	document.querySelector('body').addEventListener('click', handleClick)
	document.querySelector('body').addEventListener('auxclick', handleAuxClick)
	document.querySelector('body').addEventListener('contextmenu', handleContextMenu)

	checkUpdates()
})

onUnmounted(async () => {
	isUnmounted = true
	window.removeEventListener('offline', handleOffline)
	window.removeEventListener('online', handleOnline)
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

const { formatMessage } = useVIntl()

const messages = defineMessages({
	warning: { id: 'app.notification.warning', defaultMessage: 'Warning' },
	updateDownloadMissingVersion: {
		id: 'app.update.download-error.missing-version',
		defaultMessage: 'Failed to download update: no version available',
	},
	updateInstalledToastTitle: {
		id: 'app.update.complete-toast.title',
		defaultMessage: 'Version {version} was successfully installed!',
	},
	updateInstalledToastText: {
		id: 'app.update.complete-toast.text',
		defaultMessage: 'Click here to view the changelog.',
	},
	authUnreachableHeader: {
		id: 'app.auth-servers.unreachable.header',
		defaultMessage: 'Cannot reach authentication servers',
	},
	authUnreachableBody: {
		id: 'app.auth-servers.unreachable.body',
		defaultMessage:
			'Minecraft authentication servers may be down right now. Check your internet connection and try again later.',
	},
	home: {
		id: 'app.nav.home',
		defaultMessage: 'Home',
	},
	screenshots: {
		id: 'app.nav.screenshots',
		defaultMessage: 'Screenshots',
	},
	createNewInstance: {
		id: 'app.nav.create-new-instance',
		defaultMessage: 'Create new instance',
	},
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

async function setupApp() {
	tags.initialize()
	const [, settings] = await Promise.all([
		traceStartupStep('Initialize onboarding checklist', () => onboardingChecklist.initialize()),
		traceStartupStep('Read startup settings', getSettings),
	])
	const {
		native_decorations,
		theme,
		locale,
		hide_nametag_skins_page,
		advanced_rendering,
		app_zoom,
		toggle_sidebar,
		sync_theme_across_devices,
		sync_behavior_across_devices,
		sync_features_across_devices,
		show_files_tab_in_instances,
		show_worlds_tab_in_instances,
		show_screenshots_tab_in_instances,
		show_skin_selector_in_sidebar,
		refocus_on_game_close,
		compact_instance_cards,
		show_play_time,
		warn_on_unknown_modpacks,
		skip_non_essential_warnings,
		show_jump_in,
		always_show_copy_details,
		hide_installed_modpacks,
		advanced_filters_collapsed,
		dismissed_photosensitivity_filter_warning,
		friends_active_collapsed,
		friends_online_collapsed,
		friends_offline_collapsed,
		friends_pending_collapsed,
		friends_requests_collapsed,
		developer_mode,
		feature_flags,
		pending_update_toast_for_version,
	} = settings

	if (locale) {
		await traceStartupStep('Apply startup locale', () => setLocale(locale))
	}

	appSettings.appZoom = app_zoom
	Object.assign(appSettings.featureFlags, feature_flags)
	appSettings.nativeDecorations = native_decorations
	const currentOs = os.value || (await getOS())
	if (currentOs !== 'MacOS') {
		await traceStartupStep('Apply window decorations', () =>
			getCurrentWindow().setDecorations(native_decorations),
		)
	}

	appTheme.preferred = theme
	appTheme.advancedRendering = advanced_rendering
	appTheme.syncAcrossDevices = sync_theme_across_devices
	appSettings.syncBehaviorAcrossDevices = sync_behavior_across_devices
	appSettings.syncFeaturesAcrossDevices = sync_features_across_devices
	appSettings.hideNametagSkinsPage = hide_nametag_skins_page
	appSettings.toggleSidebar = toggle_sidebar
	appSettings.showFilesTabInInstances = show_files_tab_in_instances
	appSettings.showWorldsTabInInstances = show_worlds_tab_in_instances
	appSettings.showScreenshotsTabInInstances = show_screenshots_tab_in_instances
	appSettings.showSkinSelectorInSidebar = show_skin_selector_in_sidebar
	appSettings.refocusOnGameClose = refocus_on_game_close
	appSettings.compactInstanceCards = compact_instance_cards
	appSettings.showPlayTime = show_play_time
	appSettings.warnOnUnknownModpacks = warn_on_unknown_modpacks
	appSettings.skipNonEssentialWarnings = skip_non_essential_warnings
	appSettings.showJumpIn = show_jump_in
	appSettings.alwaysShowCopyDetails = always_show_copy_details
	appSettings.hideInstalledModpacks = hide_installed_modpacks
	appSettings.advancedFiltersCollapsed = advanced_filters_collapsed
	appSettings.dismissedPhotosensitivityFilterWarning = dismissed_photosensitivity_filter_warning
	appSettings.friendsActiveCollapsed = friends_active_collapsed
	appSettings.friendsOnlineCollapsed = friends_online_collapsed
	appSettings.friendsOfflineCollapsed = friends_offline_collapsed
	appSettings.friendsPendingCollapsed = friends_pending_collapsed
	appSettings.friendsRequestsCollapsed = friends_requests_collapsed
	appSettings.devMode = developer_mode
	debugStartup('App state initialized')

	traceStartupStep('Read opening command', get_opening_command).then(handleCommand)

	if (pending_update_toast_for_version !== null) {
		const settings = await traceStartupStep(
			'Read settings to clear update notification',
			getSettings,
		)
		settings.pending_update_toast_for_version = null
		await traceStartupStep('Clear update notification', () => setSettings(settings))
	}
}

const stateFailed = ref(false)
let backendStateInitialized = false
let javaInitPromise = null

async function ensureJavaInitialized() {
	if (javaStateInitialized.value) return
	if (javaInitPromise) return javaInitPromise

	stateFailed.value = false
	javaInitPromise = (async () => {
		try {
			if (!backendStateInitialized) {
				await traceStartupStep('Initialize backend state', () => initialize_state(appEventChannel))
				backendStateInitialized = true
			}
			await traceStartupStep('Initialize frontend state', setupApp)
			javaStateInitialized.value = true
			await traceStartupStep('Sync running process hibernation', syncRunningProcessHibernation)
			await traceStartupStep('Render initialized app', nextTick)
		} catch (err) {
			javaInitPromise = null
			stateFailed.value = true
			console.error('Failed to initialize app', err)
			error.showError(err, null, false, 'state_init')
		}
	})()

	return javaInitPromise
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

traceStartupStep('Initialize shell', setupShell).catch((err) => {
	stateFailed.value = true
	console.error('Failed to initialize shell', err)
	error.showError(err, null, false, 'state_init')
})

watch(
	isJavaRoute,
	(active) => {
		if (active) {
			void ensureJavaInitialized()
		}
	},
	{ immediate: true },
)

const queryClient = useQueryClient()

const error = useError()
const errorModal = ref()
const minecraftAuthErrorModal = ref()
const minecraftRequiredModal = ref()

const contentInstall = createContentInstall({ router, handleError, appEvents })
provideContentInstall(contentInstall)
const {
	instances: contentInstallInstances,
	loaders: contentInstallAllLoaders,
	compatibleLoaders: contentInstallLoaders,
	gameVersions: contentInstallGameVersions,
	loading: contentInstallLoading,
	defaultTab: contentInstallDefaultTab,
	preferredLoader: contentInstallPreferredLoader,
	preferredGameVersion: contentInstallPreferredGameVersion,
	releaseGameVersions: contentInstallReleaseGameVersions,
	projectInfo: contentInstallProjectInfo,
	handleInstallToInstance,
	handleCreateAndInstall,
	prepareNewInstance,
	handleNavigate: handleContentInstallNavigate,
	handleCancel: handleContentInstallCancel,
	setContentInstallModal,
	setModpackAlreadyInstalledModal: setContentInstallModpackAlreadyInstalledModal,
	handleModpackDuplicateCreateAnyway: handleContentInstallModpackDuplicateCreateAnyway,
	handleModpackDuplicateGoToInstance: handleContentInstallModpackDuplicateGoToInstance,
	setIncompatibilityWarningModal: setContentIncompatibilityWarningModal,
	incompatibilityWarningMode: contentInstallIncompatibilityWarningMode,
	incompatibilityWarningVersions: contentInstallIncompatibilityWarningVersions,
	incompatibilityWarningCurrentGameVersion: contentInstallIncompatibilityWarningCurrentGameVersion,
	incompatibilityWarningCurrentLoader: contentInstallIncompatibilityWarningCurrentLoader,
	incompatibilityWarningProjectType: contentInstallIncompatibilityWarningProjectType,
	incompatibilityWarningProjectIconUrl: contentInstallIncompatibilityWarningProjectIconUrl,
	incompatibilityWarningProjectName: contentInstallIncompatibilityWarningProjectName,
	incompatibilityWarningMessage: contentInstallIncompatibilityWarningMessage,
	incompatibilityWarningInstalling: contentInstallIncompatibilityWarningInstalling,
	handleIncompatibilityWarningInstall: handleContentInstallIncompatibilityWarningInstall,
	handleIncompatibilityWarningCancel: handleContentInstallIncompatibilityWarningCancel,
} = contentInstall

async function prepareCreationProjectInstall(projectId, projectType) {
	if (projectType === 'modpack') {
		await contentInstall.install(
			projectId,
			null,
			null,
			'CreationModalProject',
			undefined,
			(instanceId) => void router.push(`/instance/${encodeURIComponent(instanceId)}`),
		)
		return null
	}

	await prepareNewInstance(projectId)
	const info = contentInstallProjectInfo.value
	if (!info) throw new Error(`Project information is unavailable: '${projectId}'`)

	return {
		projectId,
		title: info.title,
		iconUrl: info.iconUrl,
		link: info.link,
		owner: info.owner,
		compatibleLoaders: [...contentInstallLoaders.value],
		gameVersions: [...contentInstallGameVersions.value],
		releaseGameVersions: new Set(contentInstallReleaseGameVersions.value),
	}
}

const serverInstall = createServerInstall({
	router,
	handleError,
	popupNotificationManager,
	appEvents,
})
provideServerInstall(serverInstall)
const {
	setInstallToPlayModal: setServerInstallToPlayModal,
	setUpdateToPlayModal: setServerUpdateToPlayModal,
	setAddServerToInstanceModal: setServerAddServerToInstanceModal,
	playServerProject,
} = serverInstall

const modInstallModal = ref()
const modpackAlreadyInstalledModal = ref()
const contentInstallModpackAlreadyInstalledModal = ref()
const addServerToInstanceModal = ref()
const incompatibilityWarningModal = ref()
const installToPlayModal = ref()
const sharedInstanceInviteHandler = ref()
const sharedInstanceLockNotice = ref()
const updateToPlayModal = ref()

const appSettingsModal = ref()

const settingsActions = provideSettingsActions({
	openSettings: () => appSettingsModal.value?.show(),
	openFeatureFlags: () => appSettingsModal.value?.showFeatureFlags(),
	openSyncedOptions: () => appSettingsModal.value?.showSyncedOptions(),
	openInstanceDefaults: (tab) => appSettingsModal.value?.showInstanceDefaults(tab),
})

watch(minecraftAuthErrorModal, (modal) => {
	error.setMinecraftAuthErrorModal(modal ?? null)
})

watch(minecraftRequiredModal, (modal) => {
	error.setMinecraftRequiredModal(modal ?? null)
})

watch(incompatibilityWarningModal, (modal) => {
	setContentIncompatibilityWarningModal(modal ?? null)
})

watch(modInstallModal, (modal) => {
	setContentInstallModal(modal ?? null)
})

watch(contentInstallModpackAlreadyInstalledModal, (modal) => {
	setContentInstallModpackAlreadyInstalledModal(modal ?? null)
})

watch(modpackAlreadyInstalledModal, (modal) => {
	setModpackAlreadyInstalledModal(modal ?? null)
})

watch(addServerToInstanceModal, (modal) => {
	setServerAddServerToInstanceModal(modal ?? null)
})

watch(installToPlayModal, (modal) => {
	setServerInstallToPlayModal(modal ?? null)
})

watch(updateToPlayModal, (modal) => {
	setServerUpdateToPlayModal(modal ?? null)
})

const authProvider = setupAuthProvider()
setupAppUserPreferencesProvider(authProvider, notificationManager)

onMounted(() => {
	void showMainWindow()

	error.setErrorModal(errorModal.value)
})

const sidebar = ref(null)
provideMinecraftAccounts(computed(() => sidebar.value?.minecraftAccounts ?? null))

useAppEvent('command', handleCommand, appEvents)
useAppEvent('notification', handleLiveNotification, appEvents)

async function markLiveNotificationRead(notification) {
	try {
		await tauriApiClient.labrinth.notifications_v2.markAsRead(notification.id)
	} catch (error) {
		if (error instanceof ModrinthApiError && error.statusCode === 404) {
			console.warn(`notification ${notification.id} could not be marked as read`, error)
			return
		}
		throw error
	}
}

async function respondToServerInvite(notification, action) {
	const serverId = notification.body?.server_id
	if (typeof serverId !== 'string') {
		throw new Error('Missing server ID for invite notification.')
	}

	await tauriApiClient.request(`/servers/${serverId}/invites/${action}`, {
		api: 'archon',
		version: 1,
		method: 'POST',
	})
	await markLiveNotificationRead(notification)

	return serverId
}

async function acceptServerInviteNotification(notification) {
	try {
		const serverId = await respondToServerInvite(notification, 'accept')
		await router.push(`/hosting/manage/${encodeURIComponent(serverId)}`)
		queryClient.invalidateQueries({ queryKey: ['servers'] })
	} catch (error) {
		handleError(error)
	}
}

async function declineServerInviteNotification(notification) {
	try {
		await respondToServerInvite(notification, 'decline')
	} catch (error) {
		handleError(error)
	}
}

function openServerInviteInviterProfile(inviterName) {
	if (!inviterName) return
	void router.push(`/user/${encodeURIComponent(inviterName)}`)
}

async function handleLiveNotification(notification) {
	if (!liveNotificationsEnabled || !notification?.body || notification.read) return
	if (await sharedInstanceInviteHandler.value?.handleNotification(notification)) return
	if (await sharedInstanceLockNotice.value?.handleNotification(notification)) return

	if (notification.body.type === 'server_invite') {
		if (displayedServerInviteNotifications.has(notification.id)) return

		const generation = liveNotificationGeneration
		displayedServerInviteNotifications.add(notification.id)

		const serverName =
			typeof notification.body.server_name === 'string' ? notification.body.server_name : 'a server'
		const inviterId = notification.body.invited_by
		const invitedBy =
			typeof inviterId === 'string' ? await get_user(inviterId, 'bypass').catch(() => null) : null
		if (generation !== liveNotificationGeneration) return

		const popupNotification = addPopupNotification({
			contentType: 'toast',
			title: serverName,
			type: 'server-invite',
			actorName: invitedBy?.username ?? null,
			actorAvatarUrl: invitedBy?.avatar_url ?? null,
			entityName: serverName,
			autoCloseMs: null,
			onAccept: () => acceptServerInviteNotification(notification),
			onDecline: () => declineServerInviteNotification(notification),
			onOpenActor: () => openServerInviteInviterProfile(invitedBy?.username ?? null),
		})
		serverInvitePopupNotificationIds.add(popupNotification.id)
	}
}

async function handleCommand(e) {
	if (!e) return

	if (e.event === 'RunMRPack') {
		// RunMRPack should directly install a local mrpack given a path
		if (e.path.endsWith('.mrpack')) {
			const location = { type: 'fromFile', path: e.path }
			const preview = await install_get_modpack_preview(location).catch(handleError)
			if (preview?.unknownFile || preview?.externalFilesInModpack.length > 0) {
				const splitPath = e.path.split(/[\\/]/)
				const fileName = splitPath ? splitPath[splitPath.length - 1] : e.path
				unknownPackWarningModal.value?.show(
					() => install_create_modpack_instance(location),
					fileName,
					preview.externalFilesInModpack,
				)
			} else {
				await install_create_modpack_instance(location).catch(handleError)
			}
		}
	} else if (e.event === 'LaunchInstance') {
		const instance = await getInstance(e.id).catch(handleError)
		if (!instance || instance.launch_blocked) return

		if (e.server) {
			await startJoinServer(e.id, e.server).catch(handleError)
		} else if (e.singleplayer_world) {
			await startJoinSingleplayerWorld(e.id, e.singleplayer_world).catch(handleError)
		} else {
			await run(e.id).catch(handleError)
		}
	} else if (e.event === 'PlayHostingServer') {
		await serverPlay.play({ serverId: e.server_id, worldId: e.world_id }).catch(handleError)
	} else if (e.event === 'InstallSharedInstanceInvite') {
		await sharedInstanceInviteHandler.value?.installFromInviteId(e.invite_id)
	} else if (e.event === 'InstallServer') {
		await router.push(`/project/${e.id}`)
		await playServerProject(e.id).catch(handleError)
	} else if (e.event === 'InstallVersion') {
		const version = await get_version(e.id, 'must_revalidate').catch(handleError)
		if (version) {
			await contentInstall
				.install(version.project_id, version.id, null, 'URLConfirmModal', undefined, undefined, {
					showProjectInfo: true,
				})
				.catch(handleError)
		}
	} else {
		await contentInstall
			.install(e.id, null, null, 'URLConfirmModal', undefined, undefined, { showProjectInfo: true })
			.catch(handleError)
	}
}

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

async function openModrinthProjectLinkInApp(parsed) {
	const { slug, pathSuffix, url } = parsed
	const loadToken = loading.begin()
	try {
		const { id } = await tauriApiClient.labrinth.projects_v2.check(slug)
		const query = mergeUrlQuery(route.query, url)
		await router.push({
			path: `/project/${id}${pathSuffix}`,
			query,
			hash: url.hash || undefined,
		})
	} catch (err) {
		if (err instanceof ModrinthApiError && err.statusCode === 404) {
			openUrl(url.href)
		} else {
			handleError(err)
		}
	} finally {
		loading.end(loadToken)
	}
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
				const userPath = parse_modrinth_user_link(target.href)
				const parsed = parseModrinthLink(target.href)
				if (userPath) {
					void router.push(userPath)
				} else if (target.target !== '_blank' && parsed) {
					void openModrinthProjectLinkInApp(parsed)
				} else {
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
	// disables middle click -> new tab
	if (e.button === 1) {
		e.preventDefault()
		// instead do a left click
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
	<JavaRuntimeHooks v-if="javaReady" />
	<SplashScreen v-if="!stateFailed" ref="splashScreen" data-tauri-drag-region />
	<div id="teleports"></div>
	<div
		v-if="shellReady"
		class="app-grid-layout relative"
		:class="{ 'disable-advanced-rendering': !appTheme.advancedRendering }"
		:style="{ '--right-bar-width': sidebarWidthPx }"
	>
		<AppSettingsModal v-if="javaReady" ref="appSettingsModal" />
		<CreationFlowModal
			v-if="javaReady"
			ref="installationModal"
			type="instance"
			show-snapshot-toggle
			:fetch-existing-instance-names="fetchExistingInstanceNames"
			:search-projects="searchProjects"
			:prepare-project-install="prepareCreationProjectInstall"
			:create-project-install="handleCreateAndInstall"
			:get-loader-manifest="getLoaderManifest"
			:randomize-instance-icon="randomizeCreationIcon"
			:customize-instance-icon="customizeCreationIcon"
			@create="handleCreate"
			@browse-modpacks="handleBrowseModpacks"
		/>
		<ServerOnboardingModal
			v-if="javaReady"
			browse-path="/browse/modpack"
			:get-loader-manifest="getLoaderManifest"
			:navigate="(to) => router.push(to)"
			:page-ready="onboardingPageReady"
		/>
		<IconEditorModal
			v-if="javaReady"
			ref="creationIconEditorModal"
			:config="creationGeneratedIcon?.config"
			@saved="onCreationIconSaved"
		/>
		<UnknownPackWarningModal v-if="javaReady" ref="unknownPackWarningModal" />
		<InstanceActionModals v-if="javaReady" ref="instanceActionModals" />
		<SharedInstanceModals v-if="javaReady" ref="sharedInstanceModals" />
		<div
			v-if="javaReady"
			class="app-grid-navbar bg-bg-raised flex flex-col p-[0.5rem] pt-0 gap-[0.25rem] w-[--left-bar-width]"
		>
			<NavButton
				v-tooltip.right="formatMessage(messages.home)"
				to="/java"
				:is-primary="(route) => route.path === '/java'"
			>
				<PlayIcon class="ml-0.5" />
			</NavButton>
			<NavButton
				v-tooltip.right="formatMessage(commonMessages.discoverContentLabel)"
				to="/browse/modpack"
				:is-primary="() => route.path.startsWith('/browse') && !route.query.i && !route.query.sid"
				:is-subpage="
					(route) => route.path.startsWith('/project') && !route.query.i && !route.query.sid
				"
			>
				<CompassIcon />
			</NavButton>
			<NavButton
				v-if="appSettings.showSkinSelectorInSidebar"
				v-tooltip.right="formatMessage(appMessages.skinSelectorLabel)"
				to="/skins"
			>
				<ShirtIcon />
			</NavButton>
			<NavButton
				v-if="globalSyncedOptionsQuery.data.value?.screenshots"
				v-tooltip.right="formatMessage(messages.screenshots)"
				to="/screenshots"
			>
				<ImageIcon />
			</NavButton>
			<suspense>
				<QuickInstanceSwitcher>
					<NavButton
						v-tooltip.right="formatMessage(messages.createNewInstance)"
						:to="() => installationModal?.show()"
						:disabled="offline"
					>
						<PlusIcon />
					</NavButton>
				</QuickInstanceSwitcher>
			</suspense>
			<NavButton
				v-tooltip.right="formatMessage(commonMessages.settingsLabel)"
				:to="settingsActions.openSettings"
			>
				<SettingsIcon />
			</NavButton>
			<NavButton v-tooltip.right="'Switch edition'" class="mt-auto" to="/?switch=1">
				<ArrowLeftRightIcon />
			</NavButton>
		</div>
		<AppTitleBar
			:can-navigate-back="canNavigateBack"
			:can-navigate-forward="canNavigateForward"
			:show-sidebar-toggle="javaReady && !forceSidebar && appSettings.toggleSidebar"
			:sidebar-toggled="sidebarToggled"
			:show-action-bar="javaReady"
			:java-ready="javaReady"
			@toggle-sidebar="sidebarToggled = !sidebarToggled"
		/>
	</div>
	<div
		v-if="shellReady"
		class="app-contents"
		:class="{
			'sidebar-enabled': sidebarVisible,
			'edition-full-bleed': !javaReady,
			'disable-advanced-rendering': !appTheme.advancedRendering,
		}"
		:style="{ '--right-bar-width': sidebarWidthPx }"
	>
		<div class="app-viewport flex-grow router-view">
			<div
				class="loading-indicator-container h-8 fixed z-50 pointer-events-none"
				:style="{
					top: 'calc(var(--top-bar-height))',
					left: 'calc(var(--left-bar-width))',
					width: `calc(100% - var(--left-bar-width) - ${sidebarVisible ? sidebarWidthPx : '0px'})`,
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
				:style="{
					width: `calc(100% - ${sidebarVisible ? sidebarWidthPx : '0px'})`,
				}"
			></div>
			<Admonition
				v-if="criticalErrorMessage"
				type="critical"
				:header="criticalErrorMessage.header"
				class="m-6 mb-0"
			>
				<p class="m-0 text-primary">{{ criticalErrorMessage.body ?? '' }}</p>
			</Admonition>
			<Admonition
				v-if="javaReady && authUnreachable"
				type="warning"
				:header="formatMessage(messages.authUnreachableHeader)"
				class="m-6 mb-0"
			>
				{{ formatMessage(messages.authUnreachableBody) }}
			</Admonition>
			<RouterView
				v-if="!isJavaRoute || javaStateInitialized"
				v-slot="{ Component, route: viewRoute }"
			>
				<template v-if="Component">
					<Suspense @pending="onSuspensePending" @resolve="onSuspenseResolve">
						<RouteScope :key="viewRoute.matched[0]?.path" :route="viewRoute">
							<component :is="Component"></component>
						</RouteScope>
					</Suspense>
				</template>
			</RouterView>
			<div
				v-else-if="isJavaRoute && !javaStateInitialized && !stateFailed"
				class="flex h-full items-center justify-center gap-3 text-secondary text-sm font-medium"
				role="status"
				aria-live="polite"
			>
				<RefreshCwIcon class="animate-spin w-5 h-5" />
				<span>Initializing Java Edition...</span>
			</div>
		</div>
		<AppSidebar
			v-if="javaReady"
			ref="sidebar"
			:show-ad="showAd"
			:visible="sidebarVisible"
			@create-instance="installationModal?.show()"
		/>
	</div>
	<I18nDebugPanel />
	<NotificationPanel
		:has-sidebar="sidebarVisible"
		:style="{ '--right-bar-width': sidebarWidthPx }"
	/>
	<PopupNotificationPanel :has-sidebar="sidebarVisible" />
	<ErrorModal ref="errorModal" />
	<GithubUpdateModal />
	<MinecraftAuthErrorModal v-if="javaReady" ref="minecraftAuthErrorModal" />
	<MinecraftRequiredModal v-if="javaReady" ref="minecraftRequiredModal" />
	<ContentInstallModal
		v-if="javaReady"
		ref="modInstallModal"
		:instances="contentInstallInstances"
		:loaders="contentInstallAllLoaders"
		:compatible-loaders="contentInstallLoaders"
		:game-versions="contentInstallGameVersions"
		:loading="contentInstallLoading"
		:default-tab="contentInstallDefaultTab"
		:preferred-loader="contentInstallPreferredLoader"
		:preferred-game-version="contentInstallPreferredGameVersion"
		:release-game-versions="contentInstallReleaseGameVersions"
		:project-info="contentInstallProjectInfo"
		:randomize-icon="randomizeCreationIcon"
		:customize-icon="customizeContentInstallIcon"
		@install="handleInstallToInstance"
		@create-and-install="handleCreateAndInstall"
		@navigate="handleContentInstallNavigate"
		@cancel="handleContentInstallCancel"
	/>
	<ModpackAlreadyInstalledModal
		v-if="javaReady"
		ref="modpackAlreadyInstalledModal"
		@create-anyway="handleModpackDuplicateCreateAnyway"
		@go-to-instance="handleModpackDuplicateGoToInstance"
	/>
	<AddServerToInstanceModal v-if="javaReady" ref="addServerToInstanceModal" />
	<ContentUpdaterModal
		v-if="javaReady"
		ref="incompatibilityWarningModal"
		:mode="contentInstallIncompatibilityWarningMode"
		:versions="contentInstallIncompatibilityWarningVersions"
		:current-game-version="contentInstallIncompatibilityWarningCurrentGameVersion"
		:current-loader="contentInstallIncompatibilityWarningCurrentLoader"
		current-version-id=""
		:is-app="true"
		:project-type="contentInstallIncompatibilityWarningProjectType"
		:project-icon-url="contentInstallIncompatibilityWarningProjectIconUrl"
		:project-name="contentInstallIncompatibilityWarningProjectName"
		:warning="contentInstallIncompatibilityWarningMessage"
		:action-loading="contentInstallIncompatibilityWarningInstalling"
		@update="handleContentInstallIncompatibilityWarningInstall"
		@cancel="handleContentInstallIncompatibilityWarningCancel"
	/>
	<ModpackAlreadyInstalledModal
		v-if="javaReady"
		ref="contentInstallModpackAlreadyInstalledModal"
		@create-anyway="handleContentInstallModpackDuplicateCreateAnyway"
		@go-to-instance="handleContentInstallModpackDuplicateGoToInstance"
	/>
	<ServerPlayHandler v-if="javaReady" ref="serverPlayHandler" />
	<SharedInstanceInviteHandler v-if="javaReady" ref="sharedInstanceInviteHandler" />
	<SharedInstanceLockNotice v-if="javaReady" ref="sharedInstanceLockNotice" />
	<InstallToPlayModal v-if="javaReady" ref="installToPlayModal" :show-external-warnings="false" />
	<UpdateToPlayModal v-if="javaReady" ref="updateToPlayModal" :show-external-warnings="false" />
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
	/*z-index: 0; */
	background-color: var(--color-raised-bg);
	height: 100vh;
}

.app-grid-navbar {
	grid-area: nav;
	min-height: 0;
	position: relative;
	z-index: 2;

	& > :deep(*) {
		flex-shrink: 0;
	}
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
	/* transition: grid-template-columns 0.4s ease-in-out; */

	&.sidebar-enabled {
		grid-template-columns: 1fr var(--right-bar-width);
	}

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

@keyframes pop {
	0% {
		scale: 0.5;
	}
	50% {
		opacity: 0.5;
	}
	100% {
		scale: 1.5;
	}
}

@media (prefers-reduced-motion: no-preference) {
	.nav-button-animated-enter-active {
		transition: all 0.5s cubic-bezier(0.15, 1.4, 0.64, 0.96);
	}

	.nav-button-animated-leave-active {
		transition: all 0.25s ease;
	}

	.nav-button-animated-enter-active {
		position: relative;
	}

	.nav-button-animated-enter-active::before {
		content: '';
		inset: 0;
		border-radius: 100vw;
		background-color: var(--color-brand-highlight);
		position: absolute;
		animation: pop 0.5s ease-in forwards;
		opacity: 0;
	}

	.nav-button-animated-enter-from {
		scale: 0.5;
		translate: -2rem 0;
		opacity: 0;
	}

	.nav-button-animated-leave-to {
		scale: 0.75;
		opacity: 0;
	}

	.fade-enter-active {
		transition: 0.25s ease-in-out;
	}

	.fade-enter-from {
		opacity: 0;
	}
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
