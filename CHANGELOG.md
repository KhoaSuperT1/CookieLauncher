# Changelog — CookieLauncher vs Modrinth App

A concise summary of changes across **CookieLauncher** releases (`v1.4.7`, updated `2026-12-31`) and key differences versus upstream **Modrinth App** (`modrinth/code` @ `40db6f5`, 2026).

## What's New in v1.4.7

- **Auto-Hide to System Tray on Game Launch (Java & Bedrock):**
  - Added a Windows system tray module (`apps/app/src/tray.rs`) with `Show CookieLauncher` / `Quit CookieLauncher` menu items and left-click / double-click restore (hidden until the launcher is tucked into the tray).
  - Java Edition now emits `cookielauncher://game-hide-window` on launch and `cookielauncher://game-restore-window` once the last running instance exits (`packages/app-lib/src/event/mod.rs`, `lib.rs`, `launcher/mod.rs`, `state/process.rs`), with migration `20261231000000_enable-hide-on-process-start.sql` enabling `hide_on_process_start` and `refocus_on_game_close` by default.
  - Bedrock Edition added `hide_on_launch` (default `true`) in `packages/bedrock-core/src/{models.rs, settings.rs, lib.rs}`, exported `is_bedrock_running_async`, hides to tray on `bedrock_launch_installation`, and spawns a generation-guarded exit watcher (`apps/app/src/bedrock_core/mod.rs`) that restores the window automatically when `minecraft.windows.exe` exits.
  - Single-instance reactivation (`apps/app/src/main.rs`) now calls `performance::restore_window_from_tray(app)` so relaunching CookieLauncher restores it from the tray.
  - Updated settings UI copy in `behavior-settings.vue` (`en-US` and `vi-VN` locales) and added the `Hide launcher to system tray when game starts` toggle in `BedrockSettingsView.vue` / `platform/bedrock/types.ts`.
- **Deep WebView2 Child-Process RAM Trimming (`apps/app/src/performance.rs`):**
  - Extended `performance.rs` to handle hidden-to-tray state (`IS_HIDDEN`, `SUSPEND_GENERATION`), resolve the WebView2 browser PID via `ICoreWebView2::BrowserProcessId`, collect its full descendant tree safely (`collect_descendant_pids` with cycle detection), and trim working sets across `CookieLauncher.exe` and its `msedgewebview2.exe` child processes off the UI thread (`spawn_blocking`) immediately after `TrySuspend()` plus a 4-second follow-up pass.
  - Hardened hide/focus race handling by calling `window.hide()` before flipping `IS_HIDDEN` and showing the tray icon, checking `window.is_visible()` on `Focused(true)`, and bumping `SUSPEND_GENERATION` only when actually restoring.
  - Live empirical measurement on built `CookieLauncher.exe` `v1.4.7` (Windows, 7.68 GB RAM, Intel Iris Xe): Task Manager Private Working Set dropped from **`327.21 MB`** active (`410.58 MB` Commit) → **`6.93 MB`** after 6s minimized (**`-97.9%`**) and **`12.49 MB`** after 12s minimized (**`-96.2%`**, **`305.21 MB`** Commit, **`-105.37 MB`**), restoring cleanly to **`176.15 MB`** with `HasExited=False`.
- **Release Build & Verification:**
  - Windows binary (`release-with-thin-lto`, `-j 2`, `0` warnings / `0` errors, `17m 03s`): `CookieLauncher.exe` — **`58,458,624` bytes (`55.75 MiB`)**, PE valid (`MZ` + `PE\0\0`, `e_lfanew = 0x78`), `ProductVersion` / `FileVersion` = `1.4.7`.
  - **SHA-256:** `4ca199173c216ccee2ed7e8ef0e88e08e4fc157254ddd103d402f55042d0f904`.
  - Frontend & Rust verification: ESLint (`0` errors / `0` warnings), `pnpm -w i18n:coverage` & `pnpm turbo run build --filter=@modrinth/app-frontend` (`Tasks: 3 successful, 3 total`, `42.794s`), `cargo clippy -p theseus_gui --all-targets` (`0` warnings / `0` errors on `theseus_gui`; `5` pre-existing warnings in `minecraft_auth.rs`), `137/137` unit tests passing (`bedrock-core` `90/90`, `theseus_gui` `30/30`, `theseus redactions` `11/11`, `theseus minecraft_auth` `6/6`), and `open-code-review-delegate` across `20/20` files (`100%` coverage; fixed `3` race/UI-thread findings in `performance.rs`).
  - Version bumped to `1.4.7` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`).

## What's New in v1.4.7-beta-2

- **Cleaner Update Modal (`GithubUpdateModal.vue`):**
  - Removed the verbose `Safe update` notice box (along with unused `ShieldCheckIcon` and `.cu-safety-*` styles) for a more compact update dialog.
- **Release Build & Verification:**
  - Windows binary (`release-with-thin-lto`, `-j 2`, `0` warnings / `0` errors, `12m 06s`): `CookieLauncher.exe` — **`58,341,888` bytes (`55.64 MiB`)**, PE valid (`MZ` + `PE\0\0`, `e_lfanew = 0x78`), `ProductVersion` / `FileVersion` = `1.4.7-beta-2`.
  - **SHA-256:** `3f41e3e4dc9f73a034b6c4a8d3efc716520d7f94910c6b38161c934dc2833d6f`.
  - Frontend & Rust verification: ESLint (`0` errors / `0` warnings) & Prettier clean on `GithubUpdateModal.vue`, `pnpm -w i18n:coverage` & `pnpm turbo run build --filter=@modrinth/app-frontend` (`Tasks: 3 successful, 3 total`, `1m4.389s`), and `33/33` unit tests passing (`theseus redactions` `11/11`, `theseus minecraft_auth` `6/6`, `theseus_gui auth` `2/2`, `theseus_gui github_updater` `14/14`).
  - Version bumped to `1.4.7-beta-2` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`).

## What's New in v1.4.7-Beta

- **Featured Showcase Banner (Animated WebP Support):**
  - Added optional animated WebP slide support to the home showcase banner carousel.
