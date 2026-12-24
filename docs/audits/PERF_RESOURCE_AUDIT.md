# Performance & Resource Audit — CookieLauncher (2026)

> **Audit Scope:** Read-only audit on `e:\AI\CookieLauncher` at commit `c4e019d` (upstream `modrinth/code` @ `40db6f5`, 2026).
> **Honesty Commitment:** This report **does not fabricate** runtime RAM/CPU/GPU figures. All metrics requiring a live GUI + Minecraft session are marked `[Not measured at runtime — benchmarked in M5/M7]`. Actual release measurements collected in M7 are documented in **Section 6**.

## 1. Executive Summary & Audit Scope

- **Audited crates/packages:** `apps/app` (`theseus_gui`), `packages/app-lib` (`theseus`), `Cargo.toml`, `.cargo/config.toml`, and runtime touchpoints in `apps/app-frontend` and `packages/ui`.
- **Reference toolchain:** `rustc 1.95.0` (pinned), `MSVC 14.44.35207`, OpenJDK Temurin `21.0.8`, WebView2 `159.0.4402.78`, Node `v22.23.4`.
- **Target hardware:** Windows **8 GB RAM** hosts (iGPU/dGPU) without compromising gameplay correctness.
- **Zero-Regression Boundary (core logic kept intact):**
  - `packages/app-lib/src/launcher/mod.rs`: Mojang manifest resolution (`resolve_minecraft_manifest`), loader resolution, launch orchestration, QuickPlay, sandbox selection.
  - `packages/app-lib/src/launcher/args.rs`: classpath, natives path, JVM/game arguments, managed-arg override guards, and the **`-XX:-UseBASE64Intrinsics`** security flag (`CVE-2026-114938`, lines `155-182`).
  - `packages/app-lib/src/launcher/profile.rs`: partial version merging (`merge_partial_version`).
  - `packages/app-lib/src/launcher/library.rs`, `packages/app-lib/src/launcher/sandbox.rs`, `packages/app-lib/src/launcher/hooks.rs`, `packages/app-lib/src/launcher/quick_play_version.rs`: OS/rule filtering, sandbox setup, hook quoting, QuickPlay detection.
  - `packages/app-lib/src/launcher/download.rs` (verification paths): SHA-1 checks, `missing_runtime_file`, `assets_index_matches`, merge/atomic writes in `download_version_info`.
  - `packages/app-lib/src/install/` (`runner.rs`, `recovery.rs`, `store.rs`, `control.rs`, `shared_instance.rs`, `model.rs`, `diagnostics.rs`, `events.rs`): transactional install/rollback/recovery state machine.
  - `packages/app-lib/src/state/content_store/` (integrity paths): `acquire_content.rs`, `verify_content.rs`, `recovery.rs`, `file_changes.rs`, and locks in `store.rs` (`store.lock`, `cleanup_lock`, `runtime_cache_lock`, `files_lock`).

## 2. Resource Profile Across Application Lifecycle (Pre-Optimization Baseline)

> MB / %CPU / %GPU values below were not profiled at M1; the table documents **verified architectural drivers** from the upstream source.

