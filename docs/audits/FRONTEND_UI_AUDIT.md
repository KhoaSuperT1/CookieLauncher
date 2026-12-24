# Front-end Architecture Audit & Redesign Blueprint — CookieLauncher (2026)

> **Audit Scope:** Read-only audit on `e:\AI\CookieLauncher` at commit `c4e019d` (upstream `modrinth/code` @ `40db6f5`, 2026).
> **Key Corrections From Actual Source:**
>
> - **Pinia and Vuex do NOT exist** in the app (verified across the entire workspace).
> - **PostHog / Mixpanel / Amplitude / Segment / GA4 do NOT exist** in `apps/app`, `apps/app-frontend`, or `packages/app-lib`. Actual telemetry consists of `@sentry/vue` and `modrinth-app-analytics-sdk`.
> - The **`ariadne`** crate in `packages/app-lib` is **not** telemetry — it powers the Friends WebSocket protocol (`UserStatus`, `ClientToServerMessage`).
> - **`features/updates/new-update-modal`** is actually a Server Sharing promo modal (`ServerSharingUpdateModal`), **not** the app updater.

## 1. Current Front-end Architecture Overview

### 1.1 `apps/app-frontend/src/` Layout & Dependencies

- **Entry files:** `apps/app-frontend/index.html`, `apps/app-frontend/src/main.js`, `apps/app-frontend/src/App.vue` (2,502 lines), `apps/app-frontend/src/routes.js` (171 lines at M1), `apps/app-frontend/src/config.ts`, `apps/app-frontend/src/i18n.config.ts`.
- **New architecture (partially migrated):**
  - `app/runtime/` & `app/shell/` (`RouteScope.vue`, `sidebar/`, `title-bar/`)
  - `platform/` (`dialogs.ts`, `external-links.ts`, `modrinth-client.ts`, `webview.ts`, `adapters/`, and `app-lib/` with 14 `commands.ts` modules: `cache`, `content-groups`, `debug-info`, `files`, `hidden-instances`, `icons`, `install`, `instance-groups`, `instances`, `jre`, `settings`, `shared-instances`, `skins`, `worlds`)
  - `features/` (18 domains: `browse`, `campaigns`, `debug-info`, `friends`, `hosting`, `instances`, `java`, `library`, `minecraft-accounts`, `news`, `onboarding`, `project-creators`, `sandbox`, `servers`, `settings`, `skins`, `updates`, `worlds`)
  - `shared/` (`breadcrumbs/`, `composables/`)
- **Legacy architecture (still large):**
  - `pages/` (`Skins.vue`, `Screenshots.vue`, `User.vue`, `project/`, `instance/`)
  - `components/ui/` (modals, `download-manager/`, `install_flow/`, `instance_settings/`, `app-update-button/`, `SurveyPopup.vue`, `HostingUpdateRequired.vue`, `ErrorModal.vue`, etc.)
  - `helpers/` (**33 files** containing 225 `invoke` calls at M1)
  - `composables/`, `providers/` (10 root files + 11 under `providers/setup/`), `generated/app-events/` (`ts-rs` + Postcard bindings)
- **Workspace dependencies (`apps/app-frontend/package.json:19-22`):**
  - `@modrinth/api-client`: `workspace:^` (aliased to `packages/api-client/src/index.ts` in `apps/app-frontend/vite.config.ts:11,34-37`)
  - `@modrinth/assets`: `workspace:*` (CSS, icons, illustrations, branding)
  - `@modrinth/ui`: `workspace:*` (layouts, modals, buttons, i18n runtime, DI contracts)
  - `@modrinth/utils`: `workspace:*` (deprecated, imported by **13 files** in `apps/app-frontend/src/`)

### 1.2 Tech Stack & State Management (No Pinia / Vuex)

