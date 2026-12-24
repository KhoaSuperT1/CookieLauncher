# Changelog — CookieLauncher vs Modrinth App

So sánh nhanh các điểm khác biệt chính giữa **CookieLauncher (`v1.0.0-local`)** và bản gốc **Modrinth App** (`modrinth/code` @ `40db6f5`, 2026).

## Điểm khác biệt chính

### 1. Tài khoản & Đăng nhập

- **Hỗ trợ song song 2 chế độ:** Giữ nguyên đăng nhập **Minecraft Premium (Microsoft OAuth)** mặc định của Modrinth App, đồng thời bổ sung **Offline / Local Testing Profile**.
- **Offline Profile:** Chỉ cần nhập username (`3–16` ký tự `[A-Za-z0-9_]`), tự sinh Offline UUID v3 chuẩn `OfflinePlayer:<username>`, lưu cột `is_offline` trong SQLite và truyền `--userType legacy --accessToken 0` khi khởi chạy game (phục vụ test server LAN / `online-mode=false`).
- Tài khoản Microsoft Premium vẫn truyền `--userType msa` kèm access token thật như bản gốc.

### 2. Quyền riêng tư & Dọn dẹp giao diện

- **Gỡ quảng cáo & promo:** Vô hiệu hóa hoàn toàn plugin `ads` / cửa sổ quảng cáo phụ (`ads-window`), nút Hosting, Modrinth+, Intercom, SurveyPopup và các banner quảng cáo/thông báo cũ.
- **Tắt telemetry & theo dõi thương mại:** Vô hiệu hóa Sentry, Tally và analytics (`installation_id` luôn bị xóa).
- **Siết lại CSP & allowlist:** Loại bỏ các domain quảng cáo/tracking (`sentry.io`, `stripe`, `intercom`, `tally.so`, ...).
- **Giữ nguyên API cốt lõi:** Vẫn kết nối bình thường với Modrinth API v2 (`api.modrinth.com/v2`), Modrinth Launcher Meta (`launcher-meta.modrinth.com/minecraft/v0/manifest.json`) và Mojang API (`piston-meta.mojang.com`, `textures.minecraft.net`).

### 3. Auto-Updater

- **Tắt hoàn toàn updater gốc của Modrinth:** `tauri-plugin-updater` chuyển sang optional (tắt mặc định), vô hiệu hóa capability và `checkUpdates()`, tránh bị ghi đè bản build tùy biến.

### 4. Giao diện & Thương hiệu

- **Đổi định danh & cô lập dữ liệu:** `productName` = `CookieLauncher`, `identifier` = `dev.khoasupert1.cookielauncher`, thư mục backup SQLite riêng để không đụng dữ liệu Modrinth App gốc.
- **Theme mới:** Warm Cookie Espresso + Amber Gold (`IBM Plex Sans` + `JetBrains Mono`).
- **Logo bánh quy công nghệ mới:** Thay đồng bộ app icon (`apps/app/icons/*`), favicon, màn hình loading (`SplashScreen`), màn hình chào (`Welcome to Cookieee`), thanh tiêu đề và footer cài đặt.

### 5. Hiệu năng & Tài nguyên (tối ưu cho máy 8 GB RAM)

- Tính đồng thời **SHA-1 + SHA-512** trong 1 lần đọc file (giảm đọc đĩa lặp).
- **Mặc định JVM an toàn cho máy 8 GB RAM:** Tự động đặt `-Xmx2560M` (giữ nguyên `-XX:-UseBASE64Intrinsics` cho Java >= 17).
- **SQLite & background tasks:** Bật WAL + `synchronous = NORMAL` + `temp_store = MEMORY` + `cache_size = -16000`, thêm in-memory cache cho `ModrinthCredentials`, dừng vòng lặp migrate vô hạn 10s, chuyển giải nén zip & Discord IPC sang `spawn_blocking`, tôn trọng `max_concurrent_downloads`.
- **Giảm tải UI khi chạy ngầm/chơi game:** Tạm dừng hiệu ứng (`game-running-hibernated`), tạm dừng render Three.js khi ẩn/chơi game, giảm tần suất poll trang Skin (`250ms` → `2000ms` và bỏ qua khi ẩn).
- Gỡ bỏ `devtools` khỏi bản build release mặc định; dùng profile `[profile.release-with-thin-lto]` (`-j 2`) khi build trên máy 8 GB RAM.
- Tách toàn bộ lệnh `invoke()` ra khỏi `.vue` vào lớp service (`VUE_DIRECT_INVOKE_COUNT = 0`).

### 6. Dọn dẹp repository

- Gỡ khỏi GitHub các tài sản thương hiệu Modrinth cũ và file CI/config nội bộ không dùng của upstream (`.github/`, `.idea/`, `.mergify.yml`, `standards/`, `AGENTS.md`, `.agents/`, `modrinth-social-icon.png`, `modrinth_app.svg`) để sạch repo và tuân thủ `COPYING.md`.
- Lưu ý: các package lõi dùng chung trong `apps/` và `packages/` vẫn được giữ nguyên để không làm hỏng `pnpm install` / `Cargo.toml` workspace.
