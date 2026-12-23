# CookieLauncher

Bản fork tùy biến từ mã nguồn mở **Modrinth App** (`modrinth/code` — cụm `apps/app`, `apps/app-frontend`, và `packages/app-lib` / `theseus`) phục vụ nhu cầu sử dụng cá nhân và kiểm thử server Minecraft cục bộ / LAN (`online-mode=false`).

- **Upstream snapshot:** `modrinth/code` @ `40db6f5` (`40db6f53103793ff08b8b725e09094a7091bba91`)
- **Merged base commit:** `f982c67` (giữ nguyên commit khởi tạo `e8b7805` trên `main`, không force-push)
- **Năm cập nhật:** 2026

## Mục tiêu & Nguyên tắc bất biến

1. **Giữ nguyên API cốt lõi:** Duy trì tích hợp **Modrinth API v2** (tìm kiếm, tải, cập nhật mods / resource packs / shaders) và **Mojang Version Manifest** (tải phiên bản game, assets, libraries, loader metadata).
2. **Cách ly dữ liệu cục bộ:** Đổi `productName`, `mainBinaryName`, tiêu đề cửa sổ thành `CookieLauncher`, `identifier` thành `dev.khoasupert1.cookielauncher`, và thư mục sao lưu SQLite thành `CookieLauncher/Backups/app-db` để không ảnh hưởng tới dữ liệu của bản Modrinth App chính thức.
3. **Không làm hỏng gameplay:** Không can thiệp vào logic phân giải dependency mod, kiểm tra SHA1/SHA512, hay cấu trúc classpath/natives khi launch Minecraft.
4. **Tắt Auto-Updater gốc (Phương án A — Milestone 4):** Vô hiệu hóa hoàn toàn updater gốc của Modrinth để bản build tùy biến không bao giờ bị ghi đè.

## Lộ trình triển khai (Milestones)

| Milestone | Phạm vi                                                                                             | Trạng thái   | Kiểm chứng thực tế                                                                                                                                                                                                                                                                                                                                                                                                           |
| :-------- | :-------------------------------------------------------------------------------------------------- | :----------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **M0**    | Toolchain, merge upstream `40db6f5`, cô lập định danh, baseline build/test, `README.md`             | **Hoàn tất** | `pnpm install`, `@modrinth/app-frontend` build, `cargo clippy` (`theseus` + `theseus_gui`), `cargo test -p theseus --lib` (`73 passed; 0 failed`)                                                                                                                                                                                                                                                                            |
| **M1**    | Kiểm toán song song chuyên sâu (Agent 1: Hiệu năng & Tài nguyên; Agent 2: Kiến trúc UI/UX)          | **Hoàn tất** | Đã xác minh đường dẫn mã nguồn & xuất [`PERF_RESOURCE_AUDIT.md`](docs/audits/PERF_RESOURCE_AUDIT.md) và [`FRONTEND_UI_AUDIT.md`](docs/audits/FRONTEND_UI_AUDIT.md) (read-only, không bịa số đo runtime)                                                                                                                                                                                                                      |
| **M2**    | Offline Mode / Local Testing Profile (Offline UUID v3 chuẩn `OfflinePlayer:<username>`)             | **Hoàn tất** | `cargo clippy` (`exit 0`), `cargo test -p theseus --lib` (`78 passed; 0 failed`, gồm 5 test M2 + đối chiếu Java 21 `UUID.nameUUIDFromBytes`), `@modrinth/app-frontend` build (`exit 0`, 4600 modules). Chưa test launch GUI + kết nối server `online-mode=false` thực tế (sẽ verify tại M7)                                                                                                                                  |
| **M3**    | Gỡ bỏ ads, promo hosting, ad webview và telemetry không cần thiết; giữ Modrinth API v2 & Mojang API | **Hoàn tất** | `cargo clippy` (`exit 0`), `cargo test -p theseus --lib` (`80 passed; 0 failed`, gồm 2 test M3), `@modrinth/app-frontend` build (`exit 0`, giảm `4600` → `4369` modules), dist scan (`0` hit cho `sentry.io`, `plugin:ads\|`, `pk_test_51JbFx`, `appCriticalAnnouncement.json`, `modrinth.plus`; `1` hit `tally.so` ở chunk lazy-load hosting `packages/ui`, đã bị chặn bởi CSP)                                             |
| **M4**    | Tắt hoàn toàn Auto-Updater gốc (Phương án A)                                                        | **Hoàn tất** | `cargo clippy` (`exit 0`), `cargo test -p theseus --lib` (`80 passed; 0 failed`), `cargo test -p theseus_gui --bin theseus_gui` (`3 passed; 0 failed`, gồm 2 test M4), `@modrinth/app-frontend` build (`exit 0`, `4367` modules), dist scan (`0` hit cho `plugin:updater\|check` và `launcher-files.modrinth.com/updates.json`)                                                                                              |
| **M5**    | Triển khai tối ưu hiệu năng & tài nguyên (theo báo cáo Agent 1, tối ưu cho máy 8GB RAM)             | **Hoàn tất** | `cargo clippy` (`exit 0`), `cargo test -p theseus --lib` (`83 passed; 0 failed`, gồm 3 test M5: single-pass SHA-1/SHA-512, JVM 8GB, SQLite PRAGMAs), `cargo test -p theseus_gui --bin theseus_gui` (`3 passed; 0 failed`), `@modrinth/app-frontend` build (`exit 0`, `4367` modules). Chưa benchmark RAM/CPU runtime thật (sẽ đo tại M7)                                                                                     |
| **M6**    | Tái thiết kế Front-end (`ui-ux-pro-max-skill`), tách lớp IPC/API và rebrand code/config             | **Hoàn tất** | Theme Warm Cookie Espresso + Amber Gold (`IBM Plex Sans` + `JetBrains Mono`), `CookieLogo.vue`, `LocalTestingStatusCard.vue`, `VUE_DIRECT_INVOKE_COUNT=0` (giảm `15` → `0`), `cargo clippy` (`exit 0`), `theseus` (`83 passed`), `theseus_gui` (`3 passed`), `@modrinth/app-frontend` (`exit 0`, `4368` modules), `0` tệp bị xóa (chưa xóa `.github/assets/*` theo xác nhận)                                                 |
| **M7**    | Hoàn tất các mục tồn đọng M0–M6, test tích hợp offline, live API check, build Release và smoke test | **Hoàn tất** | `dist/` `0` hit cả 8 chuỗi cấm & `VUE_DIRECT_INVOKE_COUNT=0`, `theseus` (`85 passed`), `theseus_gui` (`3 passed`), live API HTTP `200`, `release-with-thin-lto` (`54.7 MiB`), smoke test cô lập (RAM idle `81.14` MiB Rust + `588.03` MiB / 6 WebView2 WS, SQLite WAL + `is_offline` + `mc_memory_max=2560`, `0` panic). Chưa tự động launch Minecraft thật vào server `online-mode=false` (xem hướng dẫn thủ công bên dưới) |

