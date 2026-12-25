<div align="center">

<img src="apps/app/icons/icon.png" alt="CookieLauncher Logo" width="96" height="96" />

# CookieLauncher

**A lightweight, privacy-focused Dual-Mode Minecraft launcher (Java + Bedrock Edition) forked from Modrinth App — with dual Microsoft Premium + Offline Java auth, pure Rust Bedrock UWP management, and smoother 8 GB RAM performance**

<p>
  <a href="https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.2"><img src="https://img.shields.io/badge/Release-v1.2-F59E0B?style=for-the-badge&logo=github&logoColor=white" alt="Release v1.2" /></a>
  <img src="https://img.shields.io/badge/Rust-1.95-DEA584?style=for-the-badge&logo=rust&logoColor=black" alt="Rust 1.95" />
  <img src="https://img.shields.io/badge/Tauri-v2-24C8DB?style=for-the-badge&logo=tauri&logoColor=black" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Vue-3-4FC08D?style=for-the-badge&logo=vuedotjs&logoColor=white" alt="Vue 3" />
</p>
<p>
  <img src="https://img.shields.io/badge/Windows-x64-0078D4?style=for-the-badge&logo=windows&logoColor=white" alt="Windows x64" />
  <img src="https://img.shields.io/badge/Privacy-No%20Ads%20%2F%20No%20Telemetry-16A34A?style=for-the-badge" alt="No Ads or Telemetry" />
  <img src="https://img.shields.io/badge/Auth-Microsoft%20%2B%20Offline-D97706?style=for-the-badge" alt="Microsoft and Offline Auth" />
  <img src="https://img.shields.io/badge/Auto--Updater-Disabled-6B7280?style=for-the-badge" alt="Auto-Updater Disabled" />
  <img src="https://img.shields.io/badge/SQLite-WAL%20Mode-003B57?style=for-the-badge&logo=sqlite&logoColor=white" alt="SQLite WAL" />
  <img src="https://img.shields.io/badge/License-GPL--3.0-B45309?style=for-the-badge" alt="GPL-3.0" />
</p>

<p>
  <a href="https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.2">Download v1.2</a>
  ·
  <a href="CHANGELOG.md">Changelog vs Modrinth App</a>
  ·
  <a href="#build--run-windows">Build from Source</a>
</p>

</div>

---

> [!NOTE]
> **CookieLauncher** is simply built for **better privacy**, **players who do not have a Minecraft Premium account** (offline profiles alongside full Microsoft Premium support), and a **smoother, lighter experience** — especially on everyday 8 GB RAM machines.
>
> Upstream snapshot: `modrinth/code` @ `40db6f5`. Core APIs (**Modrinth API v2**, **Modrinth Launcher Meta**, and **Mojang Version Manifest**) remain fully intact.

---

## Previews

<p align="center">
  <img src="apps/app/assets/welcome-preview.png" alt="CookieLauncher Welcome Screen" width="100%" />
</p>

<p align="center">
  <img src="apps/app/assets/discover-preview.png" alt="CookieLauncher Discover Mods" width="100%" />
</p>

---

## What's Different in v1.2

See [`CHANGELOG.md`](CHANGELOG.md) for the complete comparison against upstream Modrinth App.