- **Refreshed Documentation & Full-Screen `1920×1080` Previews:**
  - Updated `README.md` and recaptured `apps/app/assets/welcome-preview.png` and `apps/app/assets/bedrock-preview.png` showcasing the aligned 3D Java & Bedrock titles.
- **Release Build & Verification:**
  - Windows binary (`release-with-thin-lto`, `-j 2`, `0` warnings / `0` errors, `15m 38s`): `CookieLauncher.exe` — **`58,341,888` bytes (`55.64 MiB`)**, PE valid (`MZ` + `PE\0\0`, `e_lfanew = 0x78`), `ProductVersion` / `FileVersion` = `1.4.7-Beta`.
  - **SHA-256:** `59d4412d0419f626f069bcf51d1027d3fc1739273b7c421eff7c867b120dd5cc`.
  - Frontend & Rust verification: ESLint (`0` errors / `0` warnings) & Prettier clean, `pnpm -w i18n:coverage` & `pnpm turbo run build --filter=@modrinth/app-frontend` (`✓ built in 42.58s`, `Tasks: 3 successful, 3 total`), and `33/33` unit tests passing (`theseus redactions` `11/11`, `theseus minecraft_auth` `6/6`, `theseus_gui auth` `2/2`, `theseus_gui github_updater` `14/14`).
  - Version bumped to `1.4.7-Beta` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`).

## What's New in v1.4.6-hotfix-1

- **HTTPS-Only Mojang Skin & Cape API Enforcement:**
  - Switched all 4 authenticated Mojang profile skin/cape calls (`equip` / `unequip_any` sending `bearer_auth(&credentials.access_token)`) in `packages/app-lib/src/state/minecraft_skins/mojang_api.rs` from `INSECURE_REQWEST_CLIENT` to `REQWEST_CLIENT` (`https_only(true)`), preventing any accidental plaintext HTTP redirect downgrade.
- **Fixed Offline Token `"0"` Log Corruption & Added `refresh_token` Redaction:**
  - Updated `CensoredString::censor` in `packages/app-lib/src/util/redactions.rs` to skip empty strings and the offline placeholder token `"0"` (previously corrupted every `'0'` digit in game logs whenever an offline profile was present), skip empty usernames, and redact non-empty/non-`"0"` `refresh_token` values as `{MINECRAFT_REFRESH_TOKEN}`.
  - Added regression test `censors_online_tokens_without_corrupting_offline_zero`.
- **Release Build & Verification:**
  - Windows binary (`release-with-thin-lto`, `-j 2`, `0` warnings / `0` errors, `16m 08s`): `CookieLauncher.exe` — **`57,613,312` bytes (`54.94 MiB`)**, PE valid (`MZ` + `PE\0\0`, `e_lfanew = 0x78`), `ProductVersion` / `FileVersion` = `1.4.6-hotfix-1`.
  - **SHA-256:** `7e92e7f5e4d2c67e29b3a028aa4f913f722676911c0245627a4eee36674b0f84`.
  - Tests & frontend build: `theseus redactions` (`11/11`), `theseus minecraft_auth` (`6/6`), `theseus_gui auth` (`2/2`), `theseus_gui github_updater` (`14/14`) passing; `pnpm -w i18n:coverage` & `pnpm turbo run build --filter=@modrinth/app-frontend` (`Tasks: 3 successful, 3 total`, `40.505s`).
  - Version bumped to `1.4.6-hotfix-1` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`).

## What's New in v1.4.6

- **Account Security Hardening & WebView2 Sign-in Fix:**
  - Isolated `.data_directory(.../signin-webview)` + `.incognito(true)` + concurrency guard (`SIGNIN_IN_PROGRESS`) in `apps/app/src/api/auth.rs`, resolving WebView2 `HRESULT(0x8007139F)` when clicking Add Microsoft Account on Windows.
  - Synced `additional_browser_args` from the `main` window to `ads-window` in `apps/app/src/api/ads.rs` to prevent the same WebView2 environment mismatch.
  - Added Windows DPAPI (`CryptProtectData` / `CryptUnprotectData` with `dpapi:v1:` prefix, `CRYPTPROTECT_UI_FORBIDDEN`, `LocalFree` cleanup, `tracing::warn!` on decryption failure, empty/`cbData == 0` guards) encryption at rest for `access_token`, `refresh_token` (`minecraft_users`) and `private_key`, `token` (`minecraft_device_tokens`), keeping legacy plaintext backward-compatible and updating `redactions.rs` to decrypt stored tokens before scrubbing logs while skipping offline token `"0"`.
  - Removed `access_token` and `refresh_token` from `Credentials::serialize` (Tauri IPC) and `MinecraftCredential` in `apps/app-frontend/src/platform/app-lib/auth/commands.ts`, and added custom `Debug` redaction on `Credentials`.
  - Changed auth `#[tracing::instrument]` spans (including `finish_login` and `get_date_header`) to `skip_all`, wrapped `DeserializeResponse::raw` in `RedactedBody` (prints `[REDACTED]`, omits response body from error strings), used `tokio::fs::create_dir_all` for `signin-webview`, and switched auth HTTP calls from `INSECURE_REQWEST_CLIENT` to `REQWEST_CLIENT` (`https_only(true)`).
  - Removed all third-party `https://mc-heads.net/avatar/...` requests from `JavaPlayView.vue` and `accounts-card.vue`, returning `STEVE_HEAD` when locally rendered `equippedHeadUrl` (`renderSkinHead`) is unavailable.
- **3D Cookie & Tea Home Titles & Featured Showcase Banner:**
  - Added `HomeEditionTitle.vue` and panorama-synced 3D PBR renders (`minecraft-java-cookie.webp`, `minecraft-bedrock-cookie.webp`) on `/java` and `/bedrock/play`, replacing the plain wordmarks.
  - Fixed `.partner-banner-root` positioning (`position: absolute; inset: 0; pointer-events: none;`) and added `@media (max-height: 640px)` parity on `BedrockPlayView.vue` so Bedrock's title aligns cleanly at the exact same upper position as Java (`clamp(48px, 7.6vh, 72px)`).
  - Added a non-intrusive featured showcase banner carousel (`324×182` 16:9 Double-Bezel frame, `268×151` under `1080px`, `10s` slide interval, `5s` auto-hide confirmation card, `inert`/`aria-hidden` when closed).