## Thay đổi hoàn tất ở Milestone 7

- **Đóng các mục tồn đọng M0/M3/M5/M6:**
  - Rebrand chuỗi còn sót trong `apps/app/nsis/hooks.nsi` và `apps/app/Cargo.toml`.
  - Gỡ route `/hosting/manage` khỏi `apps/app-frontend/src/routes.js` để loại bỏ nốt chuỗi `tally.so` cuối cùng khỏi `dist/` (`1` → `0`, `0` tệp bị xóa).
  - Bỏ force-refresh `Some(true)` trong `packages/app-lib/src/launcher/mod.rs` (`refresh_installed_version_info`).
  - Chuyển `DiscordGuard` (`packages/app-lib/src/state/discord.rs`) sang `std::sync::Mutex` + `tokio::task::spawn_blocking` và đổi `large_text` sang `"CookieLauncher"`.
  - Thêm in-memory cache + invalidation (`upsert`/`deactivate_all`/`remove`) cho `ModrinthCredentials::get_active` trong `packages/app-lib/src/state/mr_auth.rs` kèm test `active_credentials_cache_lifecycle`.
  - Giảm chu kỳ `checkUserChanges` ở `apps/app-frontend/src/pages/Skins.vue` từ `250ms` lên `2000ms` và bỏ qua khi `document.hidden`.
  - Thêm test tích hợp end-to-end `m7_offline_launch_contract_end_to_end` trong `packages/app-lib/src/state/minecraft_auth.rs` kiểm chứng cô lập `dev.khoasupert1.cookielauncher`, SQLite offline credential, tham số CLI (`--username`, `--uuid` v3, `--accessToken 0`, `--userType legacy`), `-Xmx2560M` (8 GB RAM) và `-XX:-UseBASE64Intrinsics`.

## Build & Chạy bản Release (Windows, 2026)