| Lifecycle State                        | Rust Backend (RAM / CPU)                                                                                                                                       | WebView2 / Front-end (RAM / CPU / GPU)                                                                                | Disk I/O & SQLite                                                                              | Notable Anomaly                                                                                                       |
| :------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------- | :--------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------- |
| Cold Start (0–5s)                      | `[Not measured at runtime]` — `State::initialize_state`, `prewarm_skin_previews`, `reconcile_all_synced_options`, `refresh_installed_version_info(force=true)` | `[Not measured at runtime]` — loads Vue bundle, i18n, spawns secondary `ads-window`                                   | `maybe_backup_existing_app_db` (`VACUUM INTO`), `stale_data_cleanup` ran **twice**, migrations | Re-fetches version JSON with `force = Some(true)` on every start (`packages/app-lib/src/launcher/mod.rs:886-894`)     |
| Idle (Home / Library)                  | `[Not measured at runtime]` — 10s `migrate_instance_copies`, 1s `FriendsSocket`, 200ms `sync_ads_occlusion`, 600s maintenance                                  | `[Not measured at runtime]` — main window + hidden/visible `"ads-window"` + 5-min ad reload                           | `migrate_instance_copies` reads `load_instance_rows` and storage per instance every 10s        | Scans HWND Z-order 5×/s (`apps/app/src/api/ads.rs:374-382`) even when minimized                                       |
| Parallel Modpack / Mod Downloads       | `[Not measured at runtime]` — `FetchSemaphore(10)`, `IoSemaphore(10)`, `MINECRAFT_DOWNLOAD_CONCURRENCY=8`, retries without backoff                             | `[Not measured at runtime]` — progress bar updates & Postcard `Channel<ArrayBuffer>` IPC events                       | `file.sync_all()` on **every downloaded file** + second disk read to compute SHA-1             | `ZipArchive::extract` runs synchronously on Tokio async workers (`packages/app-lib/src/launcher/download.rs:948-965`) |
| Minecraft Running (Launcher visible)   | `[Not measured at runtime]` — `sequential_process_manager` polls `try_wait()` every 50ms; `LOG_BUFFER_CAPACITY=50_000` lines/instance                          | `[Not measured at runtime]` — main WebView2 + `"ads-window"` stay resident; Three.js `rAF` runs continuously on Skins | Unbuffered synchronous `std::fs::File::write_all` per game log line on Tokio worker            | `hide_on_process_start` defaults to `false`; no `TrySuspend` or `"ads-window"` teardown                               |
| Minecraft Running (Minimized / Hidden) | `[Not measured at runtime]` — only calls `window.minimize()`; background loops (200ms occlusion, 1s friends, 10s migration) keep running                       | `[Not measured at runtime]` — `"ads-window"` only calls `SetIsVisible(false)` and moves to `(-1000, -1000)`           | Playtime updates up to every 60s and on game exit                                              | No true UI/WebView hibernation existed upstream                                                                       |

## 3. Bottleneck Analysis With Source Evidence

### 3.1 SQLite & SQLx (`packages/app-lib`)

- **Version & features (`packages/app-lib/Cargo.toml:90-97`, root `Cargo.toml:220`):** `sqlx = "0.9.0"` (`default-features = false`), features `["json", "macros", "migrate", "runtime-tokio", "sqlite", "uuid"]`.
- **Pool configuration (`packages/app-lib/src/state/db.rs:57-70`):**
  - `busy_timeout(Duration::from_secs(30))` (`db.rs:60`), `journal_mode(SqliteJournalMode::Wal)` (`db.rs:61`), `optimize_on_close(true, None)` (`db.rs:62`), `create_if_missing(true)` (`db.rs:63`).
  - `max_connections(10)` (`db.rs:66`), `min_connections(1)` (`db.rs:67`), `idle_timeout(Duration::from_secs(120))` (`db.rs:68`).
  - `acquire_timeout`: **not set explicitly** (uses SQLx default).
- **Missing explicit PRAGMAs in `db.rs`:** `synchronous`, `foreign_keys`, `cache_size`, `temp_store`, `mmap_size`, `wal_autocheckpoint` were not explicitly configured. (`secure_delete = ON` only appears in `packages/app-lib/src/util/redactions.rs:126`.)
- **Double `stale_data_cleanup` on startup:** `open_migrated_app_db` (`packages/app-lib/src/state/db.rs:36-55`) ran `stale_data_cleanup(&pool)` before `sqlx::migrate!().run(&pool)` (line `39`) and again after (line `48`), each opening `BEGIN IMMEDIATE` (`db.rs:119`).
- **DB backup (`packages/app-lib/src/state/db_backup.rs:9-143,163-171,292-304`):** runs at startup via `maybe_backup_existing_app_db` (`db.rs:26`), skipped if `app_metadata.app_version == CURRENT_APP_VERSION`, otherwise runs `VACUUM INTO ?` (fallback file + `-wal` copy). Isolated to `%LOCALAPPDATA%\CookieLauncher\Backups\app-db` in M0.
- **Write-lock (`BEGIN IMMEDIATE`) sites:** `packages/app-lib/src/state/db.rs:119`; `content_store/commands/cache.rs:18,33,47`; `file_changes.rs:236`; `instance_files.rs:140,191`; `migration.rs:329`; `recovery.rs:52,218`.
- **Unconditional 10s migration loop:** `packages/app-lib/src/state/mod.rs:169-177` looped every `10s` calling `content_store::migrate_instance_copies(state)`. In `packages/app-lib/src/state/content_store/commands/migration.rs:130-189`, it always queried `load_instance_rows` and inspected `store.instance_files_with_storage(&instance)` per instance even when nothing remained to migrate. When migrating, `COPY_CONCURRENCY = 4` (`migration.rs:18`) called `output.sync_all()?` (`migration.rs:64`), `filesystem::sync_directory(parent)` (`migration.rs:326`), and `BEGIN IMMEDIATE` per file (`migration.rs:329`).
- **600s maintenance loop:** `packages/app-lib/src/state/mod.rs:179-206` runs `synced_packs::migrate_store`, `CachedEntry::purge_long_expired` (indexed via `cache_expires` in `packages/app-lib/migrations/20261019120000_cache-expires-index.sql:1`), and `content_store.cleanup(state, false)` (default cap `5_368_709_120` bytes = 5 GiB at `packages/app-lib/src/state/content_store/commands/cache.rs:141`).
- **File watcher -> DB sync:** `packages/app-lib/src/state/instances/watcher.rs:156-168,433-453,489-513` uses `notify-debouncer-full` (`1.0s` debounce, `mpsc::channel(1)`) watching 8 subdirectories (`mods`, `resourcepacks`, `shaderpacks`, `datapacks`, `crash-reports`, `saves`, `screenshots`, `config`) across **every instance**, calling `sync_content_files` sequentially (`commands/sync_content_files.rs:19-120,362-383`).
- **Per-request auth DB query & cursor held across network I/O:**
  - `packages/app-lib/src/util/fetch.rs:944-949` called `ModrinthCredentials::get_active(exec)` querying `modrinth_users` on every Modrinth API / `cdn.modrinth.com` call without an `Authorization` header.
  - `packages/app-lib/src/state/minecraft_auth.rs:788-824` invoked `credentials.refresh(exec).await` (network I/O) while streaming an SQLx cursor on the shared 10-connection pool.
