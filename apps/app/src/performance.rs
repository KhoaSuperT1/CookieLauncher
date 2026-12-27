#[cfg(any(windows, target_os = "macos"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::atomic::AtomicU64;

#[cfg(any(windows, target_os = "macos"))]
static IS_MINIMIZED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
static LOW_MEMORY_ACTIVE: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
static FOCUS_GENERATION: AtomicU64 = AtomicU64::new(0);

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
                if !IS_MINIMIZED.swap(true, Ordering::AcqRel) {
                    FOCUS_GENERATION.fetch_add(1, Ordering::AcqRel);
                    LOW_MEMORY_ACTIVE.store(true, Ordering::Release);
                    for webview in window.webviews() {
                        set_webview_low_memory(&webview, true);
                    }
                }
            } else if IS_MINIMIZED.swap(false, Ordering::AcqRel) {
                FOCUS_GENERATION.fetch_add(1, Ordering::AcqRel);
                LOW_MEMORY_ACTIVE.store(false, Ordering::Release);
                for webview in window.webviews() {
                    restore_webview(&webview);
                }
            }
        }
        tauri::WindowEvent::Focused(false)
            if !IS_MINIMIZED.load(Ordering::Acquire) =>
        {
            let generation =
                FOCUS_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
            let window_handle = window.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                if FOCUS_GENERATION.load(Ordering::Acquire) == generation
                    && !IS_MINIMIZED.load(Ordering::Acquire)
                    && !LOW_MEMORY_ACTIVE.swap(true, Ordering::AcqRel)
                {
                    for webview in window_handle.webviews() {
                        set_webview_low_memory(&webview, false);
                    }
                }
            });
        }
        tauri::WindowEvent::Focused(true) => {
            FOCUS_GENERATION.fetch_add(1, Ordering::AcqRel);
            let was_low_memory =
                LOW_MEMORY_ACTIVE.swap(false, Ordering::AcqRel);
            let was_minimized = if !window.is_minimized().unwrap_or(false) {
                IS_MINIMIZED.swap(false, Ordering::AcqRel)
            } else {
                false
            };
            if was_low_memory || was_minimized {
                for webview in window.webviews() {
                    restore_webview(&webview);
                }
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
                let wv3_cb = wv3.clone();
                let handler = TrySuspendCompletedHandler::create(Box::new(
                    move |_, _| {
                        if !IS_MINIMIZED.load(Ordering::Acquire) {
                            unsafe {
                                let _ = wv3_cb.Resume();
                                let _ = controller.SetIsVisible(true);
                            }
                        } else {
                            trim_process_working_set();
                        }
                        Ok(())
                    },
                ));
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
