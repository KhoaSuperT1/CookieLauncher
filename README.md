<div align="center">

<img src="apps/app/icons/icon.png" alt="CookieLauncher Logo" width="96" height="96" />

# CookieLauncher

**A lightweight, privacy-focused Minecraft launcher for both Java & Bedrock Edition on Windows.**

<p>
  <a href="https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.4.7"><img src="https://img.shields.io/badge/Release-v1.4.7-F59E0B?style=for-the-badge&logo=github&logoColor=white" alt="Release v1.4.7" /></a>
  <img src="https://img.shields.io/badge/Windows-x64-0078D4?style=for-the-badge&logo=windows&logoColor=white" alt="Windows x64" />
  <img src="https://img.shields.io/badge/Java%20%2B%20Bedrock-Dual%20Mode-D97706?style=for-the-badge" alt="Java and Bedrock Dual Mode" />
  <img src="https://img.shields.io/badge/Privacy-No%20Ads%20%2F%20No%20Telemetry-16A34A?style=for-the-badge" alt="No Ads or Telemetry" />
  <img src="https://img.shields.io/badge/Auth-Microsoft%20%2B%20Offline-D97706?style=for-the-badge" alt="Microsoft and Offline Auth" />
  <img src="https://img.shields.io/badge/License-GPL--3.0-B45309?style=for-the-badge" alt="GPL-3.0" />
</p>

<p>
  <a href="https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.4.7">Download v1.4.7</a>
  ·
  <a href="CHANGELOG.md">Changelog</a>
  ·
  <a href="#build-from-source-windows">Build from Source</a>
</p>

</div>

---

**CookieLauncher** is a fork of Modrinth App designed for players who want a clean, private, and smooth experience on everyday PCs (including 8 GB RAM laptops). Switch effortlessly between **Java Edition** and **Bedrock Edition**, play with either a **Microsoft account** or an **Offline profile**, and keep your worlds, mods, and backups isolated and safe.

---

## Previews

<p align="center">
  <img src="apps/app/assets/edition-selector-preview.png" alt="CookieLauncher Edition Selector" width="100%" />
</p>

<p align="center">
  <img src="apps/app/assets/welcome-preview.png" alt="CookieLauncher Java Edition" width="100%" />
</p>

<p align="center">
  <img src="apps/app/assets/discover-preview.png" alt="CookieLauncher Discover" width="100%" />
</p>

<p align="center">
  <img src="apps/app/assets/bedrock-preview.png" alt="CookieLauncher Bedrock Edition" width="100%" />
</p>

---

## Features

- **Dual-Mode (Java & Bedrock):** Pick between Java Edition and Bedrock Edition from one clean home screen with custom panorama-synced 3D Cookie & Tea titles for both editions and a non-intrusive featured showcase banner. Each edition keeps its own separate data so nothing overlaps or breaks existing installations.
- **Hardened Microsoft & Offline Accounts with Skins:** Sign in with your Microsoft account via an isolated incognito WebView2 login window, or create offline profiles (`3–16` characters) for LAN/offline servers — secured with Windows DPAPI token encryption at rest, token-redacted IPC and logging, custom skin management, Classic/Slim arm options, 3D preview, in-game offline skin display, and no third-party avatar requests via `mc-heads.net`.
- **Mods, Modpacks & Worlds:** Browse and install Java mods, modpacks, resource packs, and shaders directly inside the launcher, and manage local `.mrpack` files and instance shortcuts seamlessly.
- **Bedrock Version & Data Relocation:** Manage **Release**, **Preview**, and **Beta** Bedrock versions with one-click Play, safe relocation/reset for **Data Root**, **Versions**, and **Backups** (confirmation modal, SHA-256 verification, and rollback), and a **Clear cache** button in Bedrock Settings to free disk space without touching your game or worlds. *(Requires an official Microsoft Store / Minecraft Bedrock license.)*
- **Bedrock Worlds, Add-ons & GDK `1.21.120+` Safety:** Full isolation and backup/restore for both GDK `Users\<Account-ID>` worlds and `Users\Shared` packs (backward-compatible with older backups), built-in safe `.mcworld` / `.mcpack` / `.mcaddon` / `.mctemplate` importer from both **Play** and **Installations**, active/inactive folder routing, and **Preview** channel detection.
- **Built-in Safe Updater:** Checks for new CookieLauncher releases from GitHub, verifies file integrity and available disk space before installing, backs up the current executable with automatic rollback on failure, and never touches your worlds, mods, or settings.
- **Privacy First & Lightweight:** No ads, no tracking, no background pop-ups, and automatic hide-to-system-tray on Java & Bedrock game launch with WebView2 suspend and deep child-process memory trimming (dropping Task Manager Private Working Set from ~327 MB to ~7–12 MB while minimized/suspended on 8 GB RAM machines).

---

## Quick Start

1. Download **`CookieLauncher.exe`** from the [`v1.4.7` Release](https://github.com/KhoaSuperT1/CookieLauncher/releases/tag/v1.4.7).
2. Make sure **Microsoft Edge WebView2 Runtime** is installed (already included on Windows 10/11).
3. Run **`CookieLauncher.exe`**. On first launch, you can optionally create a **CookieLauncher** shortcut on your Desktop.
4. Choose **Java Edition** or **Bedrock Edition** and start playing.
   - **Tip (Bedrock Content Import):** Import `.mcworld`, `.mcpack`, `.mcaddon`, or `.mctemplate` files directly from **Play** (dock import icon) or **Installations** (`More → Import World / Pack`). If a file lives in OneDrive, download it locally first.
   - **Integrity Check:** You can verify **`CookieLauncher.exe`** against the **SHA-256** digest listed on the GitHub Release page.

Your data is stored separately from official Modrinth App:
- **Java Edition:** `dev.khoasupert1.cookielauncher` (backups in `CookieLauncher/Backups/app-db`)
- **Bedrock Edition:** `%APPDATA%\CookieLauncher\bedrock\` (custom Data Root stored in `%APPDATA%\CookieLauncher\bedrock-root.json`)

---

## Build from Source (Windows)

| Tool                | Verified Version                                        |
| :------------------ | :------------------------------------------------------ |
| **Node.js**         | `v22.23.4` (`package.json`: `>= 24.15.0`)               |
| **pnpm**            | `12.11.2`                                               |
| **Rust**            | `1.95.0-x86_64-pc-windows-msvc`                         |
| **C++ Build Tools** | Visual Studio 2022 (`MSVC 14.44`)                       |
| **JDK**             | OpenJDK Temurin `21.0.8`                                |
| **WebView2**        | `159.0.4402.78`                                         |

```powershell
pnpm install
Copy-Item "packages/app-lib/.env.prod" "packages/app-lib/.env"
pnpm -w i18n:coverage
pnpm turbo run build --filter=@modrinth/app-frontend

$env:SQLX_OFFLINE = "true"
cargo build --profile release-with-thin-lto -p theseus_gui -j 2
.\target\release-with-thin-lto\CookieLauncher.exe
```

---

## Changelog & License

- **Full Version History:** See [`CHANGELOG.md`](CHANGELOG.md) for all changes across releases and differences compared to upstream Modrinth App (`modrinth/code` @ `40db6f5`).
- **License:** Distributed under **GPL-3.0-only** for `apps/app`, `apps/app-frontend`, and `packages/app-lib` (see `apps/app/LICENSE`, `apps/app/COPYING.md`, and `packages/app-lib/COPYING.md`). The root MIT `LICENSE` is retained from the initial commit.