```powershell
pnpm install
Copy-Item "packages/app-lib/.env.prod" "packages/app-lib/.env"
pnpm -w i18n:coverage
pnpm turbo run build --filter=@modrinth/app-frontend

$env:SQLX_OFFLINE = "true"
# Khuyến nghị cho máy 8 GB RAM (tránh fat-LTO swap thrashing)
cargo build --profile release-with-thin-lto -p theseus_gui -j 2
# Chạy binary sau khi build
.\target\release-with-thin-lto\theseus_gui.exe

# Tùy chọn cho máy 16 GB+ RAM
cargo build --release -p theseus_gui
```

## Kết quả kiểm chứng cuối cùng (Milestone 7)

- **Bundle & IPC hygiene:** `pnpm -w i18n:coverage && pnpm turbo run build --filter=@modrinth/app-frontend` (`exit 0`, `4352` modules). Quét `apps/app-frontend/dist/` đạt `0` hit cho cả 8 chuỗi: `sentry.io`, `tally.so`, `plugin:ads|`, `pk_test_51JbFx`, `appCriticalAnnouncement.json`, `modrinth.plus`, `plugin:updater|check`, `launcher-files.modrinth.com/updates.json`. Quét `apps/app-frontend/src/**/*.vue` đạt `VUE_DIRECT_INVOKE_COUNT=0`.
- **Rust checks & tests:** `cargo clippy -p theseus -p theseus_gui --all-targets` (`exit 0`, `0` error, 8 warning upstream cũ), `cargo test -p theseus --lib` (`85 passed; 0 failed`), `cargo test -p theseus_gui --bin theseus_gui` (`3 passed; 0 failed`).
- **Live API smoke checks:** `https://api.modrinth.com/v2/search?query=sodium&limit=1` (HTTP `200`, `hits=1`, `sodium`), `https://launcher-meta.modrinth.com/minecraft/v0/manifest.json` (HTTP `200`, `latest.release=26.4.1`, `936` versions), `https://piston-meta.mojang.com/mc/game/version_manifest_v2.json` (HTTP `200`, `latest.release=26.4.1`, `936` versions).
- **Release binary & smoke test cô lập** (chi tiết tại [`PERF_RESOURCE_AUDIT.md` — Mục 6](docs/audits/PERF_RESOURCE_AUDIT.md)):

| Chỉ số                                         | Kết quả đo thực tế (`2026-12-24`)                                                  |
| :--------------------------------------------- | :--------------------------------------------------------------------------------- |
| Tệp thực thi (`release-with-thin-lto`, `-j 2`) | `target/release-with-thin-lto/theseus_gui.exe`                                     |
| Kích thước binary                              | `57,354,752` bytes (`54.7 MiB`)                                                    |
| Main Rust process (idle sau 12s)               | `81.14 MiB` WS / `34.44 MiB` Private                                               |
| `msedgewebview2.exe` (6 tiến trình, idle 12s)  | `588.03 MiB` WS / `358.57 MiB` Private                                             |
| Tổng RAM cold idle (Rust + WebView2)           | `669.17 MiB` WS / `393.01 MiB` Private                                             |
| SQLite (`app.db`) trong `THESEUS_CONFIG_DIR`   | `journal_mode=wal`, cột `is_offline`, `mc_memory_max=2560`, `installation_id=None` |
| Log khởi động (`session_20261224_064209.log`)  | `Loading CookieLauncher!`, `0` panic, `0` `ads-window`, `0` updater                |

## Hướng dẫn kiểm thử Server Local (`online-mode=false`)

Các bước dưới đây dành cho kiểm chứng thủ công với server Minecraft thật:

1. Khởi chạy `.\target\release-with-thin-lto\theseus_gui.exe`.
2. Ở thẻ tài khoản (sidebar trái), chọn tạo **Offline / Local** profile và nhập username hợp lệ (`3–16` ký tự `[A-Za-z0-9_]`, ví dụ `DevTester`). Launcher sẽ tự sinh Offline UUID v3 chuẩn `OfflinePlayer:<username>` và truyền `--userType legacy --accessToken 0` khi khởi chạy game.
3. Tạo hoặc chọn instance Minecraft, cài mod/plugin cần thử qua Modrinth API v2.
4. Trên server local (Paper/Purpur/Fabric/Vanilla), đặt `online-mode=false` trong `server.properties`, khởi động server, rồi launch game từ CookieLauncher và kết nối tới `127.0.0.1:25565` (hoặc IP LAN).
5. **Lưu ý trung thực:** Quá trình mở cửa sổ Minecraft thật và đăng nhập trực tiếp vào server `online-mode=false` đang chạy chưa được tự động hóa trong phiên kiểm thử này.