- **Bootstrap (`apps/app-frontend/src/main.js:1-50`):** `createApp(App)` -> `setupErrorReporting(app, router)` -> ties TanStack Query `focusManager` to `getCurrentWindow().onFocusChanged` -> `VueQueryPlugin`, `router` (`createWebHistory()`), `i18nPlugin`, `i18nDebugPlugin`, tooltip & overlayScrollbars directives -> mounts `#app`.
- **Three state layers:**
  1. **Server/backend state:** `@tanstack/vue-query` (`^5.108.4`) with `networkMode: 'always'` for local Tauri commands (`appSettingsQueryOptions`, `instanceListQueryOptions`, `instanceDetailQueryOptions`, `instanceContentQueryOptions`, ...).
  2. **Global reactive singletons:** `useAppSettings()` (`apps/app-frontend/src/composables/use-app-settings.ts:39-74`), `useTheme()` (`apps/app-frontend/src/composables/use-theme.ts:51-139`), `appUpdateState` (`apps/app-frontend/src/providers/app-update.ts:44-56`), `useSidebarSize()` (`apps/app-frontend/src/app/shell/sidebar/sidebar-size.ts:11-34`).
  3. **Dependency Injection (`provide`/`inject`):** `@modrinth/ui` contracts and local providers in `apps/app-frontend/src/providers/`.
- **API client (`apps/app-frontend/src/platform/modrinth-client.ts:1-40`):** `TauriModrinthClient` configured with `AuthFeature`, `NodeAuthFeature`, `PanelVersionFeature`, `VerboseLoggingFeature` (User-Agent rebranded in M6).
- **i18n (`apps/app-frontend/src/i18n.config.ts:1-79`):** `vue-i18n` v10 (`legacy: false`), bundling `en-US` and lazy-loading other locales from `src/locales/` and `packages/ui/src/locales/`.

### 1.3 Tauri IPC Boundary & Coupling (M1 Baseline)

- **Event bus (Rust -> JS):** `Channel<ArrayBuffer>` decoding binary Postcard messages in `apps/app-frontend/src/providers/setup/app-events.ts:1-65` and `app-event-codec.ts`. `AppEvent` (`apps/app-frontend/src/generated/app-events/AppEvent.ts:13`) has 12 variants: `loading`, `process`, `instance`, `instance_groups_changed`, `onboarding_checklist`, `install_job`, `command`, `warning`, `friend`, `notification`, `log`, `ads_consent_required`.
- **Direct `listen()` (`@tauri-apps/api/event`) in only 3 files:** `App.vue:521-522`, `app/shell/sidebar/promotion.vue:54`, `features/settings/syncing/game-settings-modal/use-labels.ts:98`.
- **Total `313` `invoke` / `invoke<T>` calls in `apps/app-frontend/src/` at M1:**
  - `src/helpers/`: **225 calls** (legacy wrapper layer; `helpers/instance.ts` alone held >72)
  - `src/platform/app-lib/*/commands.ts`: **69 calls** (modern typed adapter layer, 14 files)
  - `src/providers/`: **2 calls** (`setup/file-picker.ts:22`, `setup/file-drop.ts:12`)
  - `src/composables/`: **2 calls** (`macCssFix.js:8`, `use-image-thumbnail.ts:24`)
  - **Direct calls inside `.vue` (`15` calls / 3 files — reduced to `0` in M6):**
    1. `apps/app-frontend/src/App.vue`: 2 (`show_window`, `plugin:updater|check`)
    2. `apps/app-frontend/src/pages/instance/files/index.vue`: **10** (`plugin:files|*`)
    3. `apps/app-frontend/src/features/settings/system/resource-management-settings/content-storage.vue`: **3** (`plugin:settings|store_*`)
- **Rust side (`apps/app/src/main.rs:326-359`):** registered **22 API plugins** (`auth`, `mr_auth`, `onboarding_checklist`, `import`, `install`, `instance`, `logs`, `jre`, `metadata`, `minecraft_skins`, `process`, `reports`, `settings`, `shortcuts`, `tags`, `users`, `utils`, `cache`, `files`, `ads`, `friends`, `worlds`) and **10 root commands**. `ads` was disabled in M3.

## 2. Design Tokens & Styling Inventory

