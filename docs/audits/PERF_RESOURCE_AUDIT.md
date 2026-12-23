# Performance & Resource Audit — CookieLauncher (2026)

> **Phạm vi kiểm toán:** Read-only audit trên `e:\AI\CookieLauncher` tại commit `c4e019d` (upstream `modrinth/code` @ `40db6f5`, năm 2026).
> **Nguyên tắc trung thực:** Tài liệu này **không bịa đặt** số đo RAM/CPU/GPU runtime. Mọi mục cần chạy GUI + Minecraft thật đều ghi rõ `[Chưa đo runtime — cần benchmark thực tế tại M5/M7]`.

## 1. Tóm tắt điều hành & Phạm vi kiểm toán

- **Cụm mã nguồn được kiểm toán:** `apps/app` (`theseus_gui`), `packages/app-lib` (`theseus`), `Cargo.toml`, `.cargo/config.toml`, và các điểm tác động runtime trong `apps/app-frontend` & `packages/ui`.
- **Toolchain tham chiếu:** `rustc 1.95.0` (pinned), `MSVC 14.44.35207`, OpenJDK Temurin `21.0.8`, WebView2 `159.0.4402.78`, Node `v22.23.4`.
- **Môi trường phần cứng mục tiêu:** Đặc biệt tối ưu cho máy Windows **8 GB RAM** (iGPU/dGPU), không hy sinh tính ổn định của gameplay.
- **Cam kết Zero-Regression (ranh giới logic core tuyệt đối không làm hỏng):**
  - `packages/app-lib/src/launcher/mod.rs`: phân giải Mojang version manifest (`resolve_minecraft_manifest`), loader resolution, orchestration launch, QuickPlay, sandbox selection.
  - `packages/app-lib/src/launcher/args.rs`: xây dựng classpath, natives path, tham số JVM/game, guard chống ghi đè arg do launcher quản lý, và cờ bảo mật **`-XX:-UseBASE64Intrinsics`** (`CVE-2026-114938`, dòng `155-182`).
  - `packages/app-lib/src/launcher/profile.rs`: hợp nhất partial version (`merge_partial_version`).
  - `packages/app-lib/src/launcher/library.rs`, `packages/app-lib/src/launcher/sandbox.rs`, `packages/app-lib/src/launcher/hooks.rs`, `packages/app-lib/src/launcher/quick_play_version.rs`: lọc OS/rule, sandbox, trích dẫn hook, phát hiện QuickPlay.
  - `packages/app-lib/src/launcher/download.rs` (phần xác thực): kiểm tra SHA-1, `missing_runtime_file`, `assets_index_matches`, merge/atomic write trong `download_version_info`.
  - `packages/app-lib/src/install/` (`runner.rs`, `recovery.rs`, `store.rs`, `control.rs`, `shared_instance.rs`, `model.rs`, `diagnostics.rs`, `events.rs`): state machine cài đặt/rollback/phục hồi dạng transaction.
  - `packages/app-lib/src/state/content_store/` (phần toàn vẹn dữ liệu): `acquire_content.rs`, `verify_content.rs`, `recovery.rs`, `file_changes.rs`, và các khóa trong `store.rs` (`store.lock`, `cleanup_lock`, `runtime_cache_lock`, `files_lock`).

## 2. Phân tích tiêu thụ tài nguyên theo vòng đời ứng dụng

> Mọi thông số MB / %CPU / %GPU chưa được đo bằng profiler trực tiếp; bảng dưới đây mô tả **tác nhân kiến trúc thực tế** đã xác minh từ mã nguồn.

