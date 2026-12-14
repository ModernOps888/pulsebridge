use std::path::{Path, PathBuf};
use crate::state::SharedState;

/// Normalizes a canonicalized path by stripping the Windows `\\?\` verbatim prefix
/// for standard drive-letter paths so comparisons and child-process arguments work cleanly.
pub fn normalize_canonical_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

pub fn canonicalize_normalized(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path)
        .ok()
        .map(normalize_canonical_path)
}

/// Resolves the default workspace root dynamically from `PULSEBRIDGE_DIR` or `current_dir()`.
/// Never hardcodes a user-specific drive path like `C:\PulseBridge`.
pub fn default_workspace_root() -> PathBuf {
    if let Ok(dir) = std::env::var("PULSEBRIDGE_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            let p = Path::new(trimmed);
            if p.exists() && p.is_dir() {
                if let Some(canon) = canonicalize_normalized(p) {
                    if canon.parent().is_some() {
                        return canon;
                    }
                }
            }
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        let is_server_subdir = cwd
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case("pulsebridge-server"))
            .unwrap_or(false);
        if is_server_subdir {
            if let Some(parent) = cwd.parent() {
                if parent.join("pulsebridge-server").join("Cargo.toml").exists() {
                    if let Some(canon) = canonicalize_normalized(parent) {
                        return canon;
                    }
                }
            }
        }
        if let Some(canon) = canonicalize_normalized(&cwd) {
            if canon.parent().is_some() {
                return canon;
            }
        }
        return cwd;
    }

    PathBuf::from(".")
}

fn push_unique_dir(roots: &mut Vec<PathBuf>, candidate: &Path) {
    if let Some(canon) = canonicalize_normalized(candidate) {
        if canon.is_dir() && canon.parent().is_some() && !roots.iter().any(|r| r == &canon) {
            roots.push(canon);
        }
    }
}

/// Returns canonicalized workspace roots configured via `PULSEBRIDGE_WORKSPACE_ROOTS`
/// plus the server's default workspace root.
pub fn configured_workspace_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let default_root = default_workspace_root();
    push_unique_dir(&mut roots, &default_root);

    if let Ok(raw) = std::env::var("PULSEBRIDGE_WORKSPACE_ROOTS") {
        for entry in std::env::split_paths(&raw) {
            if entry.as_os_str().is_empty() {
                continue;
            }
            if entry.exists() && entry.is_dir() {
                push_unique_dir(&mut roots, &entry);
            } else if let Some(s) = entry.to_str() {
                if s.contains(',') {
                    for part in s.split(',') {
                        let trimmed = part.trim();
                        if !trimmed.is_empty() {
                            push_unique_dir(&mut roots, Path::new(trimmed));
                        }
                    }
                }
            }
        }
    }

    roots
}

/// Returns all canonicalized approved workspace roots (configured roots + IDE-discovered project paths).
pub fn approved_workspace_roots(state: Option<&SharedState>) -> Vec<PathBuf> {
    let mut roots = configured_workspace_roots();
    if let Some(st) = state {
        for proj in st.get_project_chats_filtered(Some(3650)) {
            if let Some(ref path_str) = proj.project_path {
                push_unique_dir(&mut roots, Path::new(path_str));
            }
        }
    }
    roots
}

/// Validates that `target` exists, is a directory (not a drive root), and resolves inside
/// at least one canonicalized approved workspace root.
pub fn is_path_within_approved_roots(target: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let canon = canonicalize_normalized(target)?;
    if !canon.is_dir() || canon.parent().is_none() {
        return None;
    }
    if roots.iter().any(|root| canon.starts_with(root)) {
        Some(canon)
    } else {
        None
    }
}

/// Validates conversation ID against `^[a-zA-Z0-9_-]{1,128}$`.
pub fn is_valid_conv_id(conv_id: &str) -> bool {
    !conv_id.is_empty()
        && conv_id.len() <= 128
        && conv_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_conv_id_validation() {
        assert!(is_valid_conv_id("abc-123_XYZ"));
        assert!(is_valid_conv_id("project-pulsebridge"));
        assert!(!is_valid_conv_id(""));
        assert!(!is_valid_conv_id("../secret"));
        assert!(!is_valid_conv_id("..\\secret"));
        assert!(!is_valid_conv_id("a/b"));
        assert!(!is_valid_conv_id("a.b"));
        assert!(!is_valid_conv_id(&"a".repeat(129)));
    }

    #[test]
    fn test_sandbox_rejects_outside_roots() {
        let temp = canonicalize_normalized(&std::env::temp_dir()).unwrap();
        let allowed_sub = temp.join("pb_sandbox_test_root");
        let _ = std::fs::create_dir_all(&allowed_sub);
        let child = allowed_sub.join("child");
        let _ = std::fs::create_dir_all(&child);

        let roots = vec![allowed_sub.clone()];
        assert!(is_path_within_approved_roots(&allowed_sub, &roots).is_some());
        assert!(is_path_within_approved_roots(&child, &roots).is_some());
        assert!(is_path_within_approved_roots(&temp, &roots).is_none());
        assert!(is_path_within_approved_roots(&child.join("..").join(".."), &roots).is_none());

        let _ = std::fs::remove_dir_all(&allowed_sub);
    }
}
