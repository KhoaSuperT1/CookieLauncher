#[cfg(any(windows, target_os = "macos"))]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(any(windows, target_os = "macos"))]
static IS_MINIMIZED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
static LOW_MEMORY_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn handle_window_event<R: tauri::Runtime>(
    window: &tauri::Window<R>,
    event: &tauri::WindowEvent,
) {
    if window.label() != "main" {
        return;
    }

    #[cfg(windows)]
    match event {
        tauri::WindowEvent::Resized(_) => {
            let minimized = window.is_minimized().unwrap_or(false);
            if minimized {
                if !IS_MINIMIZED.swap(true, Ordering::Relaxed) {
                    LOW_MEMORY_ACTIVE.store(true, Ordering::Relaxed);
                    for webview in window.webviews() {
                        set_webview_low_memory(&webview, true);
                    }
                    trim_process_working_set();
                }
            } else if IS_MINIMIZED.swap(false, Ordering::Relaxed) {
                LOW_MEMORY_ACTIVE.store(false, Ordering::Relaxed);
                for webview in window.webviews() {
                    restore_webview(&webview);
                }
            }
        }
        tauri::WindowEvent::Focused(false) => {
            if !IS_MINIMIZED.load(Ordering::Relaxed)
                && !LOW_MEMORY_ACTIVE.swap(true, Ordering::Relaxed)
            {
                for webview in window.webviews() {
                    set_webview_low_memory(&webview, false);
                }
                trim_process_working_set();
            }
        }
        tauri::WindowEvent::Focused(true) => {
            LOW_MEMORY_ACTIVE.store(false, Ordering::Relaxed);
            if !window.is_minimized().unwrap_or(false) {
                IS_MINIMIZED.store(false, Ordering::Relaxed);
            }
            for webview in window.webviews() {
                restore_webview(&webview);
            }
        }
        _ => {}
    }

    #[cfg(target_os = "macos")]
    if matches!(event, tauri::WindowEvent::Resized(_)) {
        let minimized = window.is_minimized().unwrap_or(false);
        if minimized {
            if !IS_MINIMIZED.swap(true, Ordering::Relaxed) {
                for webview in window.webviews() {
                    let _ = webview.hide();
                }
            }
        } else if IS_MINIMIZED.swap(false, Ordering::Relaxed) {
            for webview in window.webviews() {
                let _ = webview.show();
            }
        }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = event;
}

#[cfg(windows)]
fn set_webview_low_memory<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
    suspend: bool,
) {
    let _ = webview.with_webview(move |wv| {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, ICoreWebView2_3,
            ICoreWebView2_19,
        };
        use webview2_com::TrySuspendCompletedHandler;
        use windows_core::Interface;

        let controller = wv.controller();
        if suspend {
            unsafe {
                let _ = controller.SetIsVisible(false);
            }
        }
        if let Ok(core) = unsafe { controller.CoreWebView2() } {
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                unsafe {
                    let _ = wv19.SetMemoryUsageTargetLevel(
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
                    );
                }
            }
            if suspend && let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                let handler =
                    TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
                unsafe {
                    let _ = wv3.TrySuspend(&handler);
                }
            }
        }
    });
}

#[cfg(windows)]
fn restore_webview<R: tauri::Runtime>(webview: &tauri::Webview<R>) {
    let _ = webview.with_webview(|wv| {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL, ICoreWebView2_3,
            ICoreWebView2_19,
        };
        use windows_core::Interface;

        let controller = wv.controller();
        if let Ok(core) = unsafe { controller.CoreWebView2() } {
            if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                unsafe {
                    let _ = wv3.Resume();
                }
            }
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                unsafe {
                    let _ = wv19.SetMemoryUsageTargetLevel(
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
                    );
                }
            }
        }
        unsafe {
            let _ = controller.SetIsVisible(true);
        }
    });
}

#[cfg(windows)]
fn trim_process_working_set() {
    unsafe {
        let _ = windows::Win32::System::Threading::SetProcessWorkingSetSize(
            windows::Win32::System::Threading::GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
        );
    }
}
