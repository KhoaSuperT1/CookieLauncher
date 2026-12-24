# CookieLauncher

A customized fork of the open-source **Modrinth App** (`modrinth/code` — `apps/app`, `apps/app-frontend`, and `packages/app-lib` / `theseus`) built for personal use and local/LAN Minecraft server testing (`online-mode=false`).

- **Upstream snapshot:** `modrinth/code` @ `40db6f5` (`40db6f53103793ff08b8b725e09094a7091bba91`)
- **Merged base commit:** `f982c67` (preserving initial commit `e8b7805` on `main`, no force-push)
- **Latest release:** [`v1.0`](https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.0)
- **Comparison vs Modrinth App:** see [`CHANGELOG.md`](CHANGELOG.md)

## Goals & Core Invariants

1. **Preserve core APIs:** Keep full compatibility with **Modrinth API v2** (search, download, and update mods / resource packs / shaders), **Modrinth Launcher Meta**, and **Mojang Version Manifest** (game versions, assets, libraries, loader metadata).
2. **Isolate local data:** Rename `productName`, `mainBinaryName`, and window title to `CookieLauncher`, set `identifier` to `dev.khoasupert1.cookielauncher`, and move SQLite backups to `CookieLauncher/Backups/app-db` so official Modrinth App data is never touched.
3. **Dual authentication:** Keep default **Minecraft Premium (Microsoft OAuth)** sign-in intact alongside **Offline / Local Testing Profiles** (canonical Minecraft UUID v3 from `OfflinePlayer:<username>`).
4. **Zero gameplay regressions:** Do not alter mod dependency resolution, SHA-1/SHA-512 verification, classpath/natives assembly, or the Java >= 17 `-XX:-UseBASE64Intrinsics` (`CVE-2026-114938`) security flag.
5. **Disable upstream auto-updater (Option A):** Completely disable Modrinth's auto-updater so custom builds are never overwritten.

## Milestones

| Milestone | Scope                                                                                                  | Status   | Verified Results                                                                                                                                                                                                                                                                                        |
| :-------- | :----------------------------------------------------------------------------------------------------- | :------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **M0**    | Toolchain setup, merge upstream `40db6f5`, isolate app identity, baseline build/test, `README.md`      | Complete | `pnpm install`, `@modrinth/app-frontend` build, `cargo clippy` (`theseus` + `theseus_gui`), `cargo test -p theseus --lib` (`73 passed; 0 failed`)                                                                                                                                                       |
| **M1**    | Parallel deep audits (Agent 1: Performance & Resources; Agent 2: Front-end UI/UX Architecture)         | Complete | Verified source paths and published [`PERF_RESOURCE_AUDIT.md`](docs/audits/PERF_RESOURCE_AUDIT.md) and [`FRONTEND_UI_AUDIT.md`](docs/audits/FRONTEND_UI_AUDIT.md) (read-only, zero fabricated runtime numbers)                                                                                          |
| **M2**    | Offline / Local Testing Profile (canonical Offline UUID v3 `OfflinePlayer:<username>`)                 | Complete | `cargo clippy` (`exit 0`), `theseus --lib` (`78 passed; 0 failed`, cross-checked against Java 21 `UUID.nameUUIDFromBytes`), `@modrinth/app-frontend` build (`exit 0`, 4600 modules)                                                                                                                     |
| **M3**    | Remove ads, hosting promos, ad webview, and telemetry while keeping Modrinth API v2 & Mojang APIs      | Complete | `cargo clippy` (`exit 0`), `theseus --lib` (`80 passed; 0 failed`), `@modrinth/app-frontend` build (`4369` modules); CSP trimmed, ad plugin & analytics disabled                                                                                                                                        |
| **M4**    | Disable upstream auto-updater completely (Option A)                                                    | Complete | `cargo clippy` (`exit 0`), `theseus --lib` (`80 passed; 0 failed`), `theseus_gui` (`3 passed; 0 failed`), `dist/` scan `0` hits for `plugin:updater\|check` and `launcher-files.modrinth.com/updates.json`                                                                                              |
| **M5**    | Zero-regression performance optimizations (tuned for 8 GB RAM Windows hosts)                           | Complete | Single-pass SHA-1 + SHA-512, 8 GB safe JVM default (`-Xmx2560M`), SQLite WAL + PRAGMAs, bounded concurrency, UI hibernation; `theseus --lib` (`83 passed; 0 failed`), `theseus_gui` (`3 passed; 0 failed`)                                                                                              |
| **M6**    | UI/UX redesign (Espresso + Amber theme), IPC decoupling, and code/config rebrand                       | Complete | `cookielauncher-theme.css`, `CookieLogo.vue`, `IBM Plex Sans` + `JetBrains Mono`, `VUE_DIRECT_INVOKE_COUNT=0` (down from `15`), `cargo clippy` (`exit 0`)                                                                                                                                               |
| **M7**    | Close remaining items, offline/dual-auth integration tests, live API checks, release build, smoke test | Complete | `dist/` `0` hits across all prohibited strings, `theseus --lib` (`85 passed`), `theseus_gui` (`3 passed`), live API HTTP `200`, `release-with-thin-lto` (`54.7 MiB`), isolated smoke test (Rust `81.14` MiB + 6 WebView2 `588.03` MiB WS, SQLite WAL + `is_offline` + `mc_memory_max=2560`, `0` panics) |
| **Post**  | UI polish, dual-auth coexistence test, redesigned tech-cookie brand icons, repo cleanup, `v1.0`        | Complete | Removed `Local Testing Status` card, updated welcome screen to `Welcome to Cookieee`, added `dual_microsoft_premium_and_offline_accounts_coexist` (`86 passed; 0 failed`), replaced app/splash/welcome/favicon icons (`54.69 MiB` exe), untracked 86 unused upstream branding/CI/internal files         |

