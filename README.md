<div align="center">

<img src="apps/app/icons/icon.png" alt="CookieLauncher Logo" width="96" height="96" />

# CookieLauncher

**A lightweight, privacy-focused Dual-Mode Minecraft launcher (Java + Bedrock Edition) forked from Modrinth App — with dual Microsoft Premium + Offline Java auth, pure Rust Bedrock UWP management, and smoother 8 GB RAM performance**

<p>
  <a href="https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.4.1-hotfix"><img src="https://img.shields.io/badge/Release-v1.4.1--hotfix-F59E0B?style=for-the-badge&logo=github&logoColor=white" alt="Release v1.4.1-hotfix" /></a>
  <img src="https://img.shields.io/badge/Rust-1.95-DEA584?style=for-the-badge&logo=rust&logoColor=black" alt="Rust 1.95" />
  <img src="https://img.shields.io/badge/Tauri-v2-24C8DB?style=for-the-badge&logo=tauri&logoColor=black" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Vue-3-4FC08D?style=for-the-badge&logo=vuedotjs&logoColor=white" alt="Vue 3" />
</p>
<p>
  <img src="https://img.shields.io/badge/Windows-x64-0078D4?style=for-the-badge&logo=windows&logoColor=white" alt="Windows x64" />
  <img src="https://img.shields.io/badge/Privacy-No%20Ads%20%2F%20No%20Telemetry-16A34A?style=for-the-badge" alt="No Ads or Telemetry" />
  <img src="https://img.shields.io/badge/Auth-Microsoft%20%2B%20Offline-D97706?style=for-the-badge" alt="Microsoft and Offline Auth" />
  <img src="https://img.shields.io/badge/Updater-GitHub%20Releases-D97706?style=for-the-badge" alt="GitHub Releases Updater" />
  <img src="https://img.shields.io/badge/SQLite-WAL%20Mode-003B57?style=for-the-badge&logo=sqlite&logoColor=white" alt="SQLite WAL" />
  <img src="https://img.shields.io/badge/License-GPL--3.0-B45309?style=for-the-badge" alt="GPL-3.0" />
</p>

<p>
  <a href="https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.4.1-hotfix">Download v1.4.1-hotfix</a>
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

## What's Different in v1.3.4

See [`CHANGELOG.md`](CHANGELOG.md) for the complete comparison against upstream Modrinth App.

| Area                    | Key Change                                                                                                                                                                               |
| :---------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Bedrock Directory Migration** | Safe directory switching & reset confirmation modal for both **Versions directory** (`General`) and **Backups directory** (`Backups & Data`): preflight checks (nested paths, conflicts, disk headroom, running game/active tasks), streaming copy with SHA-256 verification, Windows UWP dev-mode re-registration, atomic SQLite path rewrite, and old-folder cleanup only after commit (choosing **No** keeps the current folder untouched). |
| **GitHub Release Updater** | Opt-in updater against `KhoaSuperT1/CookieLauncher` GitHub Releases across Edition Selector, Java, and Bedrock (plus manual **Check for Updates** in Bedrock System settings). Supports per-version skip persistence, strict HTTPS host allowlist, size/PE `MZ`/optional SHA-256 verification, and safe executable-only replacement leaving all worlds, instances, settings, and backups untouched. Upstream Modrinth `tauri-plugin-updater` stays disabled. |
| **Offline Skin Hotfix** | Full offline account skin management (`offline_equipped_skins` SQLite table, bundled default + custom skin CRUD, Classic/Slim switching, 3D preview & sidebar head avatar, no `an online profile ... is not available` error) plus in-game offline skin rendering via an embedded localhost HTTP server and `TheseusAgent` authlib bytecode hooks (preserving SkinsRestorer textures on multiplayer servers). |
| **Dual-Mode (Java + Bedrock)** | Unified Edition Selector (`/`) separating **Java Edition** (`/java/*`, lazy-initialized) and **Bedrock Edition** (`/bedrock/*`, pure Rust `packages/bedrock-core` + isolated `bedrock.db` SQLite WAL v3, full **Release / Preview / Beta** ~536-version catalog, GDK `.msixvc` + UWP `.appx`, official Gaming Services `AddPackageAsync` + COM activation, 1-click Play, `com.mojang` backup/restore, and clean Java-styled UI). |
| **Java Auth & Perf** | Disabled and decoupled Modrinth Account login (`mr_auth`) from Minecraft auth (Microsoft OAuth + Offline only); added WebView2 low-memory mode & RAM trimming (`apps/app/src/performance.rs`), automatic G1GC / `UseCompactObjectHeaders` (Java 17+/25+), on-demand live log streaming, and lower background listener/preview/terminal overhead. |
| **Executable & Prompt** | Windows release binary named **`CookieLauncher.exe`** with a first-run prompt to create a Desktop shortcut icon (`CookieLauncher.lnk`). |
| **Dual Auth**           | Keeps default **Minecraft Premium (Microsoft OAuth)** login intact and adds **Offline Profiles** (`3–16` chars, canonical UUID v3 `OfflinePlayer:<username>`, `--userType legacy`).      |
| **Privacy Cleanup**     | Disables the `ads` plugin / secondary `ads-window`, Hosting promos, Modrinth+, Intercom, SurveyPopup, Sentry, Tally, and analytics (`installation_id` cleared). Tightened CSP allowlist. |
| **Upstream Updater Off** | Upstream Modrinth `tauri-plugin-updater` remains optional (off by default) and `are_updates_enabled()` stays `false` so CookieLauncher is never overwritten by official Modrinth releases; updates come strictly from CookieLauncher's opt-in GitHub Releases updater. |
| **Brand & UI Redesign** | **Warm Cookie Espresso + Amber Gold** theme (`IBM Plex Sans` + `JetBrains Mono`), redesigned **tech-cookie** icon set across app/splash/welcome/favicon, **Welcome to Cookieee** screen. |
| **Performance (8 GB)**  | Single-pass SHA-1 + SHA-512 hashing, safe `-Xmx2560M` JVM default (keeps `-XX:-UseBASE64Intrinsics`), SQLite WAL + PRAGMAs, `ModrinthCredentials` cache, UI hibernation while playing.   |
| **Repository Cleanup**  | Isolated identity (`dev.khoasupert1.cookielauncher`); removed unused upstream Modrinth branding, CI, editor configs, and side docs from GitHub tracking.                                 |

