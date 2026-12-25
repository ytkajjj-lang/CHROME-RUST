//! Explicit folder-opening boundary. Does not launch anything; never returns
//! a download file or shell command. A network page controls only file bytes
//! and the safe suggested name, not a local program/Explorer argument.
use super::paths::safe_filename;
use std::{
    ffi::OsStr,
    fs::{self, Metadata},
    io,
    path::{Component, Path, PathBuf},
};

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Download folder is not a verified local reservation",
    )
}

/// Filename-only warning, not a malware verdict or an allow-to-execute decision.
/// Saving any safe name (including the project's own installer) remains allowed.
pub fn potentially_executable(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return true;
    };
    if name
        .chars()
        .any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return true;
    }
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "msi"
            | "msp"
            | "msix"
            | "appx"
            | "appxbundle"
            | "msixbundle"
            | "com"
            | "scr"
            | "cpl"
            | "dll"
            | "bat"
            | "cmd"
            | "ps1"
            | "psm1"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "hta"
            | "lnk"
            | "url"
            | "scf"
            | "reg"
            | "pif"
            | "jar"
            | "application"
            | "gadget"
    )
}

fn normal_component(name: &OsStr) -> bool {
    // Do not accept components that Windows may trim/normalize into a different
    // path. Non-Unicode/unpaired strings are refused at this optional shell boundary.
    name.to_str().is_some_and(|s| {
        !s.is_empty() && !s.ends_with([' ', '.']) && !s.chars().any(char::is_control)
    })
}

#[cfg(windows)]
pub(super) fn local_path(path: &Path, canonical: bool) -> io::Result<PathBuf> {
    use std::path::Prefix;
    let mut parts = path.components();
    let drive = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) => letter,
            // std::fs::canonicalize emits this ordinary drive in extended form;
            // never accept verbatim/device syntax from selected/configured input.
            Prefix::VerbatimDisk(letter) if canonical => letter,
            _ => return Err(denied()),
        },
        _ => return Err(denied()),
    };
    if parts.next() != Some(Component::RootDir) {
        return Err(denied());
    }
    let mut result = PathBuf::from(format!("{}:\\", char::from(drive.to_ascii_uppercase())));
    for component in parts {
        match component {
            Component::Normal(name) if normal_component(name) => result.push(name),
            _ => return Err(denied()),
        }
    }
    Ok(result)
}

#[cfg(not(windows))]
pub(super) fn local_path(path: &Path, _canonical: bool) -> io::Result<PathBuf> {
    // Portable tests use host-local POSIX paths only. Windows-style UNC/device/
    // drive-relative strings are never treated as accepted local fixture paths.
    if path
        .to_str()
        .is_none_or(|value| value.starts_with("//") || value.contains('\\'))
    {
        return Err(denied());
    }
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(denied());
    }
    let mut result = PathBuf::from("/");
    for component in parts {
        match component {
            Component::Normal(name) if normal_component(name) => result.push(name),
            _ => return Err(denied()),
        }
    }
    Ok(result)
}

#[cfg(windows)]
fn local_drive(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::PCWSTR;
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return false;
    };
    let std::path::Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if parts.next() != Some(Component::RootDir) {
        return false;
    }
    let root = format!("{}:\\", char::from(letter.to_ascii_uppercase()));
    let wide: Vec<u16> = OsStr::new(&root).encode_wide().chain([0]).collect();
    // SAFETY: NUL-terminated validated drive root. GetDriveTypeW does not open
    // any item, run a program, or follow a configured Explorer argument.
    let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
    // Documented DRIVE_REMOVABLE=2, DRIVE_FIXED=3. Reject mapped network drives,
    // unknown/no-root/DVD/RAM-disk types rather than misclassifying them as local.
    allowed_drive_type(kind)
}
#[cfg(any(windows, test))]
pub(super) fn allowed_drive_type(kind: u32) -> bool {
    matches!(kind, 2 | 3)
}
#[cfg(not(windows))]
fn local_drive(_path: &Path) -> bool {
    true
}

fn non_reparse(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        } // FILE_ATTRIBUTE_REPARSE_POINT
    }
    true
}
fn regular_file(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_file() && non_reparse(&meta) {
        Ok(())
    } else {
        Err(denied())
    }
}
fn directory_chain(path: &Path) -> io::Result<()> {
    // Check parent components before children: do not traverse a junction from a
    // selected parent and then inspect a file on the other side.
    let ancestors: Vec<_> = path.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        // Windows Path::ancestors may include bare drive prefix; our root is
        // absolute and already verified, only rooted ancestors are traversed.
        if !ancestor.is_absolute() {
            continue;
        }
        let meta = fs::symlink_metadata(ancestor)?;
        if !meta.is_dir() || !non_reparse(&meta) {
            return Err(denied());
        }
    }
    Ok(())
}
fn reservation_name(directory: &Path, id: u64) -> bool {
    let prefix = format!("chrome-{}-{id}-", std::process::id());
    directory
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(|name| name.strip_prefix(&prefix))
        .is_some_and(|tail| {
            tail.parse::<u32>()
                .is_ok_and(|attempt| attempt < 1000 && attempt.to_string() == tail)
        })
}

/// Validation is intentionally performed on the user's explicit Folder click.
/// Only an exact completed file in its own reservation can return its containing
/// folder. Caller must use the folder as a data argument to the fixed OS Explorer,
/// never compose a shell command or pass the file itself.
pub fn completed_owned_folder(
    root: &Path,
    id: u64,
    selected: &Path,
    actual: &Path,
) -> io::Result<PathBuf> {
    let root = local_path(root, false)?;
    let selected = local_path(selected, false)?;
    let actual = local_path(actual, false)?;
    if selected != actual || !selected.file_name().is_some_and(safe_filename) || !local_drive(&root)
    {
        return Err(denied());
    }
    let dir = selected.parent().ok_or_else(denied)?;
    if dir.parent() != Some(root.as_path()) || !reservation_name(dir, id) {
        return Err(denied());
    }
    directory_chain(dir)?;
    regular_file(&selected)?;

    let canonical_root = local_path(&fs::canonicalize(&root)?, true)?;
    let canonical_dir = local_path(&fs::canonicalize(dir)?, true)?;
    let canonical_file = local_path(&fs::canonicalize(&selected)?, true)?;
    if !local_drive(&canonical_root)
        || canonical_dir.parent() != Some(canonical_root.as_path())
        || canonical_file.parent() != Some(canonical_dir.as_path())
        || !reservation_name(&canonical_dir, id)
        || canonical_file.file_name() != selected.file_name()
    {
        return Err(denied());
    }
    // Defense in depth: verify the resolved names too. Path-only APIs cannot
    // exclude an unrelated local process swapping components after return; this
    // boundary protects against a site-controlled path rather than local races.
    directory_chain(&canonical_dir)?;
    regular_file(&canonical_file)?;
    Ok(canonical_dir)
}
