#[cfg(windows)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::Manager;

static IS_HIDDEN: AtomicBool = AtomicBool::new(false);

#[cfg(any(windows, target_os = "macos"))]
static IS_MINIMIZED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
static LOW_MEMORY_ACTIVE: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
static FOCUS_GENERATION: AtomicU64 = AtomicU64::new(0);

#[cfg(windows)]
static SUSPEND_GENERATION: AtomicU64 = AtomicU64::new(0);

fn is_window_inactive() -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    {
        IS_MINIMIZED.load(Ordering::Acquire)
            || IS_HIDDEN.load(Ordering::Acquire)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        IS_HIDDEN.load(Ordering::Acquire)
    }
}

pub fn is_hidden_to_tray() -> bool {
    IS_HIDDEN.load(Ordering::Acquire)
}

pub fn hide_window_to_tray<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    let Some(window) = app.get_window("main") else {
        return;
    };

    if crate::tray::has_tray(app) {
        if let Err(err) = window.hide() {
            tracing::warn!("Failed to hide main window to tray: {err}");
            let _ = window.minimize();
            return;
        }

        IS_HIDDEN.store(true, Ordering::Release);
        crate::tray::set_tray_visible(app, true);

        #[cfg(windows)]
        {
            FOCUS_GENERATION.fetch_add(1, Ordering::AcqRel);
            LOW_MEMORY_ACTIVE.store(true, Ordering::Release);
            let suspend_gen =
                SUSPEND_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
            for webview in window.webviews() {
                set_webview_low_memory(&webview, true, suspend_gen);
            }
        }

        #[cfg(target_os = "macos")]
        {
            for webview in window.webviews() {
                let _ = webview.hide();
            }
        }
    } else {
        let _ = window.minimize();
    }
}

