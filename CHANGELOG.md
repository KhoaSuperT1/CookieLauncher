# Changelog — CookieLauncher vs Modrinth App

A concise summary of the key differences between **CookieLauncher (`v1.2`)** and upstream **Modrinth App** (`modrinth/code` @ `40db6f5`, 2026).

## What's New in v1.2

- **Dual-Mode Edition Selector (`/`):** Choose between **Java Edition** (`/java/*`) and **Bedrock Edition** (`/bedrock/*`) from a unified launcher shell with warm dark Cookie theming and lazy Java backend initialization (`window-controls.vue` and `App.vue` avoid blocking on `theseus::State::get()` until `/java` is entered).
- **Pure Rust `packages/bedrock-core` engine:** Isolated `bedrock.db` SQLite WAL database under `%APPDATA%\CookieLauncher\bedrock\`, WinRT `PackageManager` registration/unregistration (`PreserveApplicationData`) & launch polling, Developer Mode detection, and `BedrockPackageBackend` trait abstraction with GDK `1.21.120+` `.msixvc` detection guard (`GDK_FORMAT_PENDING`).
- **Resumable WU SOAP streaming downloader & extractor:** Targets `client.asmx/secured` (`GetExtendedUpdateInfo2`), filters out `.blockmap` and encrypted `.eappx`/`.eappxbundle`/`.emsix`/`.emsixbundle` URLs, verifies `<FileDigest>` SHA-1/SHA-256 incrementally, supports HTTP `Range` resume with strict `Content-Range` checks, rejects HTML/JSON/XML payloads, uses zero-DOM streaming `versions.json.min` parsing, honors `keep_downloaded_packages`, and applies Windows long-path (`\\?\`) support.
- **`com.mojang` isolation, backups & recovery:** Process-lock guards, reparse/junction detection with BedrockLauncher migration guidance, streaming `.zip` backup/restore (including restoring backups of deleted installations directly to live `com.mojang`), atomic directory swap with `sync_data`, throttled progress reporting, boot orphan temp sweeping across default/custom/live-parent directories (preserving `.rollback-*` and `downloads/*.part`), and fail-closed WinRT registration checks on version removal.
- **Bedrock Edition Vue 3 UI:** Play, Installations, Versions, and Settings views under `.bedrock-theme` with `bedrock_` typed IPC isolated to `apps/app-frontend/src/platform/bedrock/ipc.ts`, native directory picker (`bedrockPickDirectory`), honest unconfirmed-launch warnings, accurate backup restore notes, and `uwp_query_warning` display.
- **Version bumped** to `1.2.0` in `apps/app/Cargo.toml` and `apps/app-frontend/package.json`.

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