- **Release Build & Verification:**
  - Windows binary (`release-with-thin-lto`, `-j 2`, `0` warnings / `0` errors, `19m 35s`): `CookieLauncher.exe` — **`57,612,288` bytes (`54.94 MiB`)**, PE valid (`MZ` + `PE\0\0`, `e_lfanew = 0x78`), `ProductVersion` / `FileVersion` = `1.4.6`.
  - **SHA-256:** `dd57f4f22d7da70e1448107d092909cb5c5bfa8a39f9069aafad34f47078c9d0`.
  - Frontend checks & build: ESLint (`0` errors / `0` warnings) & Prettier clean across all 7 modified frontend files, `pnpm -w i18n:coverage` (`exit 0`), and `pnpm turbo run build --filter=@modrinth/app-frontend` (`exit 0`, `✓ built in 23.45s`, `Tasks: 3 successful, 3 total`).
  - Tests & audit: `theseus minecraft_auth` (`6/6`), `theseus redactions` (`10/10`), and `theseus_gui auth` (`2/2`) passing; 2-round `open-code-review-delegate` audit passed at **`99/100` (`PASS`)** with `0` unsolicited comments.
  - Version bumped to `1.4.6` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`).

## What's New in v1.4.5

- **Redesigned Edition Selector (`/`):**
  - Moved the baked-cookie **`CookieLauncher`** wordmark (`#fce3aa → #e1a04a → #b56c20`) to the top center crest with the centerpiece 3D Java cookie floating directly underneath; removed both cookies from inside the Java and Bedrock slabs so each Minecraft panorama displays unobstructed behind brushed-brass nameplates.
  - Replaced CSS-transition morphing (previously crushed to `0.01ms` on Windows `prefers-reduced-motion: reduce`) with a zero-layout GPU-composited `requestAnimationFrame` `clip-path` + `transform` zoom-morph (`560ms`, smooth `easeSmoothOut` curve, idle spring/canvas loop paused and DPR capped to `1`, chunk prefetching on hover/click, verified `62 FPS` / `maxFrameDeltaMs: 17ms` on pre-easing tweak).
  - Removed the selector HUD (`Motion` / zoom controls) and whisper hint line for a cleaner full-bleed stage.
- **Full-Bleed Java Edition Play View (`/java`):**
  - Added `JavaPlayView.vue` with a `1920×1080` Java citadel panorama (`apps/app-frontend/src/assets/java/java-panorama.jpg`), floating left Pill Rail, top-right running & Microsoft/Offline account pills, bottom Launch Bridge wired 100% to live `theseus`/Modrinth instance queries (`instanceListQueryOptions`, `processListQueryOptions`, `run`/`kill`, `getUsers`, `renderSkinHead`), and a staggered `rAF` UI reveal matching Bedrock (`BedrockLayout.vue` & `BedrockPlayView.vue`).
  - Moved classic Library to `/java/library` (`library-page/index.vue` breadcrumb updated) while keeping Discover, Library, Content, Skins, Screenshots, Create Instance, and Settings 100% intact with real Modrinth API connections.
- **Warm Hearth UI Polish & Top Loading Bar Removal:**
  - Fixed `.oled-mode` in `cookielauncher-theme.css` (added warm `--brand-gradient-bg`, `--brand-gradient-strong-bg`, `--brand-gradient-border`, and `--splash-*` tokens) to eliminate the dark-green tint on the right sidebar.
  - Restyled primary brand buttons (`Cookie Amber` beveled gradient), outlined brand buttons (`Obsidian-Gold` fill-on-hover), base/outlined secondary buttons (`Obsidian Glass`), active left-rail pill (amber glass with gold rim), and `CookieLogo.vue` (`CookieLauncher` baked-cookie gradient) without modifying layouts or component logic.
  - Removed the blanket `0.01ms !important` `@media (prefers-reduced-motion: reduce)` rule so button, tab, and modal transitions run smoothly, removed the top `<LoadingBar>` across all routes (`App.vue` and `JavaEditionShell.vue`), and kept Java shell state warm (`frontendStateInitialized`) with non-blocking hibernation sync when switching `/` ↔ `/java`.
  - Moved `provideModrinthClient(createAppClient())` to root `App.vue` so `<ErrorModal>` works cleanly on `/` and `/bedrock/*`.
