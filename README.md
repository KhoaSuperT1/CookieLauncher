<div align="center">

<img src="apps/app/icons/icon.png" alt="CookieLauncher Logo" width="96" height="96" />

# CookieLauncher

**A lightweight, privacy-focused Dual-Mode Minecraft launcher (Java + Bedrock Edition) forked from Modrinth App — with dual Microsoft Premium + Offline Java auth, pure Rust Bedrock UWP management, and smoother 8 GB RAM performance**

<p>
  <a href="https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.3.2"><img src="https://img.shields.io/badge/Release-v1.3.2-F59E0B?style=for-the-badge&logo=github&logoColor=white" alt="Release v1.3.2" /></a>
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
  <a href="https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.3.2">Download v1.3.2</a>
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
  <img src="apps/app/assets/edition-selector-preview.png" alt="CookieLauncher Edition Selector" width="100%" />
</p>

<p align="center">
  <img src="apps/app/assets/welcome-preview.png" alt="CookieLauncher Welcome Screen" width="100%" />
</p>

<p align="center">
  <img src="apps/app/assets/discover-preview.png" alt="CookieLauncher Discover Mods" width="100%" />
</p>

<p align="center">
  <img src="apps/app/assets/bedrock-preview.png" alt="CookieLauncher Bedrock Edition" width="100%" />
</p>

---

## What's Different in v1.3.2

See [`CHANGELOG.md`](CHANGELOG.md) for the complete comparison against upstream Modrinth App.

| Area                    | Key Change                                                                                                                                                                               |
| :---------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Dual-Mode (Java + Bedrock)** | Unified Edition Selector (`/`) separating **Java Edition** (`/java/*`, lazy-initialized) and **Bedrock Edition** (`/bedrock/*`, pure Rust `packages/bedrock-core` + isolated `bedrock.db` SQLite WAL v3, full **Release / Preview / Beta** ~536-version catalog, GDK `.msixvc` + UWP `.appx`, official Gaming Services `AddPackageAsync` + COM activation, 1-click Play, `com.mojang` backup/restore, and clean Java-styled UI). |
| **Java Auth & Perf** | Disabled and decoupled Modrinth Account login (`mr_auth`) from Minecraft auth (Microsoft OAuth + Offline only); added WebView2 low-memory mode & RAM trimming (`apps/app/src/performance.rs`), automatic G1GC / `UseCompactObjectHeaders` (Java 17+/25+), on-demand live log streaming, and lower background listener/preview/terminal overhead. |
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
    UI["Vue 3 Front-end<br/>(apps/app-frontend)"] --> IPC_J["Java IPC<br/>(platform/app-lib)"]
    UI --> IPC_B["Bedrock IPC<br/>(platform/bedrock/ipc.ts)"]
    IPC_J --> SHELL["Tauri v2 Shell<br/>(apps/app)"]
    IPC_B --> SHELL
    SHELL --> JAVA["Java Core: theseus<br/>(packages/app-lib)"]
    SHELL --> BEDROCK["Bedrock Core<br/>(packages/bedrock-core)"]
    JAVA --> DB_J["SQLite WAL<br/>(app.db)"]
    JAVA --> API_J["Modrinth API v2 &<br/>Mojang Manifest"]
    JAVA --> MC_J["Minecraft JVM<br/>(msa or legacy)"]
    BEDROCK --> DB_B["SQLite WAL<br/>(bedrock.db)"]
    BEDROCK --> WINRT["Windows WinRT PackageManager<br/>& WU SOAP"]
