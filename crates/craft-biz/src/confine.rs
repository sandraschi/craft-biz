//! Hardened file-system confinement for craft apps (`--allow-path`).
//!
//! Kept as a tuple struct `Confinement(pub Option<Vec<PathBuf>>)` for 100%
//! backwards compatibility across all back-office craft repos:
//! - `Confinement(None)` = unrestricted (interactive CLI).
//! - `Confinement(Some(empty))` = no file access (MCP without `--allow-path`).
//! - `Confinement(Some(roots))` = only paths canonicalizing under one of `roots`.
//!
//! Security model (aligned with SolidCraft & `craft-mcp::roots`):
//! - Pre-syscall lexical checks on Windows refuse UNC paths (`\\server\share`,
//!   `//server/share`, `\\?\UNC\...`), device/NT paths (`\\.\...`, `\??\...`),
//!   drive-relative paths (`C:foo`), alternate data streams (`:` in file name),
//!   reserved device names (`CON`, `NUL`, `PRN`, `AUX`, `COM1`..`COM9`,
//!   `LPT1`..`LPT9` with any extension), trailing dots/spaces, and 8.3 short
//!   names (`PROGRA~1`) before touching the filesystem.
//! - Post-canonicalize verification re-checks resolved paths so symlinks and
//!   junctions cannot escape allowed roots.
//! - [`Confinement::check_no_hidden`] additionally blocks hidden segments
//!   (`.env`, `.git`, `.ssh`, `.aws`, `AppData`) for auto-scoped folders.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct Confinement(pub Option<Vec<PathBuf>>);

impl Confinement {
    /// Unrestricted interactive CLI mode.
    pub fn unrestricted() -> Self {
        Self(None)
    }

    /// Locked-down default when MCP runs without any `--allow-path`.
    pub fn disabled() -> Self {
        Self(Some(Vec::new()))
    }

    /// Allow paths canonicalizing under any of `paths` (every root must exist).
    pub fn roots(paths: &[PathBuf]) -> Result<Confinement, String> {
        let mut out = Vec::new();
        for p in paths {
            let text = p.to_string_lossy();
            lexical_safety_check(&text)?;
            out.push(plain(
                p.canonicalize()
                    .map_err(|e| format!("--allow-path {}: {e}", p.display()))?,
            ));
        }
        Ok(Confinement(Some(out)))
    }

    /// Like [`Confinement::roots`], but refuses to succeed if `paths` is empty
    /// (`--require-allow-path` in scripts and CI).
    pub fn roots_required(paths: &[PathBuf]) -> Result<Confinement, String> {
        if paths.is_empty() {
            return Err("--require-allow-path set, but no usable --allow-path was provided".into());
        }
        Self::roots(paths)
    }

    /// Resolve `path` for reading (must exist) or writing (parent must exist),
    /// refusing unsafe Windows paths and anything outside the allowed roots.
    pub fn check(&self, path: &str, write: bool) -> Result<PathBuf, String> {
        self.check_inner(path, write, false)
    }

    /// Like [`Confinement::check`], also refusing hidden segments (`.env`,
    /// `.git`, `AppData`) relative to the matched root.
    pub fn check_no_hidden(&self, path: &str, write: bool) -> Result<PathBuf, String> {
        self.check_inner(path, write, true)
    }

    fn check_inner(&self, path: &str, write: bool, deny_hidden: bool) -> Result<PathBuf, String> {
        if path.trim().is_empty() || path.len() > 1024 {
            return Err("path empty or too long".into());
        }
        lexical_safety_check(path)?;
        let p = Path::new(path);
        let resolved = if write {
            let name = p.file_name().ok_or("path has no file name")?;
            let parent = match p.parent() {
                Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
                _ => PathBuf::from("."),
            };
            parent
                .canonicalize()
                .map_err(|e| format!("{}: {e}", parent.display()))?
                .join(name)
        } else {
            p.canonicalize().map_err(|e| format!("{path}: {e}"))?
        };
        let resolved = plain(resolved);
        // Re-check resolved target (stops links/junctions pointing to UNC or device paths).
        lexical_safety_check(&resolved.to_string_lossy())?;

        match &self.0 {
            None => Ok(resolved),
            Some(roots) if roots.is_empty() => {
                Err("file access disabled: start the MCP server with --allow-path <DIR>".into())
            }
            Some(roots) => {
                let matched_root = roots.iter().find(|r| resolved.starts_with(r));
                let Some(root) = matched_root else {
                    return Err(format!(
                        "{} is outside the allowed paths",
                        resolved.display()
                    ));
                };
                if deny_hidden {
                    if let Ok(rel) = resolved.strip_prefix(root) {
                        for comp in rel.components() {
                            if let Component::Normal(seg) = comp {
                                let s = seg.to_string_lossy();
                                if s.starts_with('.') || s.eq_ignore_ascii_case("AppData") {
                                    return Err(format!(
                                        "hidden path segment `{s}` is not allowed"
                                    ));
                                }
                            }
                        }
                    }
                }
                Ok(resolved)
            }
        }
    }
}