- **N+1 in `RuntimeStorage`:** `packages/app-lib/src/state/runtime_cache.rs:28-55` loops per instance calling `get_instance_launch_context` before scanning meta directories in `spawn_blocking`.
- **Indexes:** 47 `CREATE INDEX` statements exist across `packages/app-lib/migrations/` (covering `cache_expires`, `instances_path`, `instance_files_instance_id`, `instance_files_sha1`, `store_instance_files_blob`, `processes_instance_id`).

### 3.2 Tokio Async Scheduling & Parallel Downloads (`tokio` / `reqwest`)

- **Runtime init (`apps/app/src/main.rs:138-142`):** uses `tokio::runtime::Builder::new_multi_thread().enable_all().build()` with default `worker_threads` and `max_blocking_threads` (512).
- **Semaphores & concurrency defaults:**
  - DB defaults (`packages/app-lib/migrations/20240711194701_init.sql:4-5`): `max_concurrent_downloads = 10`, `max_concurrent_writes = 10`.
  - Initialized once in `State::initialize_state` (`packages/app-lib/src/state/mod.rs:332-337`): `fetch_semaphore`, `io_semaphore`, `api_semaphore`. Updating `api/settings.rs:58-115` does not resize live semaphores (UI range: `1..=10` downloads, `1..=50` writes).
  - **Hardcoded limit bypassing settings:** `packages/app-lib/src/launcher/download.rs:40` defined `const MINECRAFT_DOWNLOAD_CONCURRENCY: usize = 8;` for both assets (`download.rs:785`) and libraries (`download.rs:886`).
- **`reqwest::Client` (`packages/app-lib/src/util/fetch.rs:335-373`):** 4 global `LazyLock<reqwest::Client>` instances (`connect_timeout = 15s`, `tcp_keepalive = 10s`, `read_timeout = 30s`; default `pool_idle_timeout` / `pool_max_idle_per_host`).
- **Retry, circuit breaker, & rate limit (`packages/app-lib/src/util/fetch.rs`):**
  - `FETCH_ATTEMPTS = 2` (`fetch.rs:375`) -> up to 3 attempts (`fetch.rs:956`) with immediate retry and no backoff (`fetch.rs:1049,1091,1103,1107`).
  - `GLOBAL_FETCH_FENCE` (`fetch.rs:113-117,189-192`): 4 errors in 3 minutes blocks route for 2–5 min × multiplier (cap 3 -> 6–15 min).
  - `governor` (`fetch.rs:213-227`): `Quota::per_minute(120).allow_burst(50)`, `API_RATE_LIMIT_RECOVERY_SIZE = 20`; HTTP 429 triggers a `60s` block (`fetch.rs:194`).