| Trạng thái vòng đời                        | Rust Backend (RAM / CPU)                                                                                                                               | WebView2 / Frontend (RAM / CPU / GPU)                                                                                    | Disk I/O & SQLite                                                                               | Ghi chú điểm bất thường                                                                                           |
| :----------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------------------------------------- |
| Cold Start (0–5s)                          | `[Chưa đo runtime]` — `State::initialize_state`, `prewarm_skin_previews`, `reconcile_all_synced_options`, `refresh_installed_version_info(force=true)` | `[Chưa đo runtime]` — nạp Vue bundle, i18n, tạo `ads-window` phụ                                                         | `maybe_backup_existing_app_db` (`VACUUM INTO`), `stale_data_cleanup` chạy **2 lần**, migrations | Re-fetch version JSON với `force = Some(true)` mỗi lần khởi động (`packages/app-lib/src/launcher/mod.rs:886-894`) |
| Idle (mở Home / Library)                   | `[Chưa đo runtime]` — vòng lặp 10s `migrate_instance_copies`, 1s `FriendsSocket`, 200ms `sync_ads_occlusion`, 600s maintenance                         | `[Chưa đo runtime]` — cửa sổ chính + `"ads-window"` ẩn/hiện + reload quảng cáo mỗi 5 phút                                | `migrate_instance_copies` đọc `load_instance_rows` và storage từng instance mỗi 10s             | Quét HWND Z-order 5 lần/giây (`apps/app/src/api/ads.rs:374-382`) kể cả khi minimized                              |
| Tải Modpack / Mod song song                | `[Chưa đo runtime]` — `FetchSemaphore(10)`, `IoSemaphore(10)`, `MINECRAFT_DOWNLOAD_CONCURRENCY=8`, retry không backoff                                 | `[Chưa đo runtime]` — cập nhật thanh tiến trình & IPC events (`Channel<ArrayBuffer>` Postcard)                           | `file.sync_all()` trên **mỗi file tải về** + đọc lại file từ đĩa để băm SHA-1 lần 2             | `ZipArchive::extract` chạy đồng bộ trên luồng async Tokio (`packages/app-lib/src/launcher/download.rs:948-965`)   |
| Đang chạy Minecraft (Launcher mở nền)      | `[Chưa đo runtime]` — `sequential_process_manager` poll `try_wait()` mỗi 50ms; `LOG_BUFFER_CAPACITY=50_000` dòng/instance                              | `[Chưa đo runtime]` — cả WebView2 chính lẫn `"ads-window"` vẫn sống trong RAM; Three.js `rAF` chạy liên tục nếu mở Skins | Ghi log đồng bộ không đệm (`std::fs::File::write_all`) theo từng dòng log trên Tokio worker     | `hide_on_process_start` mặc định `false`, không có `TrySuspend` hoặc hủy `"ads-window"`                           |
| Đang chạy Minecraft (Thu gọn / Hibernated) | `[Chưa đo runtime]` — chỉ gọi `window.minimize()`, các loop nền (200ms occlusion, 1s friends, 10s migration) vẫn chạy                                  | `[Chưa đo runtime]` — `"ads-window"` chỉ `SetIsVisible(false)` và dời sang `(-1000, -1000)`, **không giải phóng**        | Playtime cập nhật tối đa mỗi 60s và khi game thoát                                              | Hiện **chưa có** chế độ ngủ đông UI / WebView thực sự                                                             |

## 3. Giải phẫu các điểm nghẽn (Bottlenecks) kèm bằng chứng mã nguồn

### 3.1 Quản lý SQLite & SQLx (`packages/app-lib`)

- **Phiên bản & features (`packages/app-lib/Cargo.toml:90-97`, root `Cargo.toml:220`):** `sqlx = "0.9.0"` (`default-features = false`), bật `["json", "macros", "migrate", "runtime-tokio", "sqlite", "uuid"]`.
- **Cấu hình pool (`packages/app-lib/src/state/db.rs:57-70`):**
  - `busy_timeout(Duration::from_secs(30))` (`db.rs:60`)
  - `journal_mode(SqliteJournalMode::Wal)` (`db.rs:61`)
  - `optimize_on_close(true, None)` (`db.rs:62`)
  - `create_if_missing(true)` (`db.rs:63`)
  - `max_connections(10)` (`db.rs:66`), `min_connections(1)` (`db.rs:67`), `idle_timeout(Duration::from_secs(120))` (`db.rs:68`)
  - `acquire_timeout`: **chưa đặt tường minh** (dùng mặc định của SQLx).
- **PRAGMA thiếu tường minh trong `db.rs`:** chưa thiết lập `synchronous`, `foreign_keys`, `cache_size`, `temp_store`, `mmap_size`, `wal_autocheckpoint`. (Riêng `pragma("secure_delete", "ON")` chỉ xuất hiện trong `packages/app-lib/src/util/redactions.rs:126`.)
- **Dọn dữ liệu cũ lặp 2 lần lúc khởi động:** `open_migrated_app_db` (`packages/app-lib/src/state/db.rs:36-55`) gọi `stale_data_cleanup(&pool)` trước `sqlx::migrate!().run(&pool)` (dòng `39`) và gọi lại sau khi migrate (dòng `48`); cả hai đều mở giao dịch `BEGIN IMMEDIATE` (`db.rs:119`).
- **Sao lưu DB (`packages/app-lib/src/state/db_backup.rs:9-143,163-171,292-304`):** chạy trên startup qua `maybe_backup_existing_app_db` (`db.rs:26`), bỏ qua nếu `app_metadata.app_version == CURRENT_APP_VERSION`, ngược lại chạy `VACUUM INTO ?` (fallback copy file + `-wal`). Sau M0, đường dẫn là `%LOCALAPPDATA%\CookieLauncher\Backups\app-db`.
- **Các điểm giữ write-lock (`BEGIN IMMEDIATE`):** `packages/app-lib/src/state/db.rs:119`; `content_store/commands/cache.rs:18,33,47`; `file_changes.rs:236`; `instance_files.rs:140,191`; `migration.rs:329`; `recovery.rs:52,218`.
- **Vòng lặp migrate chạy vô điều kiện mỗi 10 giây:** `packages/app-lib/src/state/mod.rs:169-177` tạo vòng `loop` ngủ `10s` gọi `content_store::migrate_instance_copies(state)`. Trong `packages/app-lib/src/state/content_store/commands/migration.rs:130-189`, hàm luôn truy vấn `load_instance_rows` và gọi `store.instance_files_with_storage(&instance)` cho **từng instance** kể cả khi không còn dữ liệu cần chuyển đổi. Khi có file phải migrate, `COPY_CONCURRENCY = 4` (`migration.rs:18`) gọi `output.sync_all()?` (`migration.rs:64`), `filesystem::sync_directory(parent)` (`migration.rs:326`), và `BEGIN IMMEDIATE` cho từng file (`migration.rs:329`).
- **Vòng lặp bảo trì mỗi 600 giây:** `packages/app-lib/src/state/mod.rs:179-206` chạy `synced_packs::migrate_store`, `CachedEntry::purge_long_expired` (có index `cache_expires` tại `packages/app-lib/migrations/20261019120000_cache-expires-index.sql:1`), và `content_store.cleanup(state, false)` (ngưỡng cache mặc định `5_368_709_120` bytes = 5 GiB tại `packages/app-lib/src/state/content_store/commands/cache.rs:141`).
- **File watcher → đồng bộ DB:** `packages/app-lib/src/state/instances/watcher.rs:156-168,433-453,489-513` dùng `notify-debouncer-full` (`1.0s` debounce, `mpsc::channel(1)`) theo dõi đệ quy 8 thư mục con (`mods`, `resourcepacks`, `shaderpacks`, `datapacks`, `crash-reports`, `saves`, `screenshots`, `config`) của **mọi instance**. Khi thay đổi, `sync_content_files` (`commands/sync_content_files.rs:19-120,362-383`) kiểm tra tuần tự `changed_outside_app` cho từng file đã biết.
- **Truy vấn Auth trên mỗi HTTP request & giữ cursor qua mạng:**
  - `packages/app-lib/src/util/fetch.rs:944-949` gọi `ModrinthCredentials::get_active(exec)` truy vấn bảng `modrinth_users` trên mọi request tới Modrinth API / `cdn.modrinth.com` thiếu header `Authorization`.
  - `packages/app-lib/src/state/minecraft_auth.rs:788-824` gọi `credentials.refresh(exec).await` (I/O mạng) trong lúc đang stream cursor SQLx trên cùng pool 10 kết nối (`minecraft_users`, `minecraft_device_tokens`, `modrinth_users` dùng chung pool với toàn app).
