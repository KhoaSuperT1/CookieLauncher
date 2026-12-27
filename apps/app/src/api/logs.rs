use crate::api::Result;
use tauri::Manager;
use theseus::logs::LogType;
use theseus::logs::{self, CensoredString, LatestLogCursor, Logs};

const MAX_WEBVIEW_LOG_BYTES: usize = 8 * 1024;

#[derive(Default)]
pub struct LiveLogStreamWebviews(dashmap::DashSet<String>);

fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

/*
A log is a struct containing the filename string, stdout, and stderr, as follows:

pub struct Logs {
    pub filename:  String,
    pub stdout: String,
    pub stderr: String,
}
*/

pub fn init<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    let builder = tauri::plugin::Builder::new("logs");
    #[cfg(debug_assertions)]
    let builder = builder.js_init_script(include_str!("webview-logs.js"));
    builder
        .setup(|app, _| {
            app.manage(LiveLogStreamWebviews::default());
            Ok(())
        })
        .on_event(|app, event| {
            if let tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Destroyed,
                ..
            } = event
            {
                let set = &app.state::<LiveLogStreamWebviews>().0;
                set.remove(label);
                theseus::process::set_live_log_stream_enabled(!set.is_empty());
            }
        })
        .invoke_handler(tauri::generate_handler![
            logs_get_logs,
            logs_get_logs_by_filename,
            logs_get_output_by_filename,
            logs_delete_logs,
            logs_delete_logs_by_filename,
            logs_get_latest_log_cursor,
            logs_get_live_log_buffer,
            logs_clear_live_log_buffer,
            logs_set_live_stream_enabled,
            logs_log_webview,
        ])
        .build()
}

#[tauri::command]
pub fn logs_set_live_stream_enabled<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    state: tauri::State<'_, LiveLogStreamWebviews>,
    enabled: bool,
) {
    if enabled {
        state.0.insert(webview.label().to_string());
    } else {
        state.0.remove(webview.label());
    }
    theseus::process::set_live_log_stream_enabled(!state.0.is_empty());
}

#[tauri::command]
pub fn logs_log_webview<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    level: &str,
    message: &str,
) {
    let label = webview.label();
    let message = truncate_utf8_bytes(message, MAX_WEBVIEW_LOG_BYTES);
    match level {
        "trace" => {
            tracing::trace!(target: "webview", webview = label, "{message}")
        }
        "debug" => {
            tracing::debug!(target: "webview", webview = label, "{message}")
        }
        "warn" => {
            tracing::warn!(target: "webview", webview = label, "{message}")
        }
        "error" => {
            tracing::error!(target: "webview", webview = label, "{message}")
        }
        _ => tracing::info!(target: "webview", webview = label, "{message}"),
    }
}

/// Get all logs for an instance, sorted by filename.
#[tauri::command]
pub async fn logs_get_logs(
    instance_id: &str,
    clear_contents: Option<bool>,
) -> Result<Vec<Logs>> {
    let val = logs::get_logs(instance_id, clear_contents).await?;

    Ok(val)
}

/// Get a log struct for an instance by filename.
#[tauri::command]
pub async fn logs_get_logs_by_filename(
    instance_id: &str,
    log_type: LogType,
    filename: String,
) -> Result<Logs> {
    Ok(logs::get_logs_by_filename(instance_id, log_type, filename).await?)
}

/// Get the output for an instance by filename.
#[tauri::command]
pub async fn logs_get_output_by_filename(
    instance_id: &str,
    log_type: LogType,
    filename: String,
) -> Result<CensoredString> {
    Ok(logs::get_output_by_filename(instance_id, log_type, &filename).await?)
}

/// Delete all logs for an instance.
#[tauri::command]
pub async fn logs_delete_logs(instance_id: &str) -> Result<()> {
    Ok(logs::delete_logs(instance_id).await?)
}

/// Delete a log for an instance by filename.
#[tauri::command]
pub async fn logs_delete_logs_by_filename(
    instance_id: &str,
    log_type: LogType,
    filename: String,
) -> Result<()> {
    Ok(logs::delete_logs_by_filename(instance_id, log_type, &filename).await?)
}

/// Get live log from a cursor
#[tauri::command]
pub async fn logs_get_latest_log_cursor(
    instance_id: &str,
    cursor: u64, // 0 to start at beginning of file
) -> Result<LatestLogCursor> {
    Ok(logs::get_latest_log_cursor(instance_id, cursor).await?)
}

/// Get all buffered live log lines for an instance.
#[tauri::command]
pub async fn logs_get_live_log_buffer(
    instance_id: &str,
) -> Result<CensoredString> {
    Ok(logs::get_live_log_buffer(instance_id).await?)
}

/// Clear the live log buffer for an instance.
#[tauri::command]
pub async fn logs_clear_live_log_buffer(instance_id: &str) -> Result<()> {
    logs::clear_live_log_buffer(instance_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::truncate_utf8_bytes;

    #[test]
    fn truncate_utf8_bytes_respects_char_boundaries() {
        assert_eq!(truncate_utf8_bytes("hello", 10), "hello");
        assert_eq!(truncate_utf8_bytes("hello", 5), "hello");
        assert_eq!(truncate_utf8_bytes("hello", 3), "hel");
        assert_eq!(truncate_utf8_bytes("hello", 0), "");

        let emoji = "ab😀cd";
        assert_eq!(truncate_utf8_bytes(emoji, 2), "ab");
        assert_eq!(truncate_utf8_bytes(emoji, 3), "ab");
        assert_eq!(truncate_utf8_bytes(emoji, 5), "ab");
        assert_eq!(truncate_utf8_bytes(emoji, 6), "ab😀");
        assert_eq!(truncate_utf8_bytes(emoji, 7), "ab😀c");

        let cjk = "漢a";
        assert_eq!(truncate_utf8_bytes(cjk, 2), "");
        assert_eq!(truncate_utf8_bytes(cjk, 3), "漢");
    }
}