- **Double disk read for SHA-1 + `sync_all()` storm:**
  - `read_file_response` (`packages/app-lib/src/util/fetch.rs:570-604`) wrote unbuffered chunks straight to `tokio::fs::File::write_all`, computed **SHA-512** only via `ContentHasher` (`packages/app-lib/src/util/content_hash.rs:13-29`), and called **`file.sync_all().await?`** (`fetch.rs:595`) per file.
  - `fetch_advanced_with_target` (`fetch.rs:1078-1089`) then called `sha1_file_async(file.path())`, re-reading the entire file with a `262144`-byte buffer (`fetch.rs:1261`) just to compute SHA-1.
  - `packages/app-lib/src/state/content_store/adapters/filesystem.rs` invokes `sync_all()` / `sync_directory()` on lines `24,26,78,81,127,182,222,225,312,327`.
- **Blocking I/O on Tokio workers:**
  - `packages/app-lib/src/launcher/download.rs:948-965`: synchronous `zip::ZipArchive::new` and `archive.extract(...)` without `spawn_blocking`.
  - `packages/app-lib/src/launcher/download.rs:232-270,354-377,785-810`: synchronous `Path::exists()` / `try_exists()` in loops.
  - `packages/app-lib/src/state/process.rs:941-948`: `append_to_log_file` performs unbuffered `std::fs::File::write_all` per log line.
  - `packages/app-lib/src/state/discord.rs`: called synchronous `DiscordIpcClient` (`connect`, `set_activity`, `clear_activity`, `reconnect`) inside `async fn` while holding a `RwLockWriteGuard`.

### 3.3 WebView Rendering & Background Processes (`apps/app` + `apps/app-frontend`)

- **Secondary ad WebView `"ads-window"` (`apps/app/src/api/ads.rs`, `apps/app/capabilities/ads.json`):**
  - Spawned via `init_ads_window` (`ads.rs:559-578`), loaded `AD_LINK = "https://modrinth.com/wrapper/app-ads-cookie"` (`ads.rs:44`), injected 8 JS scripts (`ads-consent/*.js`), disabled WebView2 tracking prevention (`COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE`, `ads.rs:117`), and spoofed Chrome 128 UA (`ads.rs:55-61`).
  - Never destroyed when hidden/minimized/playing — only moved to `(-1000, -1000)` (`ads.rs:479-484`), reloaded every **5 minutes** (`ads.rs:316-339`), and polled occlusion every **200ms** (`ads.rs:374-382`) via HWND Z-order scan (`apps/app/src/api/ads_occlusion_windows.rs:11-77`).
  - _(Removed in **Milestone 3**.)_
- **Other background loops:**
  - `tauri-plugin-window-state` (`apps/app/src/main.rs:264-272`): persists window geometry in `app-window-state.json`.
  - `FriendsSocket` (`packages/app-lib/src/state/friends.rs:301-345`): woke up every **`1s`** (`friends.rs:341`), pinged every `10s`, reconnected every `30s`.
  - `hyper` HTTP server (`apps/app/src/api/oauth_utils/auth_code_reply.rs:41-58,247-262`): ephemeral during OAuth only.
  - `ProcessManager` (`packages/app-lib/src/state/process.rs:36,429-447,1126-1143`): `LOG_BUFFER_CAPACITY = 50_000` lines/instance; polls `try_wait()` every `100ms` during handshake and `50ms` while running.
- **Front-end CPU/GPU drivers:**
  - 44 `listen(` / `useAppEvent(` call sites across `apps/app-frontend/src`.
  - Polling: `apps/app-frontend/src/pages/Skins.vue:907` (`setInterval(checkUserChanges, 250)` — 4×/s); `features/instances/queries.ts:176,187` (`60_000ms`); `pages/instance/layout.vue:459`, `features/instances/linked-server/queries.ts:32`, `use-jump-back-in-servers.ts:74` (`30_000ms`); `App.vue:498` (`5m`); `App.vue:1763` (`5m` `checkLinuxUpdates`).
  - **Three.js (`SkinPreviewRenderer`):** lazy-loaded via `defineAsyncComponent` (`packages/ui/src/components/skin/SkinPreviewRenderer.vue:4`), ran an unbounded `requestAnimationFrame` loop (`packages/ui/src/components/skin/use-skin-preview-renderer.ts:115-125,131`) with `antialias: true` even when hidden or idle.
  - `motion-v` and `backdrop-blur` overlays.