- **Build configs:** `apps/app-frontend/vite.config.ts:1-105` (port `1420`, reads CSP from `apps/app/tauri.conf.json`), `apps/app-frontend/tailwind.config.ts:1-21` (uses `packages/tooling-config/tailwind/tailwind-preset.ts:1-271` with `corePlugins: { preflight: false }`), `apps/app-frontend/postcss.config.js:1-6`.
- **CSS entry (`apps/app-frontend/src/assets/stylesheets/global.css:1-184`):** imports `@modrinth/ui/src/styles/tailwind-utilities.css`, `@modrinth/assets/omorphia.css`, Tailwind directives, and (since M6) `cookielauncher-theme.css`.
- **Core tokens (`packages/assets/styles/variables.css:1-447`):** `--surface-1`..`--surface-5` (including `1-5`, `2-5`), `--color-bg`, `--color-raised-bg`, `--color-super-raised-bg`, `--color-button-{bg,border}`, `--color-divider`, `--color-text-{primary,default,tertiary}`, `--color-brand` (upstream: `#00af5c` light / `#1bd96a` dark / `#4d9227` retro), `--color-brand-{highlight,shadow,stroke}`, `--color-accent-contrast`, `--color-ad*`, `--gap-{xs..xl}`, `--radius-{xs..xl}`, `--radius-max`.
- **Layout chrome (`apps/app-frontend/src/App.vue:2324-2327`):** `--top-bar-height: 3rem`, `--left-bar-width: 4rem`, `--right-bar-width` (`300px` or `336px`).
- **External fonts:** `packages/assets/styles/inter.css:1-45` (`https://cdn.modrinth.com/fonts/inter/...`) and `apps/app-frontend/src/assets/stylesheets/global.css:8-38` (`https://cdn.modrinth.com/fonts/minecraft/...`).
- **Theme switcher (`apps/app-frontend/src/composables/use-theme.ts:4-139`):** supports `['dark', 'light', 'oled', 'retro', 'system']` (`retro` gated behind `devMode`), persisted in `localStorage` and backend settings via `${theme}-mode` on `<html>`.
- **Legacy hardcoded color hotspots:**
  - `apps/app-frontend/src/`: minimal (`global.css`, SVGs, `LegacyProjectCard.vue`, `download-manager/index.vue`, `ErrorModal.vue`, `HostingUpdateRequired.vue:82-92`).
  - `packages/ui/src/`: `ProgressBar.vue`, `RadialHeader.vue`, `ButtonFrame.vue`, `TabFrame.vue`, `ScrollFade.vue`, `EmptyState.vue`, `Avatar.vue`, `UserAvatar.vue`, `ProjectCard.vue`, `GameAwardsNomineeCard.vue`, `ServerSharingUpdateModal.vue`, `composables/terminal.ts`, `ColorPicker.vue`, `editor-catalog.ts`.
  - Upstream CSS bug in `packages/assets/styles/classes.css:421-423`: `select { background: #cccccc url(http://dropdown/arrow/url/) ...; }` (overridden in theme layer).

## 3. Screen-by-Screen Component Map (M1 Baseline)

| Screen                | Route(s)                                                                                    | Entry Page File                                                                                                                         | Key Child Components                                                                                                                                                                                                                                                                                                            | State / IPC / M2 & M3 Hook Points                                                                                                                                                                    |
| :-------------------- | :------------------------------------------------------------------------------------------ | :-------------------------------------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Global Shell**      | _(app-wide)_                                                                                | `apps/app-frontend/src/App.vue`                                                                                                         | Left Nav Rail (`Home`, `Browse`, `Skins`, `Screenshots`, **Hosting**, `QuickInstanceSwitcher`, `Settings`, Modrinth account), Top Bar (`title-bar/index.vue`), Right Sidebar (`sidebar/index.vue`: `OnboardingChecklist`, `AccountsCard`, `FriendsList`, `PrideFundraiserBanner`, `NewsSidebar`, `Promotion`), 19 global modals | `AccountsCard` (`features/minecraft-accounts/accounts-card.vue`) updated in M2 to support both Microsoft Premium and Offline profiles; `sidebar/index.vue` updated to always display `AccountsCard`. |
| **Home / Library**    | `/`                                                                                         | `apps/app-frontend/src/features/library/pages/library-page/index.vue`                                                                   | `WelcomeScreen.vue`, `RecentWorldsList`, `LibrarySection`, `ContextMenu`                                                                                                                                                                                                                                                        | `instanceListQueryOptions()`, `useHiddenInstances()`, `useAppSettings()`. `WelcomeScreen` updated with `Welcome to Cookieee` and `cookie-welcome-icon.png`.                                          |
| **Discover / Browse** | `/browse/:projectType`, `/project/:id/*`, `/user/:user/:projectType?`                       | `features/browse/pages/BrowsePage.vue`, `pages/project/Index.vue`, `pages/User.vue`                                                     | `StickyBrowseHeader`, `BrowseInstallHeader`, `BrowsePageLayout`, `BrowseSidebar`, project tabs (`Description`, `Versions`, `Version`, `Gallery`, `Changelog`)                                                                                                                                                                   | `useAppBrowseManager`, `useAppBrowseTargets`, `useBrowseTags`, `get_loader_versions`. Keeps **Modrinth API v2** intact.                                                                              |
| **Secondary Pages**   | `/skins`, `/screenshots`, `/hosting/manage/*`                                               | `pages/Skins.vue`, `pages/Screenshots.vue`, `platform/adapters/hosting/servers-page.vue`, `platform/adapters/hosting/manage/layout.vue` | `SkinPreviewRenderer`, `VirtualSkinSectionList`, `EditSkinModal`; screenshots UI; hosting pages                                                                                                                                                                                                                                 | `/hosting/manage/*` routes removed in M7 to eliminate the final `tally.so` reference from `dist/` without deleting `packages/ui` files.                                                              |
| **Instance Detail**   | `/instance/:id` (`''`, `projects/:type`, `files`, `screenshots`, `worlds`, `logs`, `share`) | `apps/app-frontend/src/pages/instance/layout.vue` (974 lines)                                                                           | `InstancePageHeader`, `NavTabs`, `InstanceAdmonitions`, `InstanceSettingsModal` (9 tabs)                                                                                                                                                                                                                                        | `instanceDetailQueryOptions`, `instanceContentQueryOptions`, `helpers/instance.ts`. Direct `invoke()` calls in `files/index.vue` moved to `platform/app-lib/files/commands.ts` in M6.                |
| **Settings**          | _(global modal)_                                                                            | `apps/app-frontend/src/features/settings/app-settings-modal/index.vue` (380 lines)                                                      | `TabbedModal` (4 groups / 15 tabs), footer mark (`CookieLogo` since M6)                                                                                                                                                                                                                                                         | Ads Consent / Telemetry / Report-an-ad UI removed in M3. Direct `invoke()` calls in `content-storage.vue` moved to `platform/app-lib/settings/commands.ts` in M6.                                    |

