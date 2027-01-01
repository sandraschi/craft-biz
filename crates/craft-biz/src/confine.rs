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
//!   `//server/share`, `\\?\UNC\...` case-insensitively), NT/device namespaces
//!   (`\\.\...`, `\??\...`, `\\?\GLOBALROOT\...`, `\\?\Volume{...}`, `\\?\PIPE\...`),
//!   drive-relative paths (`C:` and `C:foo`), alternate data streams (`:` in file
//!   name), reserved device names (`CON`, `NUL`, `PRN`, `AUX`, `COM1`..`COM9`,
//!   `LPT1`..`LPT9`, `CONIN$`, `CONOUT$`, `CLOCK$` with any extension or space
//!   before dot), trailing dots/spaces, and 8.3 short names (`PROGRA~1`).
//! - Post-canonicalize verification re-checks resolved paths so symlinks and
//!   junctions cannot escape allowed roots.
//! - Write mode additionally inspects `symlink_metadata` on the destination path
//!   itself (refusing symlinks and Windows reparse points) and canonicalizes any
//!   existing target file.
//! - [`Confinement::check_no_hidden`] additionally blocks hidden segments
//!   (`.env`, `.git`, `.ssh`, `.aws`, `AppData`) for auto-scoped folders.

use std::fs;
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
            let resolved = p
                .canonicalize()
                .map_err(|e| format!("--allow-path {}: {e}", p.display()))?;
            out.push(usable_root(p, resolved)?);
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
            let canon_parent = parent
                .canonicalize()
                .map_err(|e| format!("{}: {e}", parent.display()))?;
            let candidate = canon_parent.join(name);
            // Refuse overwriting a symlink or Windows junction/reparse point.
            if let Ok(meta) = fs::symlink_metadata(&candidate) {
                if is_symlink_or_reparse(&meta) {
                    return Err(format!(
                        "refused write through symlink/junction: {}",
                        plain(candidate).display()
                    ));
                }
                candidate
                    .canonicalize()
                    .map_err(|e| format!("{path}: {e}"))?
            } else {
                candidate
            }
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

/// A root has to pass the check every file in it goes through. A mapped network drive
/// resolves to a network path, so nothing in it could be opened.
fn usable_root(named: &Path, resolved: PathBuf) -> Result<PathBuf, String> {
    let resolved = plain(resolved);
    lexical_safety_check(&resolved.to_string_lossy())
        .map_err(|e| format!("--allow-path {}: {e}", named.display()))?;
    Ok(resolved)
}

fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// Pre-syscall lexical safety checks protecting against Windows path smuggling.
pub fn lexical_safety_check(raw: &str) -> Result<(), String> {
    if raw.contains('\0') {
        return Err("path contains NUL byte".into());
    }
    let normalized = raw.replace('/', "\\");
    if normalized.starts_with(r"\\.\") || normalized.starts_with(r"\??\") {
        return Err(format!("refused Windows device/NT path: {raw}"));
    }
    // Reject ANY `\\?\` verbatim path unless it is strictly `\\?\<ASCII-letter>:\...`
    // (blocks `\\?\UNC\`, `\\?\unc\`, `\\?\GLOBALROOT\`, `\\?\Volume{...}`, `\\?\PIPE\`, etc.).
    let body = if let Some(rest) = normalized.strip_prefix(r"\\?\") {
        let rb = rest.as_bytes();
        let is_plain_drive = rb.len() >= 3
            && rb.first().is_some_and(u8::is_ascii_alphabetic)
            && rb.get(1) == Some(&b':')
            && rb.get(2) == Some(&b'\\');
        if !is_plain_drive {
            return Err(format!(
                "refused non-drive Windows verbatim/UNC/NT path: {raw}"
            ));
        }
        rest
    } else if normalized.starts_with(r"\\") {
        return Err(format!("refused network UNC path: {raw}"));
    } else {
        normalized.as_str()
    };

    // Reject drive-relative paths like `C:` or `C:foo` (colon at index 1 not followed by `\`).
    let bytes = body.as_bytes();
    let after_drive = if bytes.len() >= 2
        && bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
    {
        if bytes.get(2) != Some(&b'\\') {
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
    // Win32 strips trailing spaces from the stem before checking device names (`CON .txt` -> `CON`).
    let stem = seg.split('.').next().unwrap_or(seg).trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "CONIN$"
            | "CONOUT$"
            | "CLOCK$"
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
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        // TEMP can be an 8.3 short path (`C:\Users\RUNNER~1\...` on GitHub), which the
        // fence refuses on purpose, so work with the resolved long path.
        let root = plain(root.canonicalize().unwrap());
        assert!(Confinement(None)
            .check(r"C:\PROGRA~1\app.exe", false)
            .unwrap_err()
            .contains("8.3 short path"));
        let inside = root.join("a.txt");
        fs::write(&inside, "x").unwrap();
        let path = inside.display().to_string();

        assert!(Confinement(None).check(&path, false).is_ok());
        assert!(Confinement(Some(Vec::new()))
            .check(&path, false)
            .unwrap_err()
            .contains("--allow-path"));
        assert!(Confinement::roots_required(&[]).is_err());
        // A mapped network drive resolves to a network path, and every file in it is refused.
        // So is the drive, at the start and not at the first file.
        let share = PathBuf::from(r"\\?\UNC\server\share");
        let err = usable_root(Path::new(r"Z:\"), share).unwrap_err();
        assert!(err.contains("--allow-path Z:"), "{err}");
        assert_eq!(usable_root(&root, root.clone()).unwrap(), root);

        let c = Confinement::roots(std::slice::from_ref(&root)).unwrap();
        assert!(c.check(&path, false).is_ok());
        assert!(c
            .check(&root.join("new.csv").display().to_string(), true)
            .is_ok());

        // Hidden file fence when using check_no_hidden
        let dot = root.join(".env");
        fs::write(&dot, "SECRET=1").unwrap();
        assert!(c.check(&dot.display().to_string(), false).is_ok());
        assert!(c
            .check_no_hidden(&dot.display().to_string(), false)
            .is_err());

        // Pre-syscall Windows lexical safety checks (including C3 audit edge cases)
        for bad in [
            r"\\server\share\file.txt",
            "//server/share/file.txt",
            r"\\?\UNC\server\share\file.txt",
            r"\\?\unc\server\share\file.txt",
            "//?/unc/server/share/file.txt",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\Windows\win.ini",
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\a.txt",
            r"\\?\PIPE\namedpipe",
            r"\\.\PhysicalDrive0",
            r"\??\C:\Windows\win.ini",
            "C:",
            "C:relative.txt",
            r"C:\tmp\foo.txt:ads",
            r"C:\tmp\CON.txt",
            r"C:\tmp\CON .txt",
            r"C:\tmp\CONIN$",
            r"C:\tmp\CONOUT$",
            r"C:\tmp\nul",
            r"C:\PROGRA~1\app.exe",
            r"C:\tmp\trailing.",
        ] {
            assert!(
                lexical_safety_check(bad).is_err(),
                "expected refusal for {bad}"
            );
        }

        // Valid verbatim drive path passes
        assert!(lexical_safety_check(r"\\?\C:\Users\demo\file.txt").is_ok());
        assert_eq!(plain(PathBuf::from(r"\\?\D:\x")), PathBuf::from(r"D:\x"));
        assert_eq!(
            plain(PathBuf::from(r"\\?\UNC\srv\s")),
            PathBuf::from(r"\\?\UNC\srv\s")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