- **Release Build & Verification:**
  - Windows binary (`release-with-thin-lto`, `-j 2`, `13m 01s`): `CookieLauncher.exe` — **`57,355,264` bytes (`54.70 MiB`)**, PE valid (`MZ` + `PE\0\0`, `e_lfanew = 0x78`), `ProductVersion` / `FileVersion` = `1.4.5`.
  - **SHA-256:** `f5f15d8c63ea55c00ebac0684f984934c9f940775e369de67d6dacc0386627fd`.
  - Frontend checks & build: ESLint (`0` errors / `0` warnings) and Prettier clean across all 9 audited frontend files, `0` added comments / `0` debug `console.log`, `pnpm -w i18n:coverage` (`exit 0`), and `pnpm turbo run build --filter=@modrinth/app-frontend` (`exit 0`, `✓ built in 49.92s`).
  - Version bumped to `1.4.5` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`).

## What's New in v1.4.4-hotfix.1

- **Redesigned Bedrock Edition — Starlit Hearth Panorama (`/bedrock/*`):**
  - Replaced the flat Bedrock Play SVG hero with a bespoke high-detail `1920×1080` Minecraft golden-twilight voxel panorama (`apps/app-frontend/src/assets/bedrock/bedrock-panorama.jpg`) featuring 4-layer Hooke's Law spring pointer parallax, drifting pixel clouds, subtle foreground obsidian voxel ledges with pulsing warm lantern glow pools, and a 60fps `<canvas>` golden firefly & interactive spark-burst layer (auto-paused on `prefers-reduced-motion: reduce`, `document.hidden`, and `html.game-running-hibernated`).
  - Replaced the 204px Bedrock sidebar and opaque header in `BedrockLayout.vue` with a compact floating left Pill Rail (`Play`, `Installations`, `Versions`, `Settings`, `Switch Edition` with right-side tooltips and active task badge), frosted glass sub-headers, and responsive top-dock fallback on narrow viewports; removed the redundant `Motion` button.
  - Updated `BedrockPlayView.vue` with a centered clean `MINECRAFT / BEDROCK EDITION` crest lockup (no center cookie emblem), an elevated Double-Bezel espresso-glass Launch Bridge with antique-brass corner rivets & furnace ignition strip, an unclipped frosted installation popover, and the authentic Java Edition `@modrinth/ui` `<Button type="colored" color="brand" size="xl">` Play button.
  - Harmonized `bedrock-theme.css`, `BedrockInstallationsView.vue`, and `BedrockVersionsView.vue` with translucent frosted glass surfaces and anchored dark Cookie Amber brand tokens.
- **Release Build & Verification:**
  - Windows binary (`release-with-thin-lto`, `-j 2`, `0` warnings / `0` errors, `16m 16s`): `CookieLauncher.exe` — **`57,547,776` bytes (`54.88 MiB`)**, PE valid (`MZ` + `PE\0\0`, `e_lfanew = 0x78`), `ProductVersion` / `FileVersion` = `1.4.4-hotfix.1`.
  - **SHA-256:** `cd883206fc324ffcb6fdeda6d9c5af570a26bac00aad03bc46ba06c708502b5d`.
  - Frontend checks & build: ESLint clean (`0` errors / `0` warnings) across all 4 modified Bedrock Vue views, Prettier clean on `bedrock-theme.css` / `BedrockLayout.vue` / `BedrockPlayView.vue`, `pnpm -w i18n:coverage` (`exit 0`), and `pnpm turbo run build --filter=@modrinth/app-frontend` (`exit 0`, `vue-tsc --noEmit && vite build`).
  - Version bumped to `1.4.4-hotfix.1` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`) and refreshed `apps/app/assets/bedrock-preview.png`.

## What's New in v1.4.4

- **Redesigned Edition Selector (`/`):**
  - Replaced the previous two-card Edition Selector with CookieLauncher's warm cookie & espresso aesthetic layered over a full-bleed animated Minecraft bakery stone-and-brick oven hearth backdrop.
  - Added bespoke stylized 3D cookie emblems for **Java** (beveled square chocolate-chunk cookie with floating square pixel crumbs) and **Bedrock** (round scalloped chocolate-chip cookie with toasted crumbs), cleanly cut out and bundled offline under `apps/app-frontend/src/assets/edition-selector/`.
  - Crafted Double-Bezel translucent espresso-glass edition slabs with antique-brass corner rivets, recessed `ember-pip` indicators (replacing numeric `1` / `2` keycaps), faint pixel crafting-grid & oven-rack accents, brushed-brass engraved **`Java`** / **`Bedrock`** nameplates, concise single-line descriptions (`Classic PC edition · Endless craft` and `Cross-play edition · Seamless worlds`), and a 4px glowing furnace ignition strip.
  - Reused native `CookieLogo` crest, `CubeIcon`, and `LayersIcon` inside the existing Tauri `AppTitleBar` shell with no duplicate window chrome.
- **6-Act Spring Animation Choreography & Direct 1-Click Launch:**
  - Added staggered `expo.out` entrance animations, a zero-allocation 2nd-order Hooke's Law spring solver driving 3D tilt, magnetic cookie/plate pull, counter-parallax crafting grid/spotlight, and smooth scroll-wheel zoom (`−` / `1:1` / `+`).
  - Added pointer-tracked bezel glint, diagonal metallic plate sheen sweep, tactile press compression, rotating center crumb ornament, ambient hearth embers plus an interactive spark-burst `<canvas>` ring buffer (hover sparks and 28-spark click bursts).
  - Clicking an edition or pressing `Enter` launches directly with a spatial-continuity cookie handoff screen and 12-cell furnace progress bar before navigating straight to `/java` or `/bedrock/play`.
  - Honors both the `Motion` toggle and `prefers-reduced-motion: reduce`, with full `onUnmounted` cleanup for timers, `requestAnimationFrame`, `ResizeObserver`, and window listeners.
- **Release Build & Verification:**
  - Windows binary (`release-with-thin-lto`, `-j 2`, `0` warnings / `0` errors, `16m 59s`): `CookieLauncher.exe` — **`57,224,192` bytes (`54.57 MiB`)**, PE valid (`MZ` + `PE\0\0`, `e_lfanew = 0x78`), `ProductVersion` / `FileVersion` = `1.4.4`.
  - **SHA-256:** `4d25e046b8c32f3f710da755a8ba13103110a01c75320418d1bb56ea789d7214`.
  - Frontend build & checks: Prettier clean, ESLint clean on `EditionSelector.vue`, `pnpm -w i18n:coverage` (`exit 0`), and `pnpm turbo run build --filter=@modrinth/app-frontend` (`exit 0`, `vue-tsc --noEmit && vite build`).
  - Version bumped to `1.4.4` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`) and refreshed `apps/app/assets/edition-selector-preview.png`.

## What's New in v1.4.3

> Cumulative GitHub Release after `v1.4.1` — includes both `v1.4.2` (Bedrock Data Root migration & hot-swappable storage) and `v1.4.3` (GDK `1.21.120+` multi-root worlds, Preview detection, active folder routing, and safe content importer).

- **Full GDK `1.21.120+` Per-User Worlds Sync, Switch & Backup/Restore:**
  - Discovers and isolates **both** `Users\<Account-ID>\games\com.mojang` (player worlds) and `Users\Shared\games\com.mojang` (shared packs) across first-launch adoption, profile switching, active installation deletion flush, and backup/restore (`__gdk_users__/<uid>/...` ZIP entries).
  - Keeps full backward compatibility when restoring older `v1.4.2` backups without `__gdk_users__/`, while pre-validating archive entries (rejecting Zip Slip, symlinks, reserved `Shared` UID, and Windows case-insensitive UID collisions before creating directories).
  - Adds transactional multi-root swaps (`CommittedSwaps` with reverse rollback + `.revert-` orphan cleanup) across first adoption, profile switching, and backup restore so partial failures never split packs and worlds or wipe live GDK worlds.
  - Separates `detect_live_backup_root_dir()` (always targeting `Users\Shared\games\com.mojang` for global GDK backups/restores) from `detect_live_com_mojang_dir()` (folder opening), propagates reparse-point errors instead of swallowing them, and checks ancestor directories (`Users`, `Users\Shared`, `games`) for junctions/symlinks.
- **Built-in Safe Bedrock Content Importer (`.mcworld` / `.mcpack` / `.mcaddon` / `.mctemplate`):**
  - Added `packages/bedrock-core/src/content_import.rs`, Tauri command `bedrock_import_content`, store actions (`pickAndImportContent` / `importContent`), and UI buttons in **Bedrock Installations** (`More → Import World / Pack`, importing badge, disabled busy guards) and **Bedrock Play** (quick import dock icon button, `IMPORTING...` CTA, non-masked toasts).
  - Enforces strict archive limits (2 GiB compressed, 4 GiB uncompressed, 100k entries, 32 nested addon archives), Zip Slip / symlink / ancestor-reparse guards, per-volume free-space preflight (`%TEMP%`, world root, pack root, unpacked addon units), UTF-8 BOM & `§x` formatting stripping, unique folder naming, nested/sibling `.mcaddon` unpacking with RAII rollback, and destination-path feedback in import summaries.
  - Releases `storage_read()` before running the blocking import worker, expands startup orphan cleanup (`gdk-users/<uid>/`, `com.mojang/` content subdirs, `.revert-*`, `%TEMP%/cookielauncher-addon-*`), and clarifies symlink/junction error messages.
- **Preview Channel Detection & Active Folder Routing:**
  - Updated `detect_live_com_mojang_dir()` and `open_data_folder("com_mojang")` fallbacks to include **Preview** (`Minecraft Bedrock Preview` / `Microsoft.MinecraftWindowsBeta_8wekyb3d8bbwe`).
  - Updated `resolve_data_folder_target("installation:<id>")` to open the live folder (or `Users` root when multiple GDK accounts exist) for active installations, and the profile folder (`<root>/installations/<dir>`, or `<dir>/com.mojang` when no `gdk-users/` exists) for inactive installations.
- **Known Behavioral Notes:**
  - When multiple GDK accounts exist under `Users\`, `.mcworld` import targets the account with the most recently modified `minecraftWorlds` folder (`mtime`) and displays the exact `destination_path` in the confirmation banner/toast.
  - OneDrive Files On-Demand cloud placeholders carry Windows `FILE_ATTRIBUTE_REPARSE_POINT` and are intentionally rejected by symlink/junction guards; download files locally before importing.
- **Release Build & Verification:**
  - Windows binary (`release-with-thin-lto`, `-j 2`, `0` warnings / `0` errors, `13m 52s`): `CookieLauncher.exe` — **`56,130,048` bytes (`53.53 MiB`)**, PE valid (`MZ` + `PE\0\0`, `e_lfanew = 0x78`), `ProductVersion` / `FileVersion` = `1.4.3`.
  - **SHA-256:** `6b81659076934cd7f5cb0df8d5591e146772a3cd9b4379bad22b4f7188052475`.
  - Frontend build: `pnpm -w i18n:coverage` (`exit 0`) + `pnpm turbo run build --filter=@modrinth/app-frontend` (`exit 0`, `vue-tsc --noEmit && vite build`).
  - Quality checks: `90/90` `bedrock-core` unit tests passing, `cargo clippy -p bedrock-core --all-targets -- -D warnings` clean (`0` warnings), `cargo check --manifest-path apps/app/Cargo.toml` clean, targeted ESLint clean (`0` errors/warnings), and independent 3-round `open-code-review-delegate` audit signed off at **`97/100` (`PASS TO PUSH`)** with `0` unsolicited comments.
  - Version bumped to `1.4.3` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`).

## What's New in v1.4.2

- **Bedrock Data Root Migration & Reset (`General` & `System` Settings):**
  - Added full relocation and reset support for the Bedrock **Data Root** directory (`BedrockDirectoryKind::Root`, covering `bedrock.db`, `installations/`, `downloads/`, `backups/db/`, and default `versions/` / `backups/com-mojang/`) under both **Settings → General → Bedrock data directory** and **Settings → System → Data Root**.
  - Persists custom root selection atomically via `%APPDATA%\CookieLauncher\bedrock-root.json` (temp write + `flush` + `sync_all` + Windows `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`, Win32 `FACILITY_WIN32` HRESULT decoding for `IoLocked` / `InsufficientDiskSpace` classification, ancestor reparse checks, and fail-closed error handling on corrupt JSON).
- **Safe Hot-Swappable Storage & Rollback Hardening:**
  - Replaced direct `BedrockState` `paths`/`db` fields with `RwLock<Option<BedrockStorage>>` enforcing strict lock ordering (`launch_lock` → `storage`), holding `storage_read()` across DB/FS operations, and decoupling HTTP manifest fetches (`versions::fetch_catalogs`) from the lock.
  - Added preflight guards blocking drive roots, launcher config parent directory, ancestors of the default root, external `custom_versions_dir` / `custom_backups_dir` nesting, and lexical/canonical symlink or junction mismatches.
  - Executes `PRAGMA wal_checkpoint(TRUNCATE)` (`busy == 0` check), verifies `bedrock.db-wal` is empty after close, copies with SHA-256 verification (or same-volume rename), runs `PRAGMA integrity_check(1)`, and rolls back via exact `RootDbPathSnapshot` rows plus `RollbackOutcome`-aware UWP dev-mode re-registration ordering (`FullyRolledBack` / `FilesAtSourceUwpFailed` / `FilesAtTarget`) so active storage always stays bound to real data.
- **Bedrock Store & Settings UI Sync:**
  - Migrating `root` now refreshes `systemStatus`, `installations`, `versions`, `backups`, and `packageCacheStats` (plus `settings` on error recovery), protected by dedicated generation guards (`statusGeneration`, `statusRefreshGeneration`, `installationsGeneration`, `cacheStatsGeneration`) and tab-scoped migration banners.
- **Version bumped** to `1.4.2` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`, `Cargo.lock`).

## What's New in v1.4.1

- **Bulletproof Auto-Updater & Security Hardening:**
  - Fixed SemVer suffix ordering (`is_newer_version`) so clean releases like `1.4.1` cleanly detect future clean upgrades (`1.4.2`, `1.5.0`) **and** post-release `-hotfix` builds (`1.4.1-hotfix`, `1.4.2-hotfix`) while blocking `-alpha`/`-beta`/`-rc` builds for stable users.
  - Made SHA-256 verification **fail-closed & mandatory** using GitHub Release API's native `asset.digest` (`sha256:...`), cross-checked against any uploaded `.sha256` / `SHA256SUMS.txt` file.
  - Fixed asset scoring so portable `CookieLauncher.exe` is always preferred over `*-setup.exe` installers when `prefer_installer == false`.
  - Upgraded executable verification from 2-byte `MZ` check to full structural Windows PE validation (`MZ` + `e_lfanew` bounds + `PE\0\0`).
  - Added Win32 `GetDiskFreeSpaceExW` free-space preflight (`asset_size + 64 MiB`), non-symlink target check, Bedrock active-operation guard (`is_busy_if_initialized`), pre-swap skin/SQLite graceful shutdown (`run_graceful_shutdown` guarded once on both `ExitRequested` and `Exit`), and Defender-resilient rename/cleanup retries with atomic spawn-failure rollback (`apply_portable_update_with_spawner`).
  - Tightened `files_save_external` to require HTTPS (loopback HTTP allowed in debug builds only).
- **Lazy `JavaEditionShell.vue` Split:** Extracted all Java Edition providers, modals, sidebar, clients, and hooks out of root `App.vue` into a lazy-loaded `JavaEditionShell.vue` chunk (`71.3 KB`), plus lazy `AppActionBar`/`Breadcrumbs` inside `AppTitleBar`. Entry chunk `index-*.js` dropped `1,052.8 KB → 651.2 KB` (`-38.1%` vs `v1.4.0`, `-53.4%` vs baseline `1,396.3 KB`).
- **Native `cookielauncher://` Deep Link:** Switched desktop deep-link registration (`tauri.conf.json`) and new instance shortcuts to `cookielauncher://launch/instance/...` while retaining `modrinth://` fallback parsing in `handler.rs` for existing shortcuts.
- **Bedrock Package Cache Management UI:** Added `bedrock_get_package_cache_stats` / `bedrock_clear_package_cache` (locked, non-running, regular archive-only cleanup preserving extracted game files and `com.mojang` worlds) plus a **Downloaded package cache** row and **Clear cache** button under Bedrock Settings.
- **Dependency Hygiene & Expanded Verification:** Removed unused `zip` dependency from `apps/app/Cargo.toml` (all orphan files preserved); expanded unit tests across updater digest/PE/SemVer/rollback, `DroppedPaths`, OAuth callback parsing, `wait_for_pid`, `cookielauncher://`, Bedrock cache/world safety, and live Windows minimize/restore verification.
- **Version bumped** to `1.4.1` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`).

## What's New in v1.4.0

- **Security & Data Safety (P0):** Server-cached GitHub updater metadata with strict repository release URL, SemVer 2.0.0 prerelease ordering, `.sha256`/manifest validation, and PE `MZ` header checks; `DroppedPaths` allowlist (cap 256) with 128 MiB dragged-file cap and HTTPS-only local uploads; path-traversal and symlink blocking across Java logs (including live log cursor); bounded `OfflineSkinServer` (LRU 32, Semaphore 16, write timeouts); bounded watcher channels and capped migration retry backoff; RAII task guards, launch locks, `com.mojang` flush before deleting active Bedrock installations, normalized `\\?\` long paths, Win32 `GetDiskFreeSpaceExW`, and safe UWP rollbacks.
- **Native Zero-PowerShell Windows Integration (P2):** Replaced `powershell.exe` in Desktop shortcut creation (`SHGetKnownFolderPath` + `IShellLinkW` on an STA thread) and self-update executable replacement (pure-Rust NTFS self-rename + `COOKIELAUNCHER_WAIT_PID` synchronization).
- **Binary IPC, Streaming ZIP & Event-Driven Runtime (P3–P4):** Converted high-payload reads and writes (`file_read`, `file_read_dragged_file`, `file_write`, `instance_cache_icon`, `instance_save_edited_screenshot`, `change_user_avatar`) to raw binary Tauri IPC; added streaming `extract_instance_zip` (4 GiB cap, no whole-zip RAM buffering); switched Minecraft child waiting to event-driven `child.wait()` (0 Hz polling), non-blocking `LogFileHandle` (`mpsc(512)`), single background pipe reader (`Blocking`), 16 KiB per-line log ring cap, and reduced filesystem watchers (only `saves/` recursive).
- **Bedrock Core Hardening & Optimization (P2–P4):** Same-volume atomic migration renames, cross-volume interrupted-promote recovery marker, safe dev-mode unregister-before-reregister rollback, GDK `MicrosoftGame.config` namespace/optional-PC XML parser, WU SOAP `<Files>` metadata selection and nested `.appxbundle`/`.msixbundle` extraction, async Win32/com.mojang checks, O(1) streaming `resolve_concrete_version`, `op.Close()` RAII guards, and graceful shutdown.
- **Bundle & Memory Savings (P1–P4):** Lazy-loaded Ace modes (`-8.08 MB / -90.7%`, `265 → 22` files), lazy async modals in `App.vue`, WebGL skin preview idle FPS cap and `IntersectionObserver` pause, `ClassValue` reflection/classloader cache in `OfflineSkinHelper.java`, pruned `rayon` + unused crates from `theseus_gui`, and WebView2 low-memory browser flags. Measured cold-idle main Rust RAM dropped `-73.0% Private` (`34.44 → 9.29 MiB`) and `-53.5% WS` (`81.14 → 37.70 MiB`); `CookieLauncher.exe` shrunk to `53.19 MiB` (`-1.79 MiB`).
- **Build Quality:** `0` warnings across both `cargo clippy --all-targets` and `release-with-thin-lto`; `101/101` Rust unit tests and `4/4` Java agent tests passing.
- **Version bumped** to `1.4.0` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`).

## What's New in v1.3.4

- **Bedrock Safe Directory Migration (`General` & `Backups & Data`):** Picking a new folder or resetting to default for either **Versions directory** (`custom_versions_dir`) or **Backups directory** (`custom_backups_dir`) opens a confirmation modal showing old -> new path, file count, total size, and free space on the destination drive. Choosing **No** leaves the old directory untouched. Choosing **Yes** performs preflight guards (nested paths, symlink/reparse points, name conflicts, running game/active tasks, disk headroom), streams files with 64–256 KB buffers and SHA-256 verification into staging before promoting, re-registers Windows UWP dev-mode packages when moving `versions`, atomically rewrites SQLite paths (`bedrock_versions.install_dir`, `bedrock_backups.archive_path`) and settings, and cleans up old files only after full verification and DB commit.
- **GitHub Release Auto-Updater (`KhoaSuperT1/CookieLauncher`):** Checks GitHub Releases on startup across Edition Selector, Java Edition, and Bedrock Edition, plus a manual **Check for Updates** button in Bedrock System settings. Choosing **No** skips that specific version (`github-updater-state.json`) and prompts again only when a newer release ships. Choosing **Yes** downloads from an HTTPS GitHub host allowlist, verifies file size, Windows PE `MZ` header, and optional SHA-256 checksum, and safely replaces only the launcher executable (or runs a `*-setup.exe` installer) without modifying Java/Bedrock worlds, instances, settings, or backups. Upstream Modrinth `tauri-plugin-updater` remains disabled (`are_updates_enabled() -> false`).
- **Version bumped** to `1.3.4` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`).

## What's New in v1.3.3

- **Offline Account Skin Management Hotfix:** Fixed `Failed to apply pending Minecraft skin change: an online profile for <user> is not available` by adding local SQLite equipped-skin tracking (`offline_equipped_skins`), loading bundled default skins + saved custom skins for offline profiles, saving/editing/deleting/reordering/switching Classic & Slim arm styles completely offline without queuing Mojang API calls, unlocking the Skins page when offline, and rendering the equipped offline skin head in the sidebar account card.
- **In-Game Offline Skin Rendering:** Added an embedded localhost skin texture HTTP server (`127.0.0.1:<port>/textures/<sha256>.png`) and `TheseusAgent` authlib bytecode hooks (`OfflineSkinHelper` + `AuthlibOfflineSkinTransformer`) supporting legacy Authlib, Authlib 6, and Authlib 7 record-style `GameProfile` (MC 1.7–1.21.11+) while preserving server-provided SkinsRestorer textures on multiplayer servers.
- **Version bumped** to `1.3.3` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`).

## What's New in v1.3.2

- **Edition Selector (`/`) Redesign:** Aligned both **Java Edition** and **Bedrock Edition** cards to CookieLauncher's Cookie Espresso + Amber theme (removed green neon glow and outdated `Windows Release Only` / `Release Track` labels) with balanced single-line descriptions.
- **Refreshed Previews:** Added `edition-selector-preview.png` under `## Previews` alongside the existing `welcome-preview.png`, `discover-preview.png`, and `bedrock-preview.png` screenshots.
- **Version bumped** to `1.3.2` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`).

## What's New in v1.3

### Bedrock Edition (Dual-Mode)

- **Full GDK & UWP Support (`Release`, `Preview`, `Beta`):** Auto-syncs the full ~536-version catalog (`gdk.urls.min.json` + `mc-w10-versiondb`), detects installed Store GDK builds (`1.26.71.1`), adds `Microsoft.MinecraftWindowsBeta` Preview isolation (`Minecraft Bedrock Preview`), supports official Gaming Services `AddPackageAsync` + COM `IApplicationActivationManager` activation, and keeps schema v3 migrations backed up via `VACUUM INTO`.
- **One-Click Play & Resumable Downloads:** Clicking **Play** automatically downloads/installs missing packages inline with live progress and cancellable task tracking, isolated per-channel/per-format `com.mojang` sync keys, and `keep_downloaded_packages` honored for both `.appx` and `.msixvc`.
- **Clean Java-Styled UI:** Rebuilt Bedrock views matching CookieLauncher's Java Edition design tokens (`#120f0d`/`#1b1714`/`#27211c`/`#332b24` + Cookie Amber `#f59e0b`), toggle pill filters (`Releases | Previews | Betas | Installed`), accessible toggle switches, single-line version numbers (removed UUIDs, `GDK`/`UWP`/`Remote`/`Size unknown` clutter, and redundant Settings notes), plus a live **Bedrock Edition** preview screenshot.

### Java Edition — Auth & Performance Fixes

- **Modrinth Auth:** Disabled and cleanly decoupled the Modrinth Account login flow (`mr_auth`, related UI/settings) from Minecraft authentication (Microsoft OAuth + Offline profiles).
- **Backend & Launch Performance:** WebView2 low-memory mode & RAM trimming on minimize/unfocus (`apps/app/src/performance.rs`), automatic G1GC / `UseCompactObjectHeaders` JVM flag tuning (Java 17+/25+), and reduced runtime overhead across `packages/app-lib`.
- **Frontend Performance:** On-demand live log streaming and lower background listener, skin preview, terminal, and WebView2 memory overhead across `apps/app-frontend` and `packages/ui`.
- **Version bumped** to `1.3.0` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`).

## What's New in v1.2

### Bedrock Edition (Dual-Mode)

- **Dual-Mode Edition Selector (`/`):** Choose between **Java Edition** (`/java/*`) and **Bedrock Edition** (`/bedrock/*`) with isolated data (`bedrock.db` under `%APPDATA%\CookieLauncher\bedrock\`) and lazy initialization for Java Edition.
- **Release Catalog & Streaming Downloads:** Download and extract Bedrock Release versions with 8 GB RAM-friendly streaming, integrity verification, and resumable transfers.
- **WinRT UWP Management:** Official Developer Mode checks, package registration/unregistration (`PreserveApplicationData`), and verified game launching.
- **`com.mojang` Isolation & Backups:** Safe backup, restore, and directory syncing across installations (including backups from deleted installations).
- **GDK `1.21.120+` Readiness:** Detects newer `.msixvc` packages and surfaces clear status guards (full GDK and Beta/Preview support deferred to upcoming releases).
- **Bedrock UI & Version Bump:** Added Play, Installations, Versions, and Settings views styled with CookieLauncher's warm dark palette; bumped version to `1.2.0` (`apps/app/Cargo.toml`, `apps/app-frontend/package.json`).

### Java Edition — Auth & Performance Fixes

- **Modrinth Auth:** Disabled and cleanly decoupled the Modrinth Account login flow (`mr_auth`, related UI/settings) from Minecraft authentication (Microsoft OAuth + Offline profiles).
- **Backend & Launch Performance:** Added WebView2 low-memory mode and RAM trimming when minimized/unfocused (`apps/app/src/performance.rs`), automatic G1GC / `UseCompactObjectHeaders` JVM flag tuning (Java 17+/25+), and reduced runtime overhead across `packages/app-lib` process/watcher/log handling while playing.
- **Frontend Performance:** Enabled live log streaming only when listeners are attached and trimmed background listener, skin preview, terminal, and WebView2 memory overhead across `apps/app-frontend` and `packages/ui`.

## What's New in v1.1

- **Renamed release executable:** Built as **`CookieLauncher.exe`** instead of `theseus_gui.exe` (`apps/app/Cargo.toml` `[[bin]]` + `default-run`).
- **First-run Desktop shortcut prompt:** On first launch on Windows, CookieLauncher asks whether to create a `CookieLauncher.lnk` shortcut icon on the Desktop pointing to the running executable (remembered via a `desktop_shortcut_prompted` marker in app data; skipped if the shortcut already exists).
- **Version bumped** to `1.1.0` in `apps/app/Cargo.toml` and `apps/app-frontend/package.json`.

## Key Differences vs Modrinth App

### 1. Accounts & Authentication

- **Dual account support:** Keeps the default **Minecraft Premium (Microsoft OAuth)** login flow intact while adding **Offline / Local Testing Profiles** side-by-side.
- **Offline profiles:** Enter a username (`3–16` chars `[A-Za-z0-9_]`) to generate a canonical Minecraft Offline UUID v3 (`OfflinePlayer:<username>`), stored with `is_offline` in SQLite and launched with `--userType legacy --accessToken 0` (for LAN / `online-mode=false` servers).
- Microsoft Premium accounts continue launching with `--userType msa` and their real access token.

### 2. Privacy & UI Cleanup

- **Ads & promos removed:** Disabled the `ads` plugin and secondary `ads-window` WebView, plus Hosting nav/routes, Modrinth+, Intercom, SurveyPopup, and promotional banners.
- **Telemetry disabled:** Neutralized Sentry, Tally, and analytics (`installation_id` is always cleared).
- **Tighter CSP & allowlist:** Removed advertising and tracking domains (`sentry.io`, `stripe`, `intercom`, `tally.so`, etc.).
- **Core APIs preserved:** Modrinth API v2 (`api.modrinth.com/v2`), Modrinth Launcher Meta (`launcher-meta.modrinth.com/minecraft/v0/manifest.json`), and Mojang APIs (`piston-meta.mojang.com`, `textures.minecraft.net`) remain fully intact.

### 3. Auto-Updater

- **Upstream updater disabled:** Made `tauri-plugin-updater` optional (off by default), emptied updater capabilities, and disabled `checkUpdates()` so custom builds are never overwritten.

### 4. UI Redesign & Branding

- **Isolated app identity:** `productName` = `CookieLauncher`, `identifier` = `dev.khoasupert1.cookielauncher`, and separate SQLite backup directory so official Modrinth App data is untouched.
- **New theme:** Warm Cookie Espresso + Amber Gold palette with `IBM Plex Sans` and `JetBrains Mono`.
- **Custom tech-cookie logo:** Redesigned icon set across `apps/app/icons/*`, favicon, loading splash screen, welcome screen (**Welcome to Cookieee**), title bar, and settings footer.
- **Streamlined UI:** Removed `Local Testing Status` sidebar card and `Ready to start playing?` subtitle; decoupled all direct `.vue` `invoke()` calls into service modules (`VUE_DIRECT_INVOKE_COUNT = 0`).

### 5. Performance & Resource Optimizations (8 GB RAM Friendly)

- Single-pass **SHA-1 + SHA-512** hashing during file downloads.
- Safe **8 GB RAM JVM default** (`-Xmx2560M`, keeping `-XX:-UseBASE64Intrinsics` for Java >= 17).
- **SQLite & background tasks:** Explicit WAL + `synchronous = NORMAL` + `temp_store = MEMORY` + `cache_size = -16000`, in-memory `ModrinthCredentials` cache, stopped the infinite 10s migration loop, moved zip extraction and Discord IPC into `spawn_blocking`, and respected `max_concurrent_downloads`.
- **Lower idle/background overhead:** UI hibernation while Minecraft runs (`game-running-hibernated`), paused Three.js preview loop when hidden or playing, and reduced Skins page polling (`250ms` -> `2000ms`, skipped when hidden).
- Gated `devtools` off by default in release builds; recommended `[profile.release-with-thin-lto]` (`-j 2`) for 8 GB RAM machines.

### 6. Repository Cleanup

- Removed unused upstream Modrinth branding assets, CI workflows, editor configs, side audit docs, unused patch, Nix/Docker configs, and unrelated upstream scripts from GitHub tracking (`.github/`, `.idea/`, `.vscode/`, `.mergify.yml`, `standards/`, `docs/audits/`, `AGENTS.md`, `.agents/`, `patches/markdown-it@13.0.1.patch`, `docker-compose.yml`, `.dockerignore`, `flake.nix`, `flake.lock`, `_typos.toml`, `tombi.toml`, `.nvmrc`, unused `scripts/*`, `modrinth-social-icon.png`, `modrinth_app.svg`) in accordance with `COPYING.md`.
- Core monorepo workspace packages in `apps/` and `packages/` remain intact to avoid breaking `pnpm install` or the Cargo workspace.