| Area                    | Key Change                                                                                                                                                                               |
| :---------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Dual-Mode (Java + Bedrock)** | Unified Edition Selector (`/`) separating **Java Edition** (`/java/*`, lazy-initialized) and **Bedrock Edition** (`/bedrock/*`, pure Rust `packages/bedrock-core` + isolated `bedrock.db` SQLite WAL + WinRT `PackageManager` + WU SOAP streaming downloader with `<FileDigest>` SHA-1/SHA-256 & HTTP `Range` resume + `com.mojang` backup/restore + GDK `1.21.120+` detection guard). |
| **Executable & Prompt** | Windows release binary named **`CookieLauncher.exe`** with a first-run prompt to create a Desktop shortcut icon (`CookieLauncher.lnk`). |
| **Dual Auth**           | Keeps default **Minecraft Premium (Microsoft OAuth)** login intact and adds **Offline Profiles** (`3–16` chars, canonical UUID v3 `OfflinePlayer:<username>`, `--userType legacy`).      |
| **Privacy Cleanup**     | Disables the `ads` plugin / secondary `ads-window`, Hosting promos, Modrinth+, Intercom, SurveyPopup, Sentry, Tally, and analytics (`installation_id` cleared). Tightened CSP allowlist. |
| **Auto-Updater Off**    | `tauri-plugin-updater` made optional (off by default) and `checkUpdates()` disabled so custom builds are never overwritten.                                                              |
| **Brand & UI Redesign** | **Warm Cookie Espresso + Amber Gold** theme (`IBM Plex Sans` + `JetBrains Mono`), redesigned **tech-cookie** icon set across app/splash/welcome/favicon, **Welcome to Cookieee** screen. |
| **Performance (8 GB)**  | Single-pass SHA-1 + SHA-512 hashing, safe `-Xmx2560M` JVM default (keeps `-XX:-UseBASE64Intrinsics`), SQLite WAL + PRAGMAs, `ModrinthCredentials` cache, UI hibernation while playing.   |
| **Repository Cleanup**  | Isolated identity (`dev.khoasupert1.cookielauncher`); removed unused upstream Modrinth branding, CI, editor configs, and side docs from GitHub tracking.                                 |

---

## Architecture Overview

```mermaid
flowchart LR
    UI["Vue 3 Front-end<br/>(apps/app-frontend)"] --> IPC["Typed Tauri IPC<br/>(platform/app-lib)"]
    IPC --> SHELL["Tauri v2 Shell<br/>(apps/app)"]
    SHELL --> CORE["theseus Core Library<br/>(packages/app-lib)"]
    CORE --> DB["SQLite WAL<br/>(app.db)"]
    CORE --> API["Modrinth API v2 &<br/>Mojang Manifest"]
    CORE --> MC["Minecraft JVM<br/>(msa or legacy)"]
```

- **Zero direct `invoke()` in `.vue` files:** all front-end IPC calls go through typed service adapters (`VUE_DIRECT_INVOKE_COUNT = 0`).
- **Isolated local data:** stores config/profiles under `dev.khoasupert1.cookielauncher` and SQLite backups under `CookieLauncher/Backups/app-db`, separate from the official Modrinth App.

---

## Quick Start (Pre-built Release)

1. Download the Windows x64 release from [`v1.2`](https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.2) (or build locally from source below).
2. Ensure **WebView2 Runtime** is available (pre-installed on Windows 10/11).
3. Launch **`CookieLauncher.exe`**. On first run, it will ask if you want to create a **CookieLauncher** shortcut icon on your Desktop.
4. Choose either:
   - **Sign in to Minecraft** (Microsoft Premium OAuth), or
   - **Add offline profile** (`3–16` ASCII letters, numbers, or underscores — ideal for local/LAN `online-mode=false` servers).
5. Create or select an instance, install mods/resource packs/shaders via Modrinth API v2, and play.

---

## Build & Run (Windows)

### Verified Toolchain

| Tool                | Version                                                 |
| :------------------ | :------------------------------------------------------ |
| **Node.js**         | `v22.23.4` (`package.json`: `>= 24.15.0`)               |
| **pnpm**            | `12.11.2` (via global `12.30.1`)                        |
| **Rust**            | `rustup 1.29.3`, pinned `1.95.0-x86_64-pc-windows-msvc` |
| **C++ Build Tools** | Visual Studio 2022 (`MSVC 14.44.35207`)                 |
| **JDK**             | OpenJDK Temurin `21.0.8`                                |
| **WebView2**        | `159.0.4402.78`                                         |

### Commands