- **N+1 trong `RuntimeStorage`:** `packages/app-lib/src/state/runtime_cache.rs:28-55` lặp từng instance để gọi `get_instance_launch_context` trước khi quét toàn bộ thư mục meta trong `spawn_blocking`.
- **Chỉ mục DB:** Hiện có 47 câu lệnh `CREATE INDEX` trong `packages/app-lib/migrations/` (đã có index cho `cache_expires`, `instances_path`, `instance_files_instance_id`, `instance_files_sha1`, `store_instance_files_blob`, `processes_instance_id`).

### 3.2 Lập lịch bất đồng bộ Tokio & Tải song song (`tokio` / `reqwest`)

- **Khởi tạo runtime (`apps/app/src/main.rs:138-142`):** dùng `tokio::runtime::Builder::new_multi_thread().enable_all().build()`, **không** đặt `worker_threads` hay `max_blocking_threads` (mặc định theo số lõi CPU và 512 blocking threads).
- **Semaphore & mặc định đồng thời:**
  - Default DB (`packages/app-lib/migrations/20240711194701_init.sql:4-5`): `max_concurrent_downloads = 10`, `max_concurrent_writes = 10`.
  - Khởi tạo một lần trong `State::initialize_state` (`packages/app-lib/src/state/mod.rs:332-337`): `fetch_semaphore`, `io_semaphore`, `api_semaphore`. Đổi giá trị trong `api/settings.rs:58-115` không resize semaphore đang chạy (UI `apps/app-frontend/src/features/settings/system/resource-management-settings/index.vue:68,84` cho phép `1..=10` downloads, `1..=50` writes).
  - **Giới hạn hardcode bỏ qua settings:** `packages/app-lib/src/launcher/download.rs:40` đặt `const MINECRAFT_DOWNLOAD_CONCURRENCY: usize = 8;` và dùng cho cả assets (`download.rs:785`) lẫn libraries (`download.rs:886`).
- **`reqwest::Client` (`packages/app-lib/src/util/fetch.rs:335-373`):**
  - 4 client toàn cục `LazyLock<reqwest::Client>` (có/không timeout × https-only/insecure).
  - `connect_timeout = 15s`, `tcp_keepalive = 10s`, `read_timeout = 30s`; **không override** `pool_idle_timeout` hay `pool_max_idle_per_host`.
  - Cargo features (`packages/app-lib/Cargo.toml:69-82`): `brotli`, `charset`, `deflate`, `gzip`, `http2`, `json`, `multipart`, `rustls-no-provider` (`ring`, `tls12`), `stream`, `system-proxy`.
- **Retry, Circuit Breaker & Rate limit (`packages/app-lib/src/util/fetch.rs`):**
  - `FETCH_ATTEMPTS = 2` (`fetch.rs:375`) → tối đa 3 lần thử (`fetch.rs:956`), **retry ngay lập tức không có backoff** (`fetch.rs:1049,1091,1103,1107`).
  - `GLOBAL_FETCH_FENCE` (`fetch.rs:113-117,189-192`): 4 lỗi trong 3 phút khóa route 2–5 phút × hệ số (tối đa 3 → 6–15 phút).
  - `governor` (`fetch.rs:213-227`): `Quota::per_minute(120).allow_burst(50)`, `API_RATE_LIMIT_RECOVERY_SIZE = 20`; gặp HTTP 429 khóa `60s` (`fetch.rs:194`).