```

- **Zero direct `invoke()` in `.vue` files:** Java IPC goes through `platform/app-lib`, and all Bedrock `@tauri-apps/*` calls are isolated to `apps/app-frontend/src/platform/bedrock/ipc.ts`.
- **Isolated local data:** Java Edition stores config/profiles under `dev.khoasupert1.cookielauncher` (`app.db`) and SQLite backups under `CookieLauncher/Backups/app-db`. Bedrock Edition stores its database, downloads, installations, and `com.mojang` backups separately under `%APPDATA%\CookieLauncher\bedrock\` (`bedrock.db`), leaving official Modrinth App data untouched.

---

## Quick Start (Pre-built Release)

1. Download **`CookieLauncher-v1.3.2-windows-x64.exe`** from [`v1.3.2`](https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.3.2) (or build locally from source below).
2. Ensure **WebView2 Runtime** is available (pre-installed on Windows 10/11).
3. Launch **`CookieLauncher.exe`**. On first run, it will ask if you want to create a **CookieLauncher** shortcut icon on your Desktop.
4. From the Edition Selector (`/`), choose:
   - **Java Edition (`/java/*`):** Sign in with **Minecraft Premium** (Microsoft OAuth) or add an **Offline profile** (`3–16` ASCII letters, numbers, or underscores — ideal for local/LAN `online-mode=false` servers), then create/play instances with Modrinth API v2 content. *(Modrinth Account login is disabled and decoupled from Minecraft auth.)*
   - **Bedrock Edition (`/bedrock/*`, Windows):** Supports **Release**, **Preview** (`Microsoft.MinecraftWindowsBeta`), and legacy **Beta** builds across GDK `.msixvc` (`1.21.120+`, official Gaming Services) and UWP `.appx` (`<= 1.21.114.1`, Windows Developer Mode). Requires an official **Microsoft Store / Minecraft Bedrock license**.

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

- **Frontend (`v1.3.2`, `2026-12-26`):** `pnpm --filter @modrinth/app-frontend tsc:check && pnpm --filter @modrinth/app-frontend build` (`exit 0`, `4345` modules transformed, `22.06s`). All Bedrock `@tauri-apps/*` imports are isolated to `apps/app-frontend/src/platform/bedrock/ipc.ts`.
- **Rust Build (`v1.3.2`, `2026-12-26`):** `cargo build --profile release-with-thin-lto -p theseus_gui -j 2` (`exit 0`, `14m 56s`; 2 pre-existing warnings in `packages/app-lib/src/state/mr_auth.rs:112` and `apps/app/src/api/logs.rs:16`). No Rust source changed since `v1.3` (only `apps/app/Cargo.toml` version bump); previous `v1.3` checks (`cargo check -p bedrock-core --all-targets`, `cargo clippy -p bedrock-core --all-targets`, `cargo test -p bedrock-core` `51 passed; 0 failed`, `cargo test -p theseus_gui --bin CookieLauncher` `5 passed; 0 failed`) remain the latest Rust test baseline.
- **Historical Isolated Runtime Smoke Test (`v1.1 / M7 build`, `2026-12-24`):**

| Metric                                         | Measured Value (`v1.1 / M7`, `2026-12-24`)                                            |
| :--------------------------------------------- | :------------------------------------------------------------------------------------ |
| Binary (`release-with-thin-lto`, `-j 2`)       | `57,354,752` bytes (`54.7 MiB`) — `v1.0` w/ new icons: `54.69 MiB`                    |
| Main Rust process (cold idle, 12s)             | `81.14 MiB` WS / `34.44 MiB` Private                                                  |
| `msedgewebview2.exe` (6 child procs, idle 12s) | `588.03 MiB` WS / `358.57 MiB` Private                                                |
| Combined cold idle RAM (Rust + WebView2)       | `669.17 MiB` WS / `393.01 MiB` Private                                                |
| SQLite (`app.db` under `THESEUS_CONFIG_DIR`)   | `journal_mode=wal`, `is_offline` column, `mc_memory_max=2560`, `installation_id=None` |
| Startup log (`session_20261224_064209.log`)    | `Loading CookieLauncher!`, `0` panics, `0` `ads-window`, `0` updater checks           |

> **Honest note:** All `v1.3.2` build checks and the `v1.3` Rust test baseline pass. Live interactive Windows GUI testing for `v1.3.2` (switching real Microsoft Store UWP/GDK packages, live download/resume, and launching `minecraft.windows.exe` / a live Java `online-mode=false` server) is still pending.

---

## License & Branding

- **License:** Upstream `modrinth/code` distributes `apps/app`, `apps/app-frontend`, and `packages/app-lib` under **GPL-3.0-only** (see `apps/app/LICENSE`, `apps/app/COPYING.md`, and `packages/app-lib/COPYING.md`). Inherited source files remain under their original licenses; the root MIT `LICENSE` is kept from the repository's initial commit.
- **Branding:** Unused upstream Modrinth branding assets (`.github/assets/`, `.idea/icon.svg`, `modrinth-social-icon.png`, `modrinth_app.svg`) were removed from GitHub tracking in compliance with `COPYING.md` and replaced with the custom **CookieLauncher** tech-cookie icon set.