---

## Architecture Overview

```mermaid
flowchart LR
    UI["Vue 3 Front-end<br/>(apps/app-frontend)"] --> IPC_J["Java IPC<br/>(platform/app-lib)"]
    UI --> IPC_B["Bedrock IPC<br/>(platform/bedrock/ipc.ts)"]
    UI --> IPC_U["Updater IPC<br/>(platform/updater/ipc.ts)"]
    IPC_J --> SHELL["Tauri v2 Shell<br/>(apps/app)"]
    IPC_B --> SHELL
    IPC_U --> SHELL
    SHELL --> JAVA["Java Core: theseus<br/>(packages/app-lib)"]
    SHELL --> BEDROCK["Bedrock Core<br/>(packages/bedrock-core)"]
    JAVA --> DB_J["SQLite WAL<br/>(app.db)"]
    JAVA --> API_J["Modrinth API v2 &<br/>Mojang Manifest"]
    JAVA --> MC_J["Minecraft JVM<br/>(msa or legacy)"]
    BEDROCK --> DB_B["SQLite WAL<br/>(bedrock.db)"]
    BEDROCK --> WINRT["Windows WinRT PackageManager<br/>& WU SOAP"]
```

- **Zero direct `invoke()` in `.vue` files:** Java IPC goes through `platform/app-lib`, Bedrock `@tauri-apps/*` calls are isolated to `apps/app-frontend/src/platform/bedrock/ipc.ts`, and updater `@tauri-apps/*` calls are isolated to `apps/app-frontend/src/platform/updater/ipc.ts`.
- **Isolated local data:** Java Edition stores config/profiles under `dev.khoasupert1.cookielauncher` (`app.db`) and SQLite backups under `CookieLauncher/Backups/app-db`. Bedrock Edition stores its database, downloads, installations, and `com.mojang` backups separately under `%APPDATA%\CookieLauncher\bedrock\` (`bedrock.db`), leaving official Modrinth App data untouched.

---

## Quick Start (Pre-built Release)

1. Download **`CookieLauncher-v1.3.4-windows-x64.exe`** from [`v1.3.4`](https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.3.4) (or build locally from source below).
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

- **Bedrock Core Tests (`v1.3.4`, `2026-12-27`):** `cargo test -p bedrock-core` (`exit 0`, `54 passed; 0 failed`, `1.19s`; includes `dir_migration` suites for versions migration + DB rewrite + source cleanup, backups migration + restore + reset to default, and nested/conflict/same-dir guards including preview conflict checks).
- **App Shell / Updater Tests (`v1.3.4`, `2026-12-27`):** `$env:SQLX_OFFLINE="true"; cargo test -p theseus_gui --bin CookieLauncher` (`exit 0`, `13 passed; 0 failed`, `0.62s`; includes 8 `github_updater` unit tests including Windows `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP` spawn + PowerShell AST parse verification, plus `updates_are_permanently_disabled`).
- **Rust Clippy (`v1.3.4`, `2026-12-27`):** `$env:SQLX_OFFLINE="true"; cargo clippy -p bedrock-core -p theseus_gui --all-targets` (`exit 0`, 0 warnings in modified/added files; pre-existing warning remains in `apps/app/src/performance.rs:38`).
- **Frontend (`v1.3.4`, `2026-12-27`):** `pnpm --filter @modrinth/app-frontend run build` (`vue-tsc --noEmit && vite build`, `exit 0`, `4353` modules transformed, `built in 24.39s`). All Bedrock and updater `@tauri-apps/*` imports are isolated to `platform/bedrock/ipc.ts` and `platform/updater/ipc.ts`.
- **Release Binary (`v1.3.4`, `2026-12-27`):** `$env:SQLX_OFFLINE="true"; cargo build --profile release-with-thin-lto -p theseus_gui -j 2` (`exit 0`, `13m 15s`, `0` warnings in modified/added files; pre-existing warnings remain in `packages/app-lib/src/state/mr_auth.rs:112` and `apps/app/src/api/logs.rs:16`). Binary: `target/release-with-thin-lto/CookieLauncher.exe` — `57,652,224` bytes (`54.98 MiB`), SHA-256 `AA12853E7BB8E5F71AFF1CD0F9D3F06D97DB1FE03B4978FBCE87E8892DD2C092`.
- **Previous Java Agent Baseline (`v1.3.3`, `2026-12-26`):** `cd packages/app-lib/java; .\gradlew.bat spotlessCheck test build --no-daemon` (`exit 0`, `BUILD SUCCESSFUL in 21s`; `OfflineSkinAgentTest` `3/3` passed).
- **Historical Isolated Runtime Smoke Test (`v1.1 / M7 build`, `2026-12-24`):**

| Metric                                         | Measured Value (`v1.1 / M7`, `2026-12-24`)                                            |
| :--------------------------------------------- | :------------------------------------------------------------------------------------ |
| Binary (`release-with-thin-lto`, `-j 2`)       | `57,354,752` bytes (`54.7 MiB`) — `v1.0` w/ new icons: `54.69 MiB`                    |
| Main Rust process (cold idle, 12s)             | `81.14 MiB` WS / `34.44 MiB` Private                                                  |
| `msedgewebview2.exe` (6 child procs, idle 12s) | `588.03 MiB` WS / `358.57 MiB` Private                                                |
| Combined cold idle RAM (Rust + WebView2)       | `669.17 MiB` WS / `393.01 MiB` Private                                                |
| SQLite (`app.db` under `THESEUS_CONFIG_DIR`)   | `journal_mode=wal`, `is_offline` column, `mc_memory_max=2560`, `installation_id=None` |
| Startup log (`session_20261224_064209.log`)    | `Loading CookieLauncher!`, `0` panics, `0` `ads-window`, `0` updater checks           |

> **Honest note:** All `v1.3.4` automated checks (Rust unit tests in `bedrock-core` and `theseus_gui`, clippy on touched files, frontend typecheck/build, and the Windows `release-with-thin-lto` binary build) pass. Live interactive end-to-end verification inside the running `CookieLauncher.exe` GUI — including OS folder pickers, UWP dev-mode re-registration against a live installed Bedrock package, and in-place binary replacement from a live GitHub Release newer than `v1.3.4` — is still pending.

---

## License & Branding

- **License:** Upstream `modrinth/code` distributes `apps/app`, `apps/app-frontend`, and `packages/app-lib` under **GPL-3.0-only** (see `apps/app/LICENSE`, `apps/app/COPYING.md`, and `packages/app-lib/COPYING.md`). Inherited source files remain under their original licenses; the root MIT `LICENSE` is kept from the repository's initial commit.
- **Branding:** Unused upstream Modrinth branding assets (`.github/assets/`, `.idea/icon.svg`, `modrinth-social-icon.png`, `modrinth_app.svg`) were removed from GitHub tracking in compliance with `COPYING.md` and replaced with the custom **CookieLauncher** tech-cookie icon set.
