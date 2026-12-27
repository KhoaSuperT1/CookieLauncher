use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use std::path::{Component, Path, PathBuf};

const MAX_DIR_NAME_LEN: usize = 64;
const SLUG_MAX_BASE_LEN: usize = 56;
pub(crate) const RESERVED_WINDOWS_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6",
    "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
    "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, Clone)]
pub struct BedrockPaths {
    root: PathBuf,
}

impl BedrockPaths {
    pub fn default_paths() -> Result<Self> {
        let base = dirs::data_dir().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(
                "Unable to resolve system application data directory".to_string(),
            )
        })?;
        Ok(Self::from_root(base.join("CookieLauncher").join("bedrock")))
    }

    pub fn from_root(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn db_path(&self) -> PathBuf {
        self.root.join("bedrock.db")
    }

    pub fn downloads_dir(&self) -> PathBuf {
        self.root.join("downloads")
    }

    pub fn versions_dir(&self) -> PathBuf {
        self.root.join("versions")
    }

    pub fn installations_dir(&self) -> PathBuf {
        self.root.join("installations")
    }

    pub fn db_backups_dir(&self) -> PathBuf {
        self.root.join("backups").join("db")
    }

    pub fn com_mojang_backups_dir(&self) -> PathBuf {
        self.root.join("backups").join("com-mojang")
    }

    pub async fn ensure_layout(&self) -> Result<()> {
        let dirs = [
            self.root.clone(),
            self.downloads_dir(),
            self.versions_dir(),
            self.installations_dir(),
            self.db_backups_dir(),
            self.com_mojang_backups_dir(),
        ];

        for dir in dirs {
            tokio::fs::create_dir_all(&dir).await.map_err(|err| {
                if is_io_locked_or_access_denied(&err) {
                    BedrockError::IoLocked(format!(
                        "Directory '{}' is locked: {err}",
                        dir.display()
                    ))
                } else {
                    BedrockError::InvalidPathOrTraversal(format!(
                        "Failed to create directory '{}': {err}",
                        dir.display()
                    ))
                }
            })?;
        }

        Ok(())
    }
}

pub fn validate_directory_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > MAX_DIR_NAME_LEN {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Directory name length must be between 1 and {MAX_DIR_NAME_LEN} bytes"
        )));
    }

    if name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.starts_with('.')
        || name.ends_with('.')
        || name.starts_with(' ')
        || name.ends_with(' ')
    {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Directory name '{name}' contains forbidden path characters or boundary dots/spaces"
        )));
    }

    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Directory name '{name}' may only contain ASCII letters, digits, '-' or '_'"
        )));
    }

    let upper = name.to_ascii_uppercase();
    if RESERVED_WINDOWS_NAMES.contains(&upper.as_str()) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Directory name '{name}' is a reserved Windows device name"
        )));
    }

    Ok(())
}

pub fn slugify_directory_name(raw: &str) -> String {
    let mut slug = String::with_capacity(raw.len().min(SLUG_MAX_BASE_LEN));
    let mut last_was_sep = false;

    for ch in raw.chars() {
        if slug.len() >= SLUG_MAX_BASE_LEN {
            break;
        }

        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_was_sep = false;
        } else if ch == '_' {
            slug.push('_');
            last_was_sep = false;
        } else if !last_was_sep && !slug.is_empty() {
            slug.push('-');
            last_was_sep = true;
        }
    }

    let trimmed = slug.trim_matches(['-', '_']).to_string();
    if trimmed.is_empty() {
        return "installation".to_string();
    }

    let upper = trimmed.to_ascii_uppercase();
    if RESERVED_WINDOWS_NAMES.contains(&upper.as_str()) {
        return format!("{trimmed}-dir");
    }

    trimmed
}

pub fn validate_no_parent_traversal(raw: &str) -> Result<()> {
    if raw.contains('\0') {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Path must not contain null bytes".to_string(),
        ));
    }

    if raw
        .split(['/', '\\'])
        .any(|segment| segment == "..")
        || Path::new(raw)
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Path '{raw}' must not contain parent directory traversal ('..')"
        )));
    }

    Ok(())
}

pub fn validate_custom_versions_dir(raw: &str) -> Result<()> {
    validate_custom_dir_path(raw, "Custom versions directory")
}

pub fn validate_custom_dir_path(raw: &str, label: &str) -> Result<()> {
    validate_no_parent_traversal(raw)?;

    if raw.starts_with("\\\\.\\") || raw.starts_with("\\\\?\\") {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "{label} '{raw}' must not use a Windows device namespace prefix"
        )));
    }

    let path = Path::new(raw);
    let is_windows_drive_abs = {
        let bytes = raw.as_bytes();
        bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/')
    };
    if !path.is_absolute() && !is_windows_drive_abs {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "{label} '{raw}' must be an absolute path"
        )));
    }

    for segment in raw.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment.len() == 2
            && segment.as_bytes()[0].is_ascii_alphabetic()
            && segment.as_bytes()[1] == b':'
        {
            continue;
        }
        if segment
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "{label} segment '{segment}' contains invalid characters"
            )));
        }
        if segment.ends_with('.') || segment.ends_with(' ') {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "{label} segment '{segment}' must not end with a dot or space"
            )));
        }
        let stem = segment.split('.').next().unwrap_or(segment);
        if RESERVED_WINDOWS_NAMES.contains(&stem.to_ascii_uppercase().as_str()) {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "{label} segment '{segment}' is a reserved Windows name"
            )));
        }
    }

    Ok(())
}

pub(crate) fn to_windows_long_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if !path.is_absolute() {
            return path.to_path_buf();
        }
        let raw = path.to_string_lossy();
        if raw.starts_with("\\\\?\\") || raw.starts_with("\\\\.\\") {
            return path.to_path_buf();
        }
        let normalized = normalize_windows_path_components(path);
        if normalized.encode_utf16().count() < 240 {
            return PathBuf::from(normalized);
        }
        if let Some(unc) = normalized.strip_prefix("\\\\") {
            PathBuf::from(format!("\\\\?\\UNC\\{unc}"))
        } else {
            PathBuf::from(format!("\\\\?\\{normalized}"))
        }
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

#[cfg(windows)]
fn normalize_windows_path_components(path: &Path) -> String {
    let mut out = String::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                out.push_str(&prefix.as_os_str().to_string_lossy().replace('/', "\\"));
            }
            Component::RootDir => {
                if !out.ends_with('\\') {
                    out.push('\\');
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.is_empty() && !out.ends_with('\\') {
                    out.push('\\');
                }
                out.push_str("..");
            }
            Component::Normal(segment) => {
                if !out.is_empty() && !out.ends_with('\\') {
                    out.push('\\');
                }
                out.push_str(&segment.to_string_lossy());
            }
        }
    }
    out
}
