use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use std::path::{Component, Path, PathBuf};

const ROOT_CONFIG_FILE_NAME: &str = "bedrock-root.json";
const MAX_DIR_NAME_LEN: usize = 64;
const SLUG_MAX_BASE_LEN: usize = 56;
pub(crate) const RESERVED_WINDOWS_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6",
    "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
    "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct BedrockRootConfig {
    custom_root_dir: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BedrockPaths {
    root: PathBuf,
}

impl BedrockPaths {
    pub fn default_root_config_path() -> Result<PathBuf> {
        let base = dirs::data_dir().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(
                "Unable to resolve system application data directory".to_string(),
            )
        })?;
        Ok(base.join("CookieLauncher").join(ROOT_CONFIG_FILE_NAME))
    }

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

pub fn read_custom_root_config(config_path: &Path) -> Result<Option<PathBuf>> {
    let long_config = to_windows_long_path(config_path);
    let meta = match std::fs::symlink_metadata(&long_config) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(if is_io_locked_or_access_denied(&err) {
                BedrockError::IoLocked(format!(
                    "Root config '{}' is locked: {err}",
                    config_path.display()
                ))
            } else {
                BedrockError::InvalidPathOrTraversal(format!(
                    "Failed to inspect root config '{}': {err}",
                    config_path.display()
                ))
            });
        }
    };

    if crate::installations::is_reparse_point_or_symlink(&meta) || !meta.is_file() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Root config '{}' must be a regular file",
            config_path.display()
        )));
    }

    let raw = std::fs::read(&long_config).map_err(|err| {
        if is_io_locked_or_access_denied(&err) {
            BedrockError::IoLocked(format!(
                "Root config '{}' is locked: {err}",
                config_path.display()
            ))
        } else {
            BedrockError::DbError(format!(
                "Failed to read root config '{}': {err}",
                config_path.display()
            ))
        }
    })?;

    let parsed: BedrockRootConfig = serde_json::from_slice(&raw).map_err(|err| {
        BedrockError::DbError(format!(
            "Failed to parse root config '{}': {err}",
            config_path.display()
        ))
    })?;

    let Some(custom_raw) = parsed.custom_root_dir else {
        return Ok(None);
    };
    let trimmed = custom_raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    validate_custom_dir_path(trimmed, "Custom data root directory")?;
    let candidate = PathBuf::from(trimmed);
    if candidate.parent().is_none() {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Custom data root directory must be a subfolder rather than a drive root".to_string(),
        ));
    }
    Ok(Some(candidate))
}

fn map_config_io_error(path: &Path, action: &str, err: std::io::Error) -> BedrockError {
    if is_io_locked_or_access_denied(&err) {
        BedrockError::IoLocked(format!(
            "Failed to {action} '{}': {err}",
            path.display()
        ))
    } else if err.kind() == std::io::ErrorKind::StorageFull || err.raw_os_error() == Some(112) {
        BedrockError::InsufficientDiskSpace(format!(
            "Insufficient disk space while attempting to {action} '{}': {err}",
            path.display()
        ))
    } else {
        BedrockError::InvalidPathOrTraversal(format!(
            "Failed to {action} '{}': {err}",
            path.display()
        ))
    }
}