/// Pre-syscall lexical safety checks protecting against Windows path smuggling.
pub fn lexical_safety_check(raw: &str) -> Result<(), String> {
    if raw.contains('\0') {
        return Err("path contains NUL byte".into());
    }
    let normalized = raw.replace('/', "\\");
    if normalized.starts_with(r"\\.\")
        || normalized.starts_with(r"\??\")
        || normalized.starts_with(r"\\?\UNC\")
    {
        return Err(format!("refused Windows device/NT/UNC path: {raw}"));
    }
    if normalized.starts_with(r"\\") && !normalized.starts_with(r"\\?\") {
        return Err(format!("refused network UNC path: {raw}"));
    }
    // Strip optional verbatim drive prefix (`\\?\C:\...`) before inspecting components.
    let body = normalized.strip_prefix(r"\\?\").unwrap_or(&normalized);
    // Reject drive-relative paths like `C:foo` (colon at index 1 not followed by separator).
    let bytes = body.as_bytes();
    let after_drive = if bytes.len() >= 2
        && bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
    {
        if bytes.get(2).is_some_and(|&b| b != b'\\') {
            return Err(format!("refused drive-relative path: {raw}"));
        }
        body.get(2..).unwrap_or("")
    } else {
        body
    };

    for seg in after_drive.split('\\').filter(|s| !s.is_empty()) {
        if seg == "." || seg == ".." {
            continue;
        }
        if seg.contains(':') {
            return Err(format!("refused alternate data stream in path: {raw}"));
        }
        if seg.ends_with('.') || seg.ends_with(' ') {
            return Err(format!("refused trailing dot/space path segment: {seg}"));
        }
        if is_windows_reserved_device(seg) {
            return Err(format!("refused Windows reserved device name: {seg}"));
        }
        if looks_like_8_3_short_name(seg) {
            return Err(format!("refused Windows 8.3 short path name: {seg}"));
        }
    }
    Ok(())
}

fn is_windows_reserved_device(seg: &str) -> bool {
    let stem = seg.split('.').next().unwrap_or(seg);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn looks_like_8_3_short_name(seg: &str) -> bool {
    let stem = seg.split('.').next().unwrap_or(seg);
    let Some((prefix, suffix)) = stem.rsplit_once('~') else {
        return false;
    };
    !prefix.is_empty()
        && !suffix.is_empty()
        && suffix.len() <= 4
        && suffix.bytes().all(|b| b.is_ascii_digit())
        && stem.len() <= 8
}

/// Drop the Windows verbatim prefix that `canonicalize` adds (`\\?\D:\x` -> `D:\x`)
/// so paths shown to users and agents look normal. UNC verbatim paths are kept.
pub fn plain(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn confinement_modes_and_windows_fences() {
        let root = std::env::temp_dir().join(format!("craft-biz-confine-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let inside = root.join("a.txt");
        std::fs::write(&inside, "x").unwrap();
        let path = inside.display().to_string();

        // Tuple constructors stay 100% compatible
        assert!(Confinement(None).check(&path, false).is_ok());
        assert!(Confinement(Some(Vec::new()))
            .check(&path, false)
            .unwrap_err()
            .contains("--allow-path"));
        assert!(Confinement::roots_required(&[]).is_err());

        let c = Confinement::roots(std::slice::from_ref(&root)).unwrap();
        assert!(c.check(&path, false).is_ok());
        assert!(c
            .check(&root.join("new.csv").display().to_string(), true)
            .is_ok());

        // Hidden file fence when using check_no_hidden
        let dot = root.join(".env");
        std::fs::write(&dot, "SECRET=1").unwrap();
        assert!(c.check(&dot.display().to_string(), false).is_ok());
        assert!(c
            .check_no_hidden(&dot.display().to_string(), false)
            .is_err());

        // Pre-syscall Windows lexical safety checks
        for bad in [
            r"\\server\share\file.txt",
            "//server/share/file.txt",
            r"\\.\PhysicalDrive0",
            r"\??\C:\Windows\win.ini",
            "C:relative.txt",
            r"C:\tmp\foo.txt:ads",
            r"C:\tmp\CON.txt",
            r"C:\tmp\nul",
            r"C:\PROGRA~1\app.exe",
            r"C:\tmp\trailing.",
        ] {
            assert!(
                lexical_safety_check(bad).is_err(),
                "expected refusal for {bad}"
            );
        }

        assert_eq!(plain(PathBuf::from(r"\\?\D:\x")), PathBuf::from(r"D:\x"));
        assert_eq!(
            plain(PathBuf::from(r"\\?\UNC\srv\s")),
            PathBuf::from(r"\\?\UNC\srv\s")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