## Thay đổi đã thực hiện ở Milestone 0

- `apps/app/tauri.conf.json`: đổi `productName`, `mainBinaryName`, `app.windows[0].title` sang `"CookieLauncher"` và `identifier` sang `"dev.khoasupert1.cookielauncher"`.
- `packages/app-lib/src/state/db_backup.rs`: đổi đường dẫn sao lưu database từ `Modrinth/Backups/app-db` sang `CookieLauncher/Backups/app-db`.
- `README.md`: thay thế nội dung gốc của monorepo bằng tài liệu cho **CookieLauncher** (không dùng hình ảnh thương hiệu trong `.github/assets/`).

## Môi trường & Kiểm chứng cục bộ (Windows, 2026)

### Phiên bản công cụ đã xác minh

- **Node.js:** `v22.23.4` (lưu ý `package.json` khai báo `engines.node >= 24.15.0`, nhưng `pnpm install` và build `@modrinth/app-frontend` đã chạy pass trên Node 22)
- **pnpm:** `12.11.2` (qua global `12.30.1`)
- **Rust:** `rustup 1.29.3`, toolchain `1.95.0-x86_64-pc-windows-msvc` (tự động cài theo ghim của workspace)
- **C++ Build Tools:** Visual Studio 2022 Build Tools (`MSVC 14.44.35207`)
- **JDK:** OpenJDK Temurin `21.0.8` (cần cho `packages/app-lib/build.rs` chạy Gradle build Java helper jars)
- **WebView2 Runtime:** `159.0.4402.78`

### Thiết lập & Lệnh kiểm tra đã chạy thành công

```powershell
pnpm install
Copy-Item "packages/app-lib/.env.prod" "packages/app-lib/.env"
pnpm -w i18n:coverage
pnpm turbo run build --filter=@modrinth/app-frontend

$env:SQLX_OFFLINE = "true"
cargo clippy -p theseus -p theseus_gui --all-targets
cargo test -p theseus --lib
```

### Kết quả kiểm chứng Baseline (Milestone 0)

- `pnpm install`: `exit code 0` (`4m 1.5s`, 12 workspace projects; có log lỗi không chặn tiến trình khi `apps/frontend postinstall` gọi API thiếu key — không ảnh hưởng `@modrinth/app-frontend`).
- `pnpm -w i18n:coverage && pnpm turbo run build --filter=@modrinth/app-frontend`: `exit code 0` (`58.57s`, `3/3 tasks`, bao gồm `vue-tsc --noEmit` và `vite build` 4599 modules).
- `SQLX_OFFLINE=true cargo clippy -p theseus -p theseus_gui --all-targets`: `exit code 0` (`653.5s` lần build đầu gồm Gradle; có các warning sẵn có của upstream, 0 lỗi).
- `SQLX_OFFLINE=true cargo test -p theseus --lib`: `exit code 0` (`299.7s`, `73 passed; 0 failed; 0 ignored`).

## Lưu ý về `apps/app/nsis/hooks.nsi`, `tauri.macos.conf.json` & Bản quyền

- **Phạm vi còn lại chưa đổi ở M0:** Các chuỗi `"Modrinth App"` trong `apps/app/nsis/hooks.nsi`, `apps/app/tauri.macos.conf.json`, và `apps/app/src/api/ads.rs` sẽ được rà soát và xử lý trong các Milestone 1, 3, 6.
- **Giấy phép (License):** Dự án gốc `modrinth/code` phân phối `apps/app`, `apps/app-frontend`, và `packages/app-lib` theo **GPL-3.0-only** (xem `apps/app/LICENSE`, `apps/app/COPYING.md`, `packages/app-lib/COPYING.md`). Mọi tệp kế thừa tuân thủ giấy phép gốc tương ứng; file `LICENSE` MIT ở thư mục gốc được giữ lại từ commit khởi tạo ban đầu của repo.
- **Thương hiệu (Branding):** Theo `COPYING.md` của upstream, bản fork phải gỡ bỏ các tài sản thương hiệu thuộc sở hữu của Rinth, Inc. (như `.github/assets/`, `.idea/icon.svg`). Các tệp này hiện chưa bị xóa ở Milestone 0 và được đưa vào danh sách xử lý tại **Milestone 6** sau khi người dùng xác nhận.