- **Game-launch window behavior:** upstream only offered `Settings.hide_on_process_start` (default `false`, calls `window.minimize()`) and `refocus_on_game_close` without true UI hibernation.

### 3.4 Rust Compile Profiles & Dependencies (`Cargo.toml` / `.cargo/config.toml`)

- **Root `Cargo.toml:390-412`:**
  - `[profile.release]`: `opt-level = "s"`, `strip = true`, `lto = true`, `panic = "abort"`.
  - `[profile.release-with-thin-lto]`: inherits `release`, `lto = "thin"`.
  - `[profile.release-labrinth]`: `opt-level = 2`, `debug = "line-tables-only"`, `strip = false`, `lto = "thin"`, `panic = "unwind"`.
  - `[profile.dev.package.*]`: `opt-level = 3` for `fdeflate`, `flate2`, `miniz_oxide`, `modrinth-skin-rendering`, `png`, `sqlx-macros`.
- **`.cargo/config.toml:1-9`:** Windows uses `linker = "rust-lld"` and `rustflags = ["-C", "link-args=/STACK:16777220"]` (~16 MiB default stack).
- **Redundant dependencies flagged in `apps/app/Cargo.toml`:**
  - Line `54`: `tauri` enabled **`"devtools"` unconditionally** (leaking into release builds).
  - Lines `40` vs `63`: `tauri-plugin-updater` was declared unconditionally for Windows/macOS even though `updater = []` was empty (line `93`) and only Linux marked it `optional = true`.

### 3.5 Default JVM Memory Configuration

- **Initial DB defaults (`packages/app-lib/migrations/20240711194701_init.sql:20-23`):** `mc_memory_max = 2048`, `extra_launch_args = []`, `custom_env_vars = []`.
- **Auto-migration (`packages/app-lib/src/state/settings.rs:451-460`):** upgrades `version 1 -> 2 -> 3`; replaces `2048` with `default_memory_max_mb()`.
- **Upstream formula (`packages/app-lib/src/api/jre.rs:646-666`):** integer division `total_memory / GiB` produced a sharp cliff (`< 8 GiB -> 2048`, `8..23 GiB -> 4096`, `>= 24 GiB -> 6144`).
- **Default JVM flags (`packages/app-lib/src/launcher/args.rs:138-179`):** `-Xmx{memory.maximum}M`, QuickPlay properties, **`-XX:-UseBASE64Intrinsics`** (Java >= 17, `CVE-2026-114938`), and `custom_args`. Slider minimum is `512 MiB` (step `64`).
- **Impact on 8 GB RAM Windows hosts:** systems reporting `>= 8.0 GiB` defaulted to `-Xmx4096M` (excluding Metaspace, Code Cache, Direct Buffers, thread stacks, LWJGL/GPU memory), starving OS + WebView2; systems with iGPU-reserved memory (`7.8 GiB`) dropped abruptly to `-Xmx2048M`.

## 4. Optimization Proposals & Implementation Plan (Zero-Regression)

### P0 — High Impact, Low Risk

| #   | Proposal                                                                    | Target Files                                                                                                                         | Expected Impact                                                                                                         | Risk & Verification                                            |
| :-- | :-------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------- |
| 1   | **Remove `"ads-window"`, 200ms HWND occlusion loop, and 5-min reload** (M3) | `apps/app/src/api/ads.rs`, `apps/app/src/api/ads_occlusion_windows.rs`, `apps/app/capabilities/ads.json`                             | Eliminates secondary WebView2 process tree and 5×/s DWM/HWND scans                                                      | Very low risk; verify 0 `ads-window` processes & 0 ad requests |
| 2   | **Single-pass SHA-1 + SHA-512 hashing & buffered writes** (M5)              | `packages/app-lib/src/util/content_hash.rs`, `packages/app-lib/src/util/fetch.rs:570-604,1078-1089`                                  | Removes double disk reads on SHA-1-verified downloads; reduces I/O spikes                                               | Byte-exact hash checks preserved; verified via unit tests      |
| 3   | **Stop 10s `migrate_instance_copies` loop when idle** (M5)                  | `packages/app-lib/src/state/mod.rs:169-177`, `packages/app-lib/src/state/content_store/commands/migration.rs:130-189`                | Ends pointless SQLite + filesystem scans every 10s                                                                      | Re-triggered on import/install; migration tests pass           |
| 4   | **UI hibernation when Minecraft launches** (M5)                             | `packages/app-lib/src/launcher/mod.rs:1395-1405`, `packages/app-lib/src/state/process.rs:1182-1188`, `apps/app-frontend/src/App.vue` | Pauses animations/polling while playing (`game-running-hibernated`), freeing GPU/CPU for the game                       | Restores cleanly when game exits                               |
| 5   | **Safe 8 GB RAM formula for `default_memory_max_mb()`** (M5)                | `packages/app-lib/src/api/jre.rs:655-666`                                                                                            | Avoids the 2048/4096 MiB cliff (`<6 GiB -> 1536`, `6–10 GiB -> 2560`, `10–16 -> 3584`, `16–24 -> 4096`, `>=24 -> 6144`) | Keeps `-XX:-UseBASE64Intrinsics` (`CVE-2026-114938`) intact    |