## Build & Run Release (Windows, 2026)

### Verified Toolchain

- **Node.js:** `v22.23.4` (`package.json` declares `engines.node >= 24.15.0`, while `pnpm install` and `@modrinth/app-frontend` build succeed on Node 22)
- **pnpm:** `12.11.2` (via global `12.30.1`)
- **Rust:** `rustup 1.29.3`, pinned `1.95.0-x86_64-pc-windows-msvc`
- **C++ Build Tools:** Visual Studio 2022 Build Tools (`MSVC 14.44.35207`)
- **JDK:** OpenJDK Temurin `21.0.8` (required by `packages/app-lib/build.rs` Gradle build)
- **WebView2 Runtime:** `159.0.4402.78`

### Commands

```powershell
pnpm install
Copy-Item "packages/app-lib/.env.prod" "packages/app-lib/.env"
pnpm -w i18n:coverage
pnpm turbo run build --filter=@modrinth/app-frontend

$env:SQLX_OFFLINE = "true"
# Recommended for 8 GB RAM hosts (avoids fat-LTO swap thrashing)
cargo build --profile release-with-thin-lto -p theseus_gui -j 2
.\target\release-with-thin-lto\theseus_gui.exe

# Optional for 16 GB+ RAM hosts
cargo build --release -p theseus_gui
```

## Verification Summary