- **Đọc đĩa 2 lần khi kiểm tra SHA-1 + bão `sync_all()`:**
  - `read_file_response` (`packages/app-lib/src/util/fetch.rs:570-604`) ghi từng chunk thẳng vào `tokio::fs::File::write_all` không đệm, chỉ tính **SHA-512** qua `ContentHasher` (`packages/app-lib/src/util/content_hash.rs:13-29`), sau đó gọi **`file.sync_all().await?`** (`fetch.rs:595`) trên **mọi file tải về**.
  - Ngay sau đó, `fetch_advanced_with_target` (`fetch.rs:1078-1089`) gọi `sha1_file_async(file.path())` mở lại và đọc lại toàn bộ file bằng buffer `262144` byte (`fetch.rs:1261`) chỉ để tính SHA-1.
  - `packages/app-lib/src/state/content_store/adapters/filesystem.rs` gọi `sync_all()` / `sync_directory()` tại các dòng `24,26,78,81,127,182,222,225,312,327`.
- **Blocking I/O trên Tokio worker threads:**
  - `packages/app-lib/src/launcher/download.rs:948-965`: `zip::ZipArchive::new` và `archive.extract(...)` chạy đồng bộ trên luồng async (không dùng `spawn_blocking`).
  - `packages/app-lib/src/launcher/download.rs:232-270,354-377,785-810`: gọi `Path::exists()` / `try_exists()` đồng bộ trong vòng lặp assets/libraries.
  - `packages/app-lib/src/state/process.rs:941-948`: `append_to_log_file` gọi `std::fs::File::write_all` đồng bộ không đệm theo từng dòng log game.
  - `packages/app-lib/src/state/discord.rs`: gọi `DiscordIpcClient` (`connect`, `set_activity`, `clear_activity`, `reconnect`) đồng bộ trong `async fn` khi đang giữ `RwLockWriteGuard`.

### 3.3 Chi phí Render WebView & Tiến trình nền (`apps/app` + `apps/app-frontend`)

- **WebView quảng cáo phụ `"ads-window"` (`apps/app/src/api/ads.rs`, `apps/app/capabilities/ads.json`):**
  - Tạo từ `init_ads_window` (`ads.rs:559-578`), tải `AD_LINK = "https://modrinth.com/wrapper/app-ads-cookie"` (`ads.rs:44`), kích hoạt bởi `apps/app-frontend/src/App.vue:1410-1425` và `apps/app-frontend/src/app/shell/sidebar/promotion.vue:74`.
  - Tiêm 8 script JS (`ads-consent/*.js`) vào mọi frame (`ads.rs:538-548,560`), bật `.transparent(true)` (`ads.rs:567`), tắt WebView2 tracking prevention (`COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE`, `ads.rs:117`), spoof UA Chrome 128 (`ads.rs:55-61`).
  - **Không bao giờ hủy khi ẩn/minimize/chạy game:** chỉ `SetIsVisible(false)` và đẩy ra `(-1000, -1000)` (`ads.rs:479-484`).
  - **Vòng lặp reload mỗi 5 phút** (`ads.rs:316-339`) để giảm leak bộ nhớ quảng cáo.
  - **Vòng lặp polling che khuất mỗi 200ms** (`ads.rs:374-382`): gọi `is_ads_webview_occluded` (`apps/app/src/api/ads_occlusion_windows.rs:11-77`) duyệt Z-order HWND (`GetTopWindow` / `GW_HWNDNEXT` + `DwmGetWindowAttribute`) **5 lần/giây** kể cả khi thu nhỏ hoặc chưa tạo `"ads-window"`.
  - `on_window_event` (`ads.rs:345-367`): spawn thêm task trễ `100ms` cho **mọi** window event.
  - _(Lưu ý: toàn bộ cụm quảng cáo này sẽ bị gỡ bỏ hoàn toàn ở **Milestone 3**, mang lại mức giảm RAM/CPU nền lớn nhất mà không ảnh hưởng gameplay.)_
- **Các tiến trình / vòng lặp nền khác:**
  - `tauri-plugin-window-state` (`apps/app/src/main.rs:264-272`): lưu vị trí/kích thước/maximized vào `app-window-state.json`.
  - `FriendsSocket` (`packages/app-lib/src/state/friends.rs:301-345`): thức dậy mỗi **`1s`** (`friends.rs:341`), ping mỗi `10s`, reconnect mỗi `30s`.
  - `hyper` HTTP server (`apps/app/src/api/oauth_utils/auth_code_reply.rs:41-58,247-262`): **chỉ chạy tạm thời** trong phiên OAuth (không chạy nền lúc startup).
  - `ProcessManager` (`packages/app-lib/src/state/process.rs:36,429-447,1126-1143`): giữ vòng đệm `LOG_BUFFER_CAPACITY = 50_000` dòng mỗi instance, poll `try_wait()` mỗi `100ms` lúc handshake và mỗi **`50ms`** suốt thời gian Minecraft chạy (comment ghi nhầm `10ms`).