```powershell
pnpm install
Copy-Item "packages/app-lib/.env.prod" "packages/app-lib/.env"
pnpm -w i18n:coverage
pnpm turbo run build --filter=@modrinth/app-frontend

$env:SQLX_OFFLINE = "true"
# Recommended for 8 GB RAM hosts (avoids fat-LTO swap thrashing)
cargo build --profile release-with-thin-lto -p theseus_gui -j 2
.\target\release-with-thin-lto\CookieLauncher.exe

# Optional for 16 GB+ RAM hosts
cargo build --release -p theseus_gui
```

---

## Verification Summary

- **Frontend & Bundle Hygiene:** `pnpm -w i18n:coverage && pnpm turbo run build --filter=@modrinth/app-frontend` (`exit 0`, `4350` modules). `dist/` scan confirmed `0` hits for `modrinth-app-logo`, `modrinth-social-icon`, `Local Testing Status`, `sentry.io`, `tally.so`, `plugin:ads|`, `pk_test_51JbFx`, `appCriticalAnnouncement.json`, `modrinth.plus`, `plugin:updater|check`, and `launcher-files.modrinth.com/updates.json`; `Welcome to Cookieee` = `1`; `cookie-icon.svg` and `cookie-welcome-icon*` present; `VUE_DIRECT_INVOKE_COUNT = 0`.
- **Rust Checks & Tests:** `cargo clippy -p theseus -p theseus_gui --all-targets` (`exit 0`, `0` errors, 8 pre-existing upstream warnings), `cargo test -p theseus --lib` (`86 passed; 0 failed`), `cargo test -p theseus_gui --bin theseus_gui` (`3 passed; 0 failed`).
- **Live API Checks:** `api.modrinth.com/v2/search?query=sodium&limit=1` (HTTP `200`), `launcher-meta.modrinth.com/minecraft/v0/manifest.json` (HTTP `200`, `26.4.1`, `936` versions), `piston-meta.mojang.com/mc/game/version_manifest_v2.json` (HTTP `200`, `26.4.1`, `936` versions).
- **Isolated Runtime Smoke Test (M7 build, `2026-12-24`):**

| Metric                                         | Measured Value (`2026-12-24`)                                                         |
| :--------------------------------------------- | :------------------------------------------------------------------------------------ |
| Binary (`release-with-thin-lto`, `-j 2`)       | `57,354,752` bytes (`54.7 MiB`) — `v1.0` w/ new icons: `54.69 MiB`                    |
| Main Rust process (cold idle, 12s)             | `81.14 MiB` WS / `34.44 MiB` Private                                                  |
| `msedgewebview2.exe` (6 child procs, idle 12s) | `588.03 MiB` WS / `358.57 MiB` Private                                                |
| Combined cold idle RAM (Rust + WebView2)       | `669.17 MiB` WS / `393.01 MiB` Private                                                |
| SQLite (`app.db` under `THESEUS_CONFIG_DIR`)   | `journal_mode=wal`, `is_offline` column, `mc_memory_max=2560`, `installation_id=None` |
| Startup log (`session_20261224_064209.log`)    | `Loading CookieLauncher!`, `0` panics, `0` `ads-window`, `0` updater checks           |

> **Honest note:** Automated tests verify dual-auth SQLite coexistence, offline CLI launch arguments, and isolated launcher startup — they do not automate launching a live Minecraft window into a running `online-mode=false` server.

---

## License & Branding

- **License:** Upstream `modrinth/code` distributes `apps/app`, `apps/app-frontend`, and `packages/app-lib` under **GPL-3.0-only** (see `apps/app/LICENSE`, `apps/app/COPYING.md`, and `packages/app-lib/COPYING.md`). Inherited source files remain under their original licenses; the root MIT `LICENSE` is kept from the repository's initial commit.
- **Branding:** Unused upstream Modrinth branding assets (`.github/assets/`, `.idea/icon.svg`, `modrinth-social-icon.png`, `modrinth_app.svg`) were removed from GitHub tracking in compliance with `COPYING.md` and replaced with the custom **CookieLauncher** tech-cookie icon set.