## 4. Cleanup Inventory (Executed Across M3, M4, M6, M7 & Brand Pass)

| Category                                 | Type               | Key Files                                                                                                                                                               | Backend Coupling                                                    | Action Taken                                            |
| :--------------------------------------- | :----------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------------ | :------------------------------------------------------ |
| Ad sidebar UI & placeholder              | Ad                 | `app/shell/sidebar/promotion.vue`, `app/shell/sidebar/index.vue`                                                                                                        | `init_ads_window`, `ads-filled`, `ads-placeholder-click`            | Removed (M3)                                            |
| `App.vue` ad lifecycle & consent         | Ad                 | `apps/app-frontend/src/App.vue`                                                                                                                                         | `helpers/ads.js`, `AppEvent::AdsConsentRequired`                    | Removed (M3)                                            |
| Ad helper & settings ads UI              | Ad                 | `helpers/ads.js`, `privacy-settings.vue`, `troubleshooting-settings.vue`                                                                                                | `plugin:ads\|*`                                                     | Stubbed/Removed (M3)                                    |
| Rust Ads plugin & capability             | Ad                 | `apps/app/src/api/mod.rs`, `main.rs`, `build.rs`, `capabilities/ads.json`, `capabilities/plugins.json`, `tauri.conf.json`                                               | `AdsConsentRequired`                                                | Disabled/Emptied (M3)                                   |
| Hosting nav, routes & update wall        | Hosting Promo      | `App.vue`, `routes.js`, `HostingUpdateRequired.vue`                                                                                                                     | `client.archon.servers_v0`, `billing_internal.getProducts`          | Removed (M3/M7)                                         |
| Stripe, Intercom, Tally                  | Commercial / Promo | `config.ts`, `App.vue`, `index.html`, `SurveyPopup.vue`, `tauri.conf.json`                                                                                              | CSP allowlist                                                       | Removed & tightened (M3)                                |
| Modrinth+ / Pride / News / Sharing Promo | Promo              | `App.vue`, `pride-fundraiser-banner.vue`, `news-sidebar.vue`, `new-update-modal/`                                                                                       | `appCriticalAnnouncement.json`, `getPride26()`                      | Removed/Hidden (M3/M6)                                  |
| Sentry crash reporting                   | Telemetry          | `helpers/error-reporting.ts`, `tauri.conf.json`                                                                                                                         | Hardcoded Sentry DSN                                                | No-op stub (M3)                                         |
| Modrinth App Analytics SDK               | Telemetry          | `packages/app-lib/src/state/app_analytics.rs`, `privacy-settings.vue`                                                                                                   | `analytics/app-events`                                              | Disabled/Clears ID (M3)                                 |
| Auto-updater backend & UI (Option A)     | Updater            | `apps/app/Cargo.toml`, `capabilities/updater.json`, `tauri.conf.json`, `main.rs`, `updater_impl_noop.rs`, `App.vue`, `action-bar.vue`                                   | `plugin:updater\|check`, `launcher-files.modrinth.com/updates.json` | Disabled (M4)                                           |
| Modrinth Branding & Assets               | Branding           | `tauri.conf.json`, `tauri.macos.conf.json`, `nsis/hooks.nsi`, `Cargo.toml`, `apps/app/icons/*`, `CookieLogo.vue`, `SplashScreen.vue`, `WelcomeScreen.vue`, `index.html` | Upstream `COPYING.md`                                               | Rebranded + custom tech-cookie icons (M6/M7/Brand pass) |