- **Tác nhân CPU/GPU trên Frontend:**
  - 44 điểm dùng `listen(` / `useAppEvent(` trong `apps/app-frontend/src`.
  - Polling đáng chú ý: `apps/app-frontend/src/pages/Skins.vue:907` (`window.setInterval(checkUserChanges, 250)` — 4 lần/giây khi mở trang Skins); `features/instances/queries.ts:176,187` (`60_000ms`); `pages/instance/layout.vue:459`, `features/instances/linked-server/queries.ts:32`, `use-jump-back-in-servers.ts:74` (`30_000ms`); `App.vue:498` (`5m` reachability); `App.vue:1763` (`5m` `checkLinuxUpdates`).
  - **Three.js (`SkinPreviewRenderer`):** tải lazy qua `defineAsyncComponent` (`packages/ui/src/components/skin/SkinPreviewRenderer.vue:4`), nhưng khi mount chạy vòng **`requestAnimationFrame` vô hạn** (`packages/ui/src/components/skin/use-skin-preview-renderer.ts:115-125,131`) với `antialias: true`, không dừng khi `document.hidden` hoặc cảnh đứng yên.
  - `motion-v` và `backdrop-blur` (`apps/app-frontend/src/App.vue:2017`, `packages/ui/src/components/user/AccountSwitchOverlay.vue:5`, `packages/ui/src/layouts/shared/files-tab/components/editor/FileImageViewer.vue:25`).
- **Cờ ẩn cửa sổ khi chạy game:** hiện chỉ có `Settings.hide_on_process_start` (mặc định `false` tại `packages/app-lib/migrations/20240711194701_init.sql:28`) gọi `window.minimize()?` (`packages/app-lib/src/launcher/mod.rs:1395-1405`), và `refocus_on_game_close` (`packages/app-lib/src/state/process.rs:1182-1188`). Không có cơ chế hibernate / tray-hide / WebView2 `TrySuspend`.

### 3.4 Cấu hình Rust Compile & Dependencies (`Cargo.toml` / `.cargo/config.toml`)

- **Root `Cargo.toml:390-412`:**
  - `[profile.release]`: `opt-level = "s"`, `strip = true`, `lto = true`, `panic = "abort"`.
  - `[profile.release-with-thin-lto]`: kế thừa `release`, `lto = "thin"`.
  - `[profile.release-labrinth]`: `opt-level = 2`, `debug = "line-tables-only"`, `strip = false`, `lto = "thin"`, `panic = "unwind"`.
  - `[profile.dev.package.*]`: `opt-level = 3` cho `fdeflate`, `flate2`, `miniz_oxide`, `modrinth-skin-rendering`, `png`, `sqlx-macros`.
- **`.cargo/config.toml:1-9`:** Windows dùng `linker = "rust-lld"` và `rustflags = ["-C", "link-args=/STACK:16777220"]` (~16 MiB stack mặc định).
- **Cảnh báo dependencies thừa trong `apps/app/Cargo.toml`:**
  - Dòng `54`: `tauri` bật **`"devtools"` vô điều kiện** (lọt cả vào release build).
  - Dòng `40` vs `63`: `tauri-plugin-updater` khai báo vô điều kiện ở `[dependencies]` (dòng `40`) dù feature `updater = []` rỗng (dòng `93`) và dòng `63` lại khai báo `optional = true` riêng cho Linux — dẫn tới Windows/macOS luôn link `tauri-plugin-updater`.
  - Chưa kiểm chứng: liệu workspace feature unification có kéo `aws-lc-rs` vào `theseus_gui` hay không (cần chạy `cargo tree`).

### 3.5 Quản lý cấu hình JVM mặc định

- **Mặc định ban đầu (`packages/app-lib/migrations/20240711194701_init.sql:20-23`):** `mc_memory_max = 2048`, `extra_launch_args = []`, `custom_env_vars = []`.
- **Tự động migrate (`packages/app-lib/src/state/settings.rs:451-460`):** nâng `version 1 → 2 → 3`; nếu `memory.maximum == 2048` sẽ đổi sang `default_memory_max_mb()`.
- **Công thức hiện tại (`packages/app-lib/src/api/jre.rs:646-666`):**
  ```rust
  let system_gib = system_memory_bytes() / (1024 * 1024 * 1024);
  if system_gib < 8 {
      2048
  } else if system_gib >= 24 {
      6144
  } else {
      4096
  }
  ```