### P1 — Medium Impact, Clean Fixes

| #   | Proposal                                                                       | Target Files                                                                                 | Notes                                                             |
| :-- | :----------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------- | :---------------------------------------------------------------- |
| 6   | **Gate `devtools` & make `tauri-plugin-updater` optional on all OSes** (M4/M5) | `apps/app/Cargo.toml:40,54,63`                                                               | Shrinks release binary & removes updater/devtools crates          |
| 7   | **Move blocking I/O off Tokio worker threads** (M5/M7)                         | `packages/app-lib/src/launcher/download.rs:948-965`, `packages/app-lib/src/state/discord.rs` | `spawn_blocking` for `ZipArchive::extract` and `DiscordIpcClient` |
| 8   | **Reduce `FriendsSocket` wake-up frequency** (M5)                              | `packages/app-lib/src/state/friends.rs:301-345`                                              | Deadline-based sleep (`10s`/`30s`) instead of waking every `1s`   |
| 9   | **Respect `settings.max_concurrent_downloads`** (M5)                           | `packages/app-lib/src/launcher/download.rs:40,785,886`                                       | Removed hardcoded `8`, clamped `1..=16`                           |
| 10  | **Pause Three.js `requestAnimationFrame` when hidden/playing** (M5)            | `packages/ui/src/components/skin/use-skin-preview-renderer.ts:115-125`                       | Stops GPU spin when `document.hidden` or game running             |
| 11  | **Drop forced `Some(true)` version JSON refresh** (M7)                         | `packages/app-lib/src/launcher/mod.rs:886-894`                                               | Passes `None` to avoid unnecessary manifest re-downloads          |

### P2 — Refinements & Cleanup

| #   | Proposal                                                                      | Target Files                                           | Notes                                                                               |
| :-- | :---------------------------------------------------------------------------- | :----------------------------------------------------- | :---------------------------------------------------------------------------------- |
| 12  | **Explicit SQLite PRAGMAs & single post-migration `stale_data_cleanup`** (M5) | `packages/app-lib/src/state/db.rs:39,48,57-70`         | `synchronous = NORMAL`, `temp_store = MEMORY`, `cache_size = -16000`, `30s` timeout |
| 13  | **In-memory `ModrinthCredentials` cache with invalidation** (M7)              | `packages/app-lib/src/state/mr_auth.rs`                | Avoids SQLite lookup on repeated API/CDN requests; verified by unit test            |
| 14  | **Avoid holding SQLx cursor across network refresh**                          | `packages/app-lib/src/state/minecraft_auth.rs:788-824` | Collect into `Vec` before refreshing (still noted for future pass)                  |
| 15  | **Reduce `Skins.vue` polling from `250ms` to `2000ms` & skip hidden** (M7)    | `apps/app-frontend/src/pages/Skins.vue:907,935`        | Cuts idle polling overhead by 8× while open and pauses when hidden                  |
| 16  | **Evaluate `[profile.release]` optimization & LTO on 8 GB hosts** (M7)        | `Cargo.toml:390-412`                                   | Fat LTO thrashing observed in M7; use `release-with-thin-lto` with `-j 2`           |

## 5. Benchmark Plan & Pass/Fail Criteria