## 5. UI/UX Redesign Architecture (Implemented in M6 + Brand Pass)

### 5.1 Rebase-Safe Design Token Overrides

1. Created `apps/app-frontend/src/assets/stylesheets/cookielauncher-theme.css`, imported directly after `@import '@modrinth/assets/omorphia.css';` in `apps/app-frontend/src/assets/stylesheets/global.css`.
2. Overrode `:root`, `.light-mode`, `.dark-mode`, `.oled-mode`, and `.retro-mode` tokens with the **Warm Cookie Espresso + Amber Gold** palette (`#120f0d` bg, `#1b1714` card, `#f59e0b` accent; light mode `#f5f0e8` / `#b45309`), `IBM Plex Sans` + `JetBrains Mono` typography with offline system fallbacks, and `LOCAL`/`OFFLINE` badges.
3. Overrode the upstream `select` arrow CSS bug from `packages/assets/styles/classes.css:421-423`.

### 5.2 Layout & Navigation Simplification

- **Left Nav Rail:** streamlined to `Home / Library`, `Discover`, `Skins`, optional `Screenshots`, `QuickInstanceSwitcher`, and `Settings` (no Hosting button).
- **Top Bar:** custom `CookieLogo.vue` tech-cookie mark, removed `AppUpdateButton`, preserved `DownloadManager`, offline indicator, and running-game status.
- **Right Sidebar:** removed `Promotion`, `PrideFundraiserBanner`, `NewsSidebar`, and (post-M7) `LocalTestingStatusCard`; keeps `AccountsCard` (Microsoft Premium + Offline dual support), `FriendsList`, and Browse teleport slot.
- **Splash & Welcome:** replaced `modrinth-app-logo` in `SplashScreen.vue` with `<CookieLogo :size="36" compact />` + wordmark; replaced `modrinth-social-icon.png` in `WelcomeScreen.vue` with `cookie-welcome-icon.png` and updated heading to `Welcome to Cookieee`.

### 5.3 Three-Layer Decoupling (Presentation vs IPC/API)

1. **Layer 1 — Typed IPC Adapters (`src/platform/app-lib/<domain>/commands.ts` & `platform/webview.ts`):** added `auth/commands.ts` (Microsoft + Offline), migrated direct `.vue` `invoke()` calls into `files/commands.ts`, `settings/commands.ts`, and `showMainWindow()` (`VUE_DIRECT_INVOKE_COUNT = 0`).
2. **Layer 2 — State & Domain Queries (`src/features/<domain>/{queries.ts, use-*.ts}` + `@tanstack/vue-query`):** keep orchestration out of large views where practical.
3. **Layer 3 — Presentational UI (`src/app/shell/*`, `src/features/<domain>/components/*`, `@modrinth/ui`):** components receive props/emit events or injected contexts without calling Tauri `invoke` directly.

## 6. Upstream Sync & Maintenance Strategy

- Keep CookieLauncher visual overrides consolidated inside `apps/app-frontend/src/assets/stylesheets/cookielauncher-theme.css`, `apps/app-frontend/src/platform/app-lib/`, and custom shell components to minimize edits inside `packages/ui/` and `packages/assets/`.
- Prefer **no-op adapters / disabled feature flags** for telemetry and updater instead of invasive call-site deletions that conflict during upstream rebases.
- Watch the 7 highest-coupling hotspots when merging upstream updates: `App.vue`, `pages/instance/layout.vue`, `pages/Skins.vue`, `pages/instance/files/index.vue`, `content-storage.vue`, `helpers/instance.ts`, and `app/shell/sidebar/`.
