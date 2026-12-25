use native_dialog::{DialogBuilder, MessageLevel};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SHORTCUT_FILE_NAME: &str = "CookieLauncher.lnk";
const PROMPT_MARKER_NAME: &str = "desktop_shortcut_prompted";

fn prompt_marker_path(settings_dir: &Path) -> PathBuf {
    settings_dir.join(PROMPT_MARKER_NAME)
}

fn should_prompt(marker_path: &Path, shortcut_path: &Path) -> bool {
    !marker_path.exists() && !shortcut_path.exists()
}

fn resolve_desktop_dir() -> Option<PathBuf> {
    let output = Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Environment]::GetFolderPath('Desktop')",
        ])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let raw = String::from_utf8(output.stdout).ok()?;
    let trimmed = raw.trim();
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
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let script = "\
$ws = New-Object -ComObject WScript.Shell; \
$sc = $ws.CreateShortcut($env:COOKIE_SHORTCUT_PATH); \
$sc.TargetPath = $env:COOKIE_TARGET_PATH; \
$sc.WorkingDirectory = $env:COOKIE_WORK_DIR; \
$sc.IconLocation = ($env:COOKIE_TARGET_PATH + ',0'); \
$sc.Description = 'CookieLauncher'; \
$sc.Save()";

    let status = Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("COOKIE_SHORTCUT_PATH", shortcut_path)
        .env("COOKIE_TARGET_PATH", target_exe)
        .env("COOKIE_WORK_DIR", work_dir)
        .status()?;

    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "powershell shortcut command exited with status {status}"
        )))
    }
}

pub fn maybe_prompt_on_first_run(settings_dir: PathBuf) {
    let Some(desktop_dir) = resolve_desktop_dir() else {
        tracing::warn!("Could not resolve Windows Desktop directory");
        return;
    };

    let marker_path = prompt_marker_path(&settings_dir);
    let shortcut_path = desktop_dir.join(SHORTCUT_FILE_NAME);

    if !should_prompt(&marker_path, &shortcut_path) {
        return;
    }

    let confirmed = DialogBuilder::message()
        .set_level(MessageLevel::Info)
        .set_title("CookieLauncher")
        .set_text(
            "Would you like to create a CookieLauncher shortcut icon on your Desktop?",
        )
        .confirm()
        .show()
        .unwrap_or(false);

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
                let _ = DialogBuilder::message()
                    .set_level(MessageLevel::Warning)
                    .set_title("CookieLauncher")
                    .set_text(format!(
                        "Could not create Desktop shortcut:\n{err}"
                    ))
                    .alert()
                    .show();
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
}
