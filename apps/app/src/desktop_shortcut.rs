use native_dialog::{DialogBuilder, MessageLevel};
use std::path::{Path, PathBuf};

const SHORTCUT_FILE_NAME: &str = "CookieLauncher.lnk";
const PROMPT_MARKER_NAME: &str = "desktop_shortcut_prompted";

fn prompt_marker_path(settings_dir: &Path) -> PathBuf {
    settings_dir.join(PROMPT_MARKER_NAME)
}

fn should_prompt(marker_path: &Path, shortcut_path: &Path) -> bool {
    !marker_path.exists() && !shortcut_path.exists()
}

fn resolve_desktop_dir() -> Option<PathBuf> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    };

    let ptr = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?
    };
    if ptr.is_null() {
        return None;
    }
    let converted = unsafe { ptr.to_string() };
    unsafe {
        CoTaskMemFree(Some(ptr.0.cast()));
    }
    let path_str = converted.ok()?;
    let trimmed = path_str.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

fn create_desktop_shortcut(
    target_exe: &Path,
    shortcut_path: &Path,
) -> std::io::Result<()> {
    let work_dir = target_exe
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    crate::api::shortcuts::create_windows_shortcut_on_sta_thread(
        shortcut_path.to_path_buf(),
        target_exe.to_path_buf(),
        work_dir,
        None,
        Some("CookieLauncher".to_string()),
    )
}

pub fn maybe_prompt_on_first_run(
    settings_dir: PathBuf,
    owner: Option<tauri::Window>,
) {
    let Some(desktop_dir) = resolve_desktop_dir() else {
        tracing::warn!("Could not resolve Windows Desktop directory");
        return;
    };

    let marker_path = prompt_marker_path(&settings_dir);
    let shortcut_path = desktop_dir.join(SHORTCUT_FILE_NAME);

    if !should_prompt(&marker_path, &shortcut_path) {
        return;
    }

    let mut confirm_dialog = DialogBuilder::message()
        .set_level(MessageLevel::Info)
        .set_title("CookieLauncher")
        .set_text(
            "Would you like to create a CookieLauncher shortcut icon on your Desktop?",
        );
    if let Some(window) = owner.as_ref() {
        confirm_dialog = confirm_dialog.set_owner(window);
    }
    let confirmed = confirm_dialog.confirm().show().unwrap_or(false);

    if let Err(err) = std::fs::create_dir_all(&settings_dir).and_then(|()| {
        std::fs::write(&marker_path, if confirmed { "yes" } else { "no" })
    }) {
        tracing::warn!("Failed to save desktop shortcut prompt flag: {err}");
    }

    if !confirmed {
        return;
    }

    match std::env::current_exe() {
        Ok(exe_path) => {
            if let Err(err) = create_desktop_shortcut(&exe_path, &shortcut_path)
            {
                tracing::warn!("Failed to create desktop shortcut: {err}");
                let mut alert_dialog = DialogBuilder::message()
                    .set_level(MessageLevel::Warning)
                    .set_title("CookieLauncher")
                    .set_text(format!(
                        "Could not create Desktop shortcut:\n{err}"
                    ));
                if let Some(window) = owner.as_ref() {
                    alert_dialog = alert_dialog.set_owner(window);
                }
                let _ = alert_dialog.alert().show();
            } else {
                tracing::info!(
                    "Created desktop shortcut at {}",
                    shortcut_path.display()
                );
            }
        }
        Err(err) => {
            tracing::warn!(
                "Failed to resolve current executable path for shortcut: {err}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_path_uses_settings_dir() {
        let dir = Path::new(r"C:\Example\CookieLauncher");
        assert_eq!(
            prompt_marker_path(dir),
            PathBuf::from(
                r"C:\Example\CookieLauncher\desktop_shortcut_prompted"
            )
        );
    }

    #[test]
    fn should_prompt_skips_when_marker_or_shortcut_exists() {
        let temp = tempfile::tempdir().unwrap();
        let marker = prompt_marker_path(temp.path());
        let shortcut = temp.path().join(SHORTCUT_FILE_NAME);

        assert!(should_prompt(&marker, &shortcut));

        std::fs::write(&marker, b"no").unwrap();
        assert!(!should_prompt(&marker, &shortcut));

        let temp2 = tempfile::tempdir().unwrap();
        let marker2 = prompt_marker_path(temp2.path());
        let shortcut2 = temp2.path().join(SHORTCUT_FILE_NAME);
        std::fs::write(&shortcut2, b"lnk").unwrap();
        assert!(!should_prompt(&marker2, &shortcut2));
    }

    #[test]
    fn resolve_desktop_dir_returns_some() {
        let dir = resolve_desktop_dir();
        assert!(dir.is_some());
        assert!(!dir.unwrap().as_os_str().is_empty());
    }

    #[test]
    fn create_desktop_shortcut_creates_lnk_file() {
        let temp = tempfile::tempdir().unwrap();
        let target_exe = temp.path().join("CookieLauncher.exe");
        std::fs::write(&target_exe, b"MZ").unwrap();
        let shortcut_path = temp.path().join(SHORTCUT_FILE_NAME);

        create_desktop_shortcut(&target_exe, &shortcut_path).unwrap();

        assert!(shortcut_path.exists());
        assert!(std::fs::metadata(&shortcut_path).unwrap().len() > 0);
    }
}