pub fn restore_window_from_tray<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    let Some(window) = app.get_window("main") else {
        return;
    };

    IS_HIDDEN.store(false, Ordering::Release);
    #[cfg(any(windows, target_os = "macos"))]
    IS_MINIMIZED.store(false, Ordering::Release);
    crate::tray::set_tray_visible(app, false);

    #[cfg(windows)]
    {
        FOCUS_GENERATION.fetch_add(1, Ordering::AcqRel);
        SUSPEND_GENERATION.fetch_add(1, Ordering::AcqRel);
        LOW_MEMORY_ACTIVE.store(false, Ordering::Release);
        for webview in window.webviews() {
            restore_webview(&webview);
        }
    }

    #[cfg(target_os = "macos")]
    {
        for webview in window.webviews() {
            let _ = webview.show();
        }
    }

    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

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
                    let suspend_gen =
                        SUSPEND_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
                    for webview in window.webviews() {
                        set_webview_low_memory(&webview, true, suspend_gen);
                    }
                }
            } else if IS_MINIMIZED.swap(false, Ordering::AcqRel)
                && !IS_HIDDEN.load(Ordering::Acquire)
            {
                FOCUS_GENERATION.fetch_add(1, Ordering::AcqRel);
                SUSPEND_GENERATION.fetch_add(1, Ordering::AcqRel);
                LOW_MEMORY_ACTIVE.store(false, Ordering::Release);
                for webview in window.webviews() {
                    restore_webview(&webview);
                }
            }
        }
        tauri::WindowEvent::Focused(false) if !is_window_inactive() => {
            let generation =
                FOCUS_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
            let window_handle = window.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                if FOCUS_GENERATION.load(Ordering::Acquire) == generation
                    && !is_window_inactive()
                    && !LOW_MEMORY_ACTIVE.swap(true, Ordering::AcqRel)
                {
                    for webview in window_handle.webviews() {
                        set_webview_low_memory(&webview, false, 0);
                    }
                }
            });
        }
        tauri::WindowEvent::Focused(true) => {
            FOCUS_GENERATION.fetch_add(1, Ordering::AcqRel);
            let is_visible = window.is_visible().unwrap_or(false);
            let was_hidden = if is_visible {
                IS_HIDDEN.swap(false, Ordering::AcqRel)
            } else {
                false
            };
            let was_minimized = if !window.is_minimized().unwrap_or(false) {
                IS_MINIMIZED.swap(false, Ordering::AcqRel)
            } else {
                false
            };
            let was_low_memory = if is_visible {
                LOW_MEMORY_ACTIVE.swap(false, Ordering::AcqRel)
            } else {
                false
            };
            if was_hidden {
                crate::tray::set_tray_visible(window.app_handle(), false);
            }
            if was_low_memory || was_minimized || was_hidden {
                SUSPEND_GENERATION.fetch_add(1, Ordering::AcqRel);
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
        } else if IS_MINIMIZED.swap(false, Ordering::Relaxed)
            && !IS_HIDDEN.load(Ordering::Acquire)
        {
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
    suspend_gen: u64,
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
            let mut browser_pid_raw = 0u32;
            let browser_pid =
                unsafe { core.BrowserProcessId(&raw mut browser_pid_raw) }
                    .ok()
                    .and_then(|()| (browser_pid_raw != 0).then_some(browser_pid_raw));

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
                        if !is_window_inactive()
                            || SUSPEND_GENERATION.load(Ordering::Acquire)
                                != suspend_gen
                        {
                            unsafe {
                                let _ = wv3_cb.Resume();
                                let _ = controller.SetIsVisible(true);
                            }
                        } else {
                            tauri::async_runtime::spawn_blocking(move || {
                                if is_window_inactive()
                                    && SUSPEND_GENERATION
                                        .load(Ordering::Acquire)
                                        == suspend_gen
                                {
                                    trim_process_tree_working_sets(browser_pid);
                                }
                            });
                            tauri::async_runtime::spawn(async move {
                                tokio::time::sleep(
                                    std::time::Duration::from_secs(4),
                                )
                                .await;
                                if is_window_inactive()
                                    && SUSPEND_GENERATION
                                        .load(Ordering::Acquire)
                                        == suspend_gen
                                {
                                    let _ = tauri::async_runtime::spawn_blocking(
                                        move || {
                                            if is_window_inactive()
                                                && SUSPEND_GENERATION
                                                    .load(Ordering::Acquire)
                                                    == suspend_gen
                                            {
                                                trim_process_tree_working_sets(
                                                    browser_pid,
                                                );
                                            }
                                        },
                                    )
                                    .await;
                                }
                            });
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

#[cfg(any(windows, test))]
fn collect_descendant_pids(
    roots: &[u32],
    processes: &[(u32, u32)],
) -> Vec<u32> {
    use std::collections::{HashMap, HashSet, VecDeque};

    let mut children_by_parent: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(pid, ppid) in processes {
        if pid != 0 && ppid != 0 && pid != ppid {
            children_by_parent.entry(ppid).or_default().push(pid);
        }
    }

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    let mut ordered = Vec::new();

    for &root in roots {
        if root != 0 && visited.insert(root) {
            queue.push_back(root);
            ordered.push(root);
        }
    }

    while let Some(parent) = queue.pop_front() {
        if let Some(children) = children_by_parent.get(&parent) {
            for &child in children {
                if visited.insert(child) {
                    queue.push_back(child);
                    ordered.push(child);
                }
            }
        }
    }

    ordered
}

#[cfg(windows)]
fn trim_process_tree_working_sets(webview_browser_pid: Option<u32>) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW,
        Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SET_QUOTA, SetProcessWorkingSetSize,
    };

    unsafe {
        let _ = SetProcessWorkingSetSize(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
        );
    }

    let current_pid = std::process::id();
    let mut roots = vec![current_pid];
    if let Some(pid) = webview_browser_pid
        && pid != 0
    {
        roots.push(pid);
    }

    let mut pairs = Vec::new();
    if let Ok(snapshot) =
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        && !snapshot.is_invalid()
    {
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if unsafe { Process32FirstW(snapshot, &raw mut entry) }.is_ok() {
            loop {
                pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
                if unsafe { Process32NextW(snapshot, &raw mut entry) }.is_err() {
                    break;
                }
            }
        }
        unsafe {
            let _ = CloseHandle(snapshot);
        }
    }

    for pid in collect_descendant_pids(&roots, &pairs) {
        if pid == current_pid {
            continue;
        }
        if let Ok(handle) = unsafe {
            OpenProcess(
                PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
        } {
            unsafe {
                let _ =
                    SetProcessWorkingSetSize(handle, usize::MAX, usize::MAX);
                let _ = CloseHandle(handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::collect_descendant_pids;

    #[test]
    fn collects_multi_level_tree_from_multiple_roots() {
        let processes = vec![
            (100, 1),
            (200, 100),
            (201, 100),
            (300, 200),
            (500, 1),
            (501, 500),
            (502, 501),
            (999, 888),
        ];
        let result = collect_descendant_pids(&[100, 500], &processes);
        assert_eq!(result, vec![100, 500, 200, 201, 501, 300, 502]);
    }

    #[test]
    fn deduplicates_cycles_and_ignores_zero_pids() {
        let processes =
            vec![(0, 10), (10, 0), (10, 10), (20, 10), (30, 20), (10, 30)];
        let result = collect_descendant_pids(&[0, 10, 10], &processes);
        assert_eq!(result, vec![10, 20, 30]);
    }
}