- **Frontend & Bundle Hygiene:** `pnpm -w i18n:coverage && pnpm turbo run build --filter=@modrinth/app-frontend` (`exit 0`, `4350` modules). `apps/app-frontend/dist/` verified `0` hits for `modrinth-app-logo`, `modrinth-social-icon`, `Local Testing Status`, `sentry.io`, `tally.so`, `plugin:ads|`, `pk_test_51JbFx`, `appCriticalAnnouncement.json`, `modrinth.plus`, `plugin:updater|check`, and `launcher-files.modrinth.com/updates.json`; `Welcome to Cookieee` = `1`; `cookie-icon.svg` and `cookie-welcome-icon*` present; `VUE_DIRECT_INVOKE_COUNT = 0`.
- **Rust Checks & Tests:** `cargo clippy -p theseus -p theseus_gui --all-targets` (`exit 0`, `0` errors, 8 pre-existing upstream warnings), `cargo test -p theseus --lib` (`86 passed; 0 failed`), `cargo test -p theseus_gui --bin theseus_gui` (`3 passed; 0 failed`).
- **Live API Smoke Checks:** `https://api.modrinth.com/v2/search?query=sodium&limit=1` (HTTP `200`, `hits=1`, `sodium`), `https://launcher-meta.modrinth.com/minecraft/v0/manifest.json` (HTTP `200`, `latest.release=26.4.1`, `936` versions), `https://piston-meta.mojang.com/mc/game/version_manifest_v2.json` (HTTP `200`, `latest.release=26.4.1`, `936` versions).
- **Isolated Runtime Smoke Test (M7 build, `2026-12-24` — full details in [`PERF_RESOURCE_AUDIT.md` Section 6](docs/audits/PERF_RESOURCE_AUDIT.md)):**

| Metric                                         | Measured Value (`2026-12-24`)                                                         |
| :--------------------------------------------- | :------------------------------------------------------------------------------------ |
| Binary (`release-with-thin-lto`, `-j 2`, M7)   | `57,354,752` bytes (`54.7 MiB`) (`v1.0` rebuilt w/ new icons: `54.69 MiB`)            |
| Main Rust process (cold idle, 12s)             | `81.14 MiB` WS / `34.44 MiB` Private                                                  |
| `msedgewebview2.exe` (6 child procs, idle 12s) | `588.03 MiB` WS / `358.57 MiB` Private                                                |
| Combined cold idle RAM (Rust + WebView2)       | `669.17 MiB` WS / `393.01 MiB` Private                                                |
| SQLite (`app.db` under `THESEUS_CONFIG_DIR`)   | `journal_mode=wal`, `is_offline` column, `mc_memory_max=2560`, `installation_id=None` |
| Startup log (`session_20261224_064209.log`)    | `Loading CookieLauncher!`, `0` panics, `0` `ads-window`, `0` updater checks           |

## Manual Local Server Testing (`online-mode=false`)

1. Run `CookieLauncher-v1.0-windows-x64.exe` (from the `v1.0` release) or `.\target\release-with-thin-lto\theseus_gui.exe`.
2. In the sidebar account card, choose either **Sign in to Minecraft** (Microsoft OAuth) or **Add offline profile** (`3–16` ASCII letters, numbers, or underscores). Offline profiles generate a canonical UUID v3 (`OfflinePlayer:<username>`) and pass `--userType legacy --accessToken 0` on launch.
3. Create or select a Minecraft instance and install mods/plugins via Modrinth API v2.
4. Set `online-mode=false` in your local server's `server.properties` (Paper/Purpur/Fabric/Vanilla), start the server, launch the game, and join `127.0.0.1:25565` (or your LAN IP).
5. **Honest note:** Automated verification covers offline CLI argument contracts and isolated launcher startup, not launching a live Minecraft window into a running `online-mode=false` server.

## License & Branding

- **License:** Upstream `modrinth/code` distributes `apps/app`, `apps/app-frontend`, and `packages/app-lib` under **GPL-3.0-only** (see `apps/app/LICENSE`, `apps/app/COPYING.md`, and `packages/app-lib/COPYING.md`). Inherited source files remain under their original licenses; the root MIT `LICENSE` is kept from the repository's initial commit.
- **Branding:** Unused upstream Modrinth branding assets (`.github/assets/`, `.idea/icon.svg`, `modrinth-social-icon.png`, `modrinth_app.svg`) were removed from GitHub tracking in compliance with `COPYING.md` and replaced with the custom **CookieLauncher** tech-cookie icon set.