- **Cờ JVM mặc định (`packages/app-lib/src/launcher/args.rs:138-179`):** chỉ truyền `-Xmx{memory.maximum}M`, QuickPlay properties, **`-XX:-UseBASE64Intrinsics`** (khi Java >= 17, `CVE-2026-114938`), và `custom_args`. Không truyền `-Xms`, không truyền cờ GC tối ưu mặc định. Slider frontend (`apps/app-frontend/src/features/java/memory-slider.vue:8`) đặt `MIN_MEMORY_MB = 512`, step `64`.
- **Hệ quả trên máy 8 GB RAM Windows:** phép chia nguyên `total_memory / GiB` tạo "vách đá":
  - Nếu RAM khả dụng `>= 8.0 GiB` → mặc định **`-Xmx4096M`** (chỉ tính heap; chưa gồm Metaspace, Code Cache, Direct Buffers, thread stacks, LWJGL/GPU driver) → còn `< 4 GiB` cho Windows + CookieLauncher + WebView2 chính + WebView2 quảng cáo → dễ swap/giật lag.
  - Nếu iGPU giữ lại một phần RAM khiến `total_memory` là `7.8 GiB` → tụt gấp đôi xuống **`-Xmx2048M`**.

## 4. Đề xuất các phương án tối ưu cụ thể (Zero-Regression)

### P0 — Tác động cao, rủi ro thấp (Ưu tiên M3/M5)

| #   | Đề xuất                                                                                             | File đích                                                                                                                            | Tác động ước tính                                                                                                                                                                                    | Rủi ro & Kiểm chứng                                                                                                                                           |
| :-- | :-------------------------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1   | **Gỡ bỏ hoàn toàn `"ads-window"`, vòng lặp 200ms HWND occlusion và reload 5 phút** (thực hiện ở M3) | `apps/app/src/api/ads.rs`, `apps/app/src/api/ads_occlusion_windows.rs`, `apps/app/capabilities/ads.json`                             | Loại bỏ 1 cây tiến trình WebView2 phụ, 5×/s DWM/HWND scan, giảm RAM/CPU nền đáng kể                                                                                                                  | Rủi ro rất thấp (chỉ cần gỡ đồng bộ cả event `ads_consent_required` và call-site frontend). Kiểm chứng bằng Process Explorer & network log 0 request ads      |
| 2   | **Tính đồng thời SHA-1 + SHA-512 trong 1 lần stream & giảm bão `sync_all()`**                       | `packages/app-lib/src/util/content_hash.rs`, `packages/app-lib/src/util/fetch.rs:570-604,1078-1089`                                  | Loại bỏ lần đọc lại file từ đĩa (double-read) cho mọi asset/library kiểm tra SHA-1; giảm spike disk I/O khi tải modpack lớn                                                                          | Giữ nguyên so sánh hash byte-for-byte. Kiểm chứng bằng unit test hash mismatch & test tải modpack thực tế                                                     |
| 3   | **Dừng vòng lặp 10s `migrate_instance_copies` khi không còn dữ liệu cần migrate**                   | `packages/app-lib/src/state/mod.rs:169-177`, `packages/app-lib/src/state/content_store/commands/migration.rs:130-189`                | Chấm dứt quét SQLite + filesystem vô ích mỗi 10s ở trạng thái Idle                                                                                                                                   | Chỉ kích hoạt lại khi có sự kiện import/install. Kiểm chứng migration test sẵn có trong `theseus`                                                             |
| 4   | **Chế độ ngủ đông UI (UI Hibernation) khi Minecraft khởi chạy**                                     | `packages/app-lib/src/launcher/mod.rs:1395-1405`, `packages/app-lib/src/state/process.rs:1182-1188`, `apps/app-frontend/src/App.vue` | Tạm dừng animation/polling khi game chạy; tùy chọn thu gọn cửa sổ & gọi WebView2 `TrySuspend` khi ẩn -> nhường tối đa RAM/GPU cho game                                                               | Mặc định khôi phục sạch khi game thoát; không chạm vào tiến trình Minecraft. Kiểm chứng vòng đời launch -> hide -> exit -> resume                             |
| 5   | **Sửa công thức `default_memory_max_mb()` cho máy 8 GB RAM**                                        | `packages/app-lib/src/api/jre.rs:655-666`                                                                                            | Tránh vách đá 2048/4096 MiB (ví dụ: `< 6 GiB` -> `1536`, `6..=9 GiB` -> `2560–3072`, `10..=15 GiB` -> `4096`, `>= 16 GiB` -> `4096–6144` MiB có chừa headroom OS) + giữ tùy chọn ghi đè per-instance | Tuyệt đối giữ nguyên `-XX:-UseBASE64Intrinsics` (`CVE-2026-114938`). Có thể kèm preset G1GC tùy chọn cho Java 17/21+ (không ép đè cờ tùy biến của người dùng) |

### P1 — Tác động trung bình, sửa sạch