1. **Cold start:** startup time to window show and outbound requests.
2. **Idle:** Working Set / Private RAM and process count for Rust + all `msedgewebview2.exe` children.
3. **Modpack download:** elapsed time, disk read/write bytes, `sync_all` bursts.
4. **Minecraft running on 8 GB RAM:** active launcher vs UI-hibernated launcher.
5. **Mandatory pass/fail:** `cargo test -p theseus --lib` 100% passing, SHA-1/SHA-512 checks never bypassed, offline `online-mode=false` contract verified, `-XX:-UseBASE64Intrinsics` preserved for Java >= 17.

## 6. Measured Release Results (M7)

Measured directly on the Windows development host (`7.68 GB` physical RAM) on `2026-12-24` using the compiled release binary with an isolated `THESEUS_CONFIG_DIR` (`$env:TEMP\cookielauncher_m7_smoke_20261224_064207`, real `%APPDATA%` untouched).

### 6.1 Release Profile Finding on 8 GB RAM

- **`[profile.release]` (`lto = true`, fat LTO):** `rustc` reached `4,422.2 MiB` private commit (`403.7 MiB` working set) with only `0.80 GB` free physical RAM, causing severe swap thrashing for over 17 minutes at link time; aborted cleanly.
- **`[profile.release-with-thin-lto]` (`opt-level = "s"`, `strip = true`, `panic = "abort"`, `lto = "thin"`) with `-j 2`:** compiled cleanly (`exit 0`, `25m 38s`, each `rustc` stayed around `127–306 MiB` private commit with `~1.64 GB` free RAM).
- **Output binary (M7 smoke build):** `target/release-with-thin-lto/theseus_gui.exe` — **`57,354,752` bytes (`54.7 MiB`)**. (Subsequent `v1.0` rebuild with updated brand icons: `57,348,608` bytes / `54.69 MiB`.)

### 6.2 Isolated Runtime Smoke Test & RAM / WebView2 Measurement (Idle ~12s)

| Component                              | Process Count | Working Set (MiB) | Private Memory (MiB) |
| :------------------------------------- | :-----------: | ----------------: | -------------------: |
| `theseus_gui.exe` (Rust backend + IPC) |       1       |           `81.14` |              `34.44` |
| `msedgewebview2.exe` (process tree)    |       6       |          `588.03` |             `358.57` |
| **Total (cold idle after 12s)**        |     **7**     |        **669.17** |           **393.01** |

- Per-child `msedgewebview2.exe` breakdown: PID `108296` (`262.00` / `232.34` MiB), PID `114672` (`142.76` / `66.55` MiB), PID `115680` (`110.07` / `36.07` MiB), PID `19672` (`43.32` / `13.43` MiB), PID `114324` (`20.29` / `7.50` MiB), PID `109484` (`9.59` / `2.67` MiB).
- Process stayed alive cleanly after 12 seconds (`MAIN_HAS_EXITED=False`) with zero secondary `ads-window` processes.

### 6.3 Live SQLite & Startup Log Verification

- **SQLite (`app.db`):** Created `app.db`, `app.db-wal`, and `app.db-shm`; `PRAGMA journal_mode` returned `wal`. (Note: reading `PRAGMA synchronous` from a separate Python read-only connection returns `2` because `synchronous` is per-connection; `theseus` sets `SqliteSynchronous::Normal` on its pool, verified by `state::db::tests::app_db_pool_applies_expected_pragmas`.)
- **Live schema & defaults:** `minecraft_users` includes `uuid,active,username,access_token,refresh_token,expires,is_offline`; `app_metadata.app_version = '1.0.0-local'`; `app_metadata.installation_id = None` (analytics disabled); **`settings.mc_memory_max = 2560` MiB** (automatically computed safe default for `7.68 GB` RAM).
- **Startup log (`launcher_logs/session_20261224_064209.log`):** Confirmed `"Initialized tracing subscriber. Loading CookieLauncher!"`, `app_identifier="dev.khoasupert1.cookielauncher"`, `0` panics, `0` `ads-window`, `0` updater checks, and one standard network trace request to `https://api.modrinth.com/cdn-cgi/trace` (`268 bytes`).

### 6.4 Unmeasured / Manual-Only Items

- **No Before (unmodified upstream) vs After benchmark** was run on the same host.
- **No automated live Minecraft client launch** (to measure active gameplay RAM or live `game-running-hibernated` transitions) or live join against a running `online-mode=false` server (the CLI launch contract is covered by `m7_offline_launch_contract_end_to_end` and `dual_microsoft_premium_and_offline_accounts_coexist`).
- **No large modpack network download benchmark** (disk read/write throughput, `sync_all` bursts).