pub fn write_custom_root_config(config_path: &Path, custom_root: Option<&Path>) -> Result<()> {
    use std::io::Write;

    let encoded_path = if let Some(root) = custom_root {
        let raw = root.to_string_lossy();
        let trimmed = raw.trim();
        validate_custom_dir_path(trimmed, "Custom data root directory")?;
        let candidate = Path::new(trimmed);
        if candidate.parent().is_none() {
            return Err(BedrockError::InvalidPathOrTraversal(
                "Custom data root directory must be a subfolder rather than a drive root"
                    .to_string(),
            ));
        }
        Some(trimmed.to_string())
    } else {
        None
    };

    let parent = config_path.parent().ok_or_else(|| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Root config '{}' must have a parent directory",
            config_path.display()
        ))
    })?;
    if let Some(existing_ancestor) = parent
        .ancestors()
        .find(|ancestor| std::fs::symlink_metadata(to_windows_long_path(ancestor)).is_ok())
    {
        let meta = std::fs::symlink_metadata(to_windows_long_path(existing_ancestor))
            .map_err(|err| map_config_io_error(existing_ancestor, "inspect root config directory", err))?;
        if crate::installations::is_reparse_point_or_symlink(&meta) || !meta.is_dir() {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Root config directory '{}' must be a regular directory",
                existing_ancestor.display()
            )));
        }
    }
    let long_parent = to_windows_long_path(parent);
    std::fs::create_dir_all(&long_parent)
        .map_err(|err| map_config_io_error(parent, "create root config directory", err))?;

    let parent_meta = std::fs::symlink_metadata(&long_parent)
        .map_err(|err| map_config_io_error(parent, "inspect root config directory", err))?;
    if crate::installations::is_reparse_point_or_symlink(&parent_meta) || !parent_meta.is_dir() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Root config directory '{}' must be a regular directory",
            parent.display()
        )));
    }

    let long_config = to_windows_long_path(config_path);
    match std::fs::symlink_metadata(&long_config) {
        Ok(meta) => {
            if crate::installations::is_reparse_point_or_symlink(&meta) || !meta.is_file() {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Root config '{}' must be a regular file",
                    config_path.display()
                )));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(map_config_io_error(config_path, "inspect root config", err));
        }
    }

    let payload = serde_json::to_vec_pretty(&BedrockRootConfig {
        custom_root_dir: encoded_path,
    })
    .map_err(|err| BedrockError::DbError(format!("Failed to serialize root config: {err}")))?;

    let tmp_path = parent.join(format!(".bedrock-root-{}.tmp", uuid::Uuid::new_v4()));
    let long_tmp = to_windows_long_path(&tmp_path);

    let write_res: Result<()> = (|| {
        let mut file = std::fs::File::create(&long_tmp)
            .map_err(|err| map_config_io_error(&tmp_path, "create temp root config", err))?;
        file.write_all(&payload)
            .map_err(|err| map_config_io_error(&tmp_path, "write temp root config", err))?;
        file.flush()
            .map_err(|err| map_config_io_error(&tmp_path, "flush temp root config", err))?;
        file.sync_all()
            .map_err(|err| map_config_io_error(&tmp_path, "sync temp root config", err))?;
        drop(file);

        replace_file_atomic(&long_tmp, &long_config)
            .map_err(|err| map_config_io_error(config_path, "replace root config", err))
    })();

    if write_res.is_err() {
        let _ = std::fs::remove_file(&long_tmp);
    }
    write_res
}

fn replace_file_atomic(tmp_path: &Path, dst_path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        use windows_core::PCWSTR;

        let src_wide: Vec<u16> = tmp_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_wide: Vec<u16> = dst_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MoveFileExW(
                PCWSTR::from_raw(src_wide.as_ptr()),
                PCWSTR::from_raw(dst_wide.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|err| {
            let hr = err.code().0 as u32;
            let code = if (hr & 0xFFFF_0000) == 0x8007_0000 {
                (hr & 0xFFFF) as i32
            } else {
                hr as i32
            };
            std::io::Error::from_raw_os_error(code)
        })
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(tmp_path, dst_path)
    }
}

pub fn resolve_effective_paths(
    default_root: PathBuf,
    config_path: Option<&Path>,
) -> Result<(BedrockPaths, bool)> {
    if let Some(cfg) = config_path
        && let Some(custom) = read_custom_root_config(cfg)?
    {
        if crate::versions::normalize_path_for_compare(&custom)
            == crate::versions::normalize_path_for_compare(&default_root)
        {
            return Ok((BedrockPaths::from_root(default_root), false));
        }
        return Ok((BedrockPaths::from_root(custom), true));
    }
    Ok((BedrockPaths::from_root(default_root), false))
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