| #   | Đề xuất                                                                                | File đích                                                                                                                                                                                                                                                                | Ghi chú                                                                                                                                |
| :-- | :------------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------- |
| 6   | **Gate `devtools` chỉ bật ở dev/feature & sửa `tauri-plugin-updater` optional mọi OS** | `apps/app/Cargo.toml:40,54,63`                                                                                                                                                                                                                                           | Giảm kích thước binary release và loại bỏ crate updater/devtools thừa (phối hợp M4)                                                    |
| 7   | **Đưa blocking I/O ra khỏi Tokio worker threads**                                      | `packages/app-lib/src/launcher/download.rs:948-965` (`spawn_blocking` cho `ZipArchive::extract`), `packages/app-lib/src/state/process.rs:941-948` (`BufWriter`/channel logger), `packages/app-lib/src/state/discord.rs` (`spawn_blocking`, không giữ `RwLockWriteGuard`) | Ngăn stall async executor khi giải nén natives hoặc game spam log                                                                      |
| 8   | **Giảm tần suất wake-up của `ProcessManager` & `FriendsSocket`**                       | `packages/app-lib/src/state/process.rs:1126-1143`, `packages/app-lib/src/state/friends.rs:301-345`                                                                                                                                                                       | `FriendsSocket` sleep theo deadline `10s`/`30s` thay vì thức mỗi `1s`; tăng chu kỳ `try_wait` hợp lý (ví dụ `200-250ms` sau handshake) |
| 9   | **Tôn trọng `settings.max_concurrent_downloads` & thêm backoff khi retry**             | `packages/app-lib/src/launcher/download.rs:40,785,886`, `packages/app-lib/src/util/fetch.rs:956-1109`                                                                                                                                                                    | Bỏ hardcode `8`, giới hạn bằng semaphore theo cấu hình người dùng; thêm jittered backoff ngắn cho lỗi 5xx/mạng                         |
| 10  | **Tạm dừng vòng `requestAnimationFrame` của Three.js khi ẩn/đứng yên**                 | `packages/ui/src/components/skin/use-skin-preview-renderer.ts:115-125`                                                                                                                                                                                                   | Pause khi `document.hidden` và chỉ render lại khi camera/input/skin thay đổi                                                           |
| 11  | **Không ép `force = Some(true)` khi refresh version JSON trên mọi lần launch**         | `packages/app-lib/src/launcher/mod.rs:886-894`                                                                                                                                                                                                                           | Dùng TTL/cache để tránh tải lại JSON cho toàn bộ instance mỗi khi mở launcher                                                          |

### P2 — Tinh chỉnh & Dọn dẹp

| #   | Đề xuất                                                                           | File đích                                                                                        | Ghi chú                                                                                                                                                                  |
| :-- | :-------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------- | :----------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 12  | **Tinh chỉnh SQLite PRAGMA & bỏ chạy kép `stale_data_cleanup`**                   | `packages/app-lib/src/state/db.rs:39,48,57-70`                                                   | Đặt tường minh `synchronous(Normal)` (an toàn với WAL), `temp_store = MEMORY`, `cache_size` hợp lý, `acquire_timeout`; chỉ chạy `stale_data_cleanup` 1 lần sau migration |
| 13  | **Cache `ModrinthCredentials` trong bộ nhớ (invalidate khi auth đổi)**            | `packages/app-lib/src/state/mr_auth.rs`, `packages/app-lib/src/util/fetch.rs:944-949`            | Tránh truy vấn SQLite trên từng API/CDN call                                                                                                                             |
| 14  | **Tránh giữ SQLx cursor mở khi refresh token qua mạng**                           | `packages/app-lib/src/state/minecraft_auth.rs:788-824`                                           | `.fetch_all(exec).await?` vào `Vec` trước rồi mới refresh (cũng hỗ trợ làm sạch cho M2 Offline Profile)                                                                  |
| 15  | **Gộp truy vấn N+1 trong `RuntimeStorage::read` & bỏ poll `250ms` ở `Skins.vue`** | `packages/app-lib/src/state/runtime_cache.rs:28-46`, `apps/app-frontend/src/pages/Skins.vue:907` | Batch query launch context; thay `setInterval(checkUserChanges, 250)` bằng reactive watch/event                                                                          |
| 16  | **Đánh giá `[profile.release]` `opt-level`**                                      | `Cargo.toml:390-394`                                                                             | Benchmark `opt-level = 2` / `3` so với `"s"` (đánh đổi kích thước binary vs tốc độ băm/giải nén)                                                                         |

## 5. Lộ trình áp dụng & Kịch bản Benchmark kiểm chứng

- **Thứ tự thực hiện:** P0 #1 (ở M3 khi gỡ ads) → P0 #2, #3, #4, #5 & P1 #6–#11 (ở M5) → P2 #12–#16 (ở M5 nếu benchmark chứng minh đáng giá).
- **Kịch bản đo Before/After tại M5/M7 (chưa đo tại M1):**
  1. **Cold start** (thời gian từ launch exe tới `show_window` và số HTTP request ra ngoài).
  2. **Idle 5 phút** tại Home & Library (Private Working Set RAM + tổng CPU% của tiến trình Rust & mọi tiến trình `msedgewebview2.exe`).
  3. **Tải modpack kiểm thử** (thời gian hoàn tất, tổng bytes disk read/write, số lần `sync_all` / CPU spike).
  4. **Đang chạy Minecraft trên cấu hình giới hạn 8 GB RAM** (so sánh Launcher mở nền vs chế độ UI Hibernated / minimized).
  5. **Tiêu chí Pass/Fail bắt buộc:** `cargo test -p theseus --lib` pass 100%, hash verification SHA-1/SHA-512 không bị bỏ qua, kết nối thành công server local `online-mode=false` (M2/M7), `-XX:-UseBASE64Intrinsics` giữ nguyên cho Java >= 17.

## 6. Kết quả đo đạc thực tế bản Release (M7)

Các số liệu dưới đây được đo trực tiếp trên máy phát triển Windows (`7.68 GB` RAM vật lý) ngày `2026-12-24` bằng bản build thực tế và thư mục cấu hình cô lập (`THESEUS_CONFIG_DIR` trỏ tới `$env:TEMP\cookielauncher_m7_smoke_20261224_064207`, không chạm `%APPDATA%`).

### 6.1. Phát hiện về cấu hình build Release trên máy 8 GB RAM

- **`[profile.release]` (`lto = true`, fat LTO):** Tiến trình `rustc` đạt `4,422.2 MiB` private commit (`403.7 MiB` working set) trong khi RAM vật lý trống chỉ còn `0.80 GB`, gây swap thrashing kéo dài hơn 17 phút ở bước link nên đã chủ động dừng.
- **`[profile.release-with-thin-lto]` (profile sẵn có của workspace: `opt-level = "s"`, `strip = true`, `panic = "abort"`, `lto = "thin"`) với `-j 2`:** Biên dịch thành công sạch lỗi (`exit 0`, `25m 38s`, mỗi `rustc` giữ ở mức ~`127–306 MiB` private commit, RAM trống `~1.64 GB`).
- **Tệp thực thi đầu ra:** `target/release-with-thin-lto/theseus_gui.exe` — kích thước **`57,354,752` bytes (`54.7 MiB`)**.

### 6.2. Kết quả Smoke Test & Đo RAM / WebView2 thực tế (Idle ~12s)

| Thành phần                             | Số tiến trình | Working Set (MiB) | Private Memory (MiB) |
| :------------------------------------- | :-----------: | ----------------: | -------------------: |
| `theseus_gui.exe` (Rust backend + IPC) |       1       |           `81.14` |              `34.44` |
| `msedgewebview2.exe` (cây tiến trình)  |       6       |          `588.03` |             `358.57` |
| **Tổng cộng (cold idle sau 12s)**      |     **7**     |        **669.17** |           **393.01** |

- Chi tiết từng tiến trình con `msedgewebview2.exe`: PID `108296` (`262.00` / `232.34` MiB), PID `114672` (`142.76` / `66.55` MiB), PID `115680` (`110.07` / `36.07` MiB), PID `19672` (`43.32` / `13.43` MiB), PID `114324` (`20.29` / `7.50` MiB), PID `109484` (`9.59` / `2.67` MiB).
- Ứng dụng giữ trạng thái chạy ổn định sau 12 giây (`MAIN_HAS_EXITED=False`), không có tiến trình `ads-window` phụ.

### 6.3. Kiểm chứng SQLite & Log khi chạy thật

- **SQLite (`app.db`):** Tạo đủ `app.db`, `app.db-wal`, `app.db-shm`; `PRAGMA journal_mode` trả về `wal`. (Lưu ý: `PRAGMA synchronous` đọc qua kết nối Python read-only độc lập trả về `2` theo mặc định kết nối của Python vì đây là PRAGMA theo từng connection; pool của `theseus` áp dụng `SqliteSynchronous::Normal` và đã được xác minh bởi unit test `state::db::tests::app_db_pool_applies_expected_pragmas`.)
- **Schema & Migration thực tế:** Bảng `minecraft_users` có đủ cột `uuid,active,username,access_token,refresh_token,expires,is_offline`; `app_metadata.app_version = '1.0.0-local'`; `app_metadata.installation_id = None` (analytics đã tắt); **`settings.mc_memory_max = 2560` MiB** (tự động tính an toàn cho host `7.68 GB` RAM).
- **Log khởi động (`launcher_logs/session_20261224_064209.log`):** Xác nhận `"Initialized tracing subscriber. Loading CookieLauncher!"`, `app_identifier="dev.khoasupert1.cookielauncher"`, `0` panic, `0` `ads-window`, `0` updater check. Ghi nhận minh bạch 1 request mạng chuẩn của app tới `https://api.modrinth.com/cdn-cgi/trace` (`268 bytes`).

### 6.4. Giới hạn chưa tự động hóa (cần kiểm chứng thủ công)

- **Chưa đo benchmark Before (upstream gốc) vs After** vì không build bản upstream chưa chỉnh sửa trên cùng máy.
- **Chưa tự động chạy Minecraft client thật** để đo RAM khi chơi game thực tế hay đo trực tiếp chế độ `game-running-hibernated`, và **chưa tự động kết nối vào một server local `online-mode=false` đang chạy** (hợp đồng CLI launch offline `--username`/`--uuid`/`--accessToken 0`/`--userType legacy`/`-Xmx2560M`/`-XX:-UseBASE64Intrinsics` đã được kiểm chứng bằng unit/integration test `m7_offline_launch_contract_end_to_end`).
- **Chưa đo tốc độ tải modpack lớn** (disk read/write, số lần `sync_all`) trong điều kiện mạng thật.
