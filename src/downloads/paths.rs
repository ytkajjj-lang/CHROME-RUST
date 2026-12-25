//! Unique download destination and empty-directory-only cleanup.
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
};
pub fn safe_filename(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.starts_with(' ')
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        || name.encode_utf16().count() > 255
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    if let Some(tail) = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        && matches!(
            tail,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        )
    {
        return false;
    }
    true
}
pub fn choose_unique(
    directory: &Path,
    filename: &OsStr,
    reserved: &[PathBuf],
) -> io::Result<PathBuf> {
    if !directory.is_absolute() || !safe_filename(filename) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Некорректный путь загрузки",
        ));
    }
    let file = Path::new(filename);
    let stem = file
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or("download");
    let ext = file.extension().and_then(OsStr::to_str);
    for n in 0..10_000 {
        let candidate = if n == 0 {
            directory.join(filename)
        } else {
            let suffix = format!(" ({n})");
            let ext_len = ext.map_or(0, |s| s.encode_utf16().count() + 1);
            let limit = 255usize.saturating_sub(suffix.encode_utf16().count() + ext_len);
            let mut units = 0;
            let shortened: String = stem
                .chars()
                .take_while(|c| {
                    units += c.len_utf16();
                    units <= limit
                })
                .collect();
            let name = match ext {
                Some(e) => format!("{shortened}{suffix}.{e}"),
                None => format!("{shortened}{suffix}"),
            };
            if !safe_filename(OsStr::new(&name)) {
                continue;
            }
            directory.join(name)
        };
        let key = candidate.to_string_lossy().to_lowercase();
        if reserved
            .iter()
            .any(|p| p.to_string_lossy().to_lowercase() == key)
        {
            continue;
        }
        match std::fs::symlink_metadata(&candidate) {
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(candidate),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Не найдено свободное имя загрузки",
    ))
}

// An atomically-created, previously nonexistent directory keeps downloads apart.
// CEF controls the actual file opening; we never overwrite an existing target.
pub fn reserve(directory: &Path, id: u64, name: &OsStr) -> std::io::Result<PathBuf> {
    if !directory.is_absolute() || !safe_filename(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Некорректный путь загрузки",
        ));
    }
    std::fs::create_dir_all(directory)?;
    for attempt in 0..1000u32 {
        let own = directory.join(format!("chrome-{}-{id}-{attempt}", std::process::id()));
        match std::fs::create_dir(&own) {
            Ok(()) => return choose_unique(&own, name, &[]),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "Не найдена свободная папка загрузки",
    ))
}

/// Only remove an empty directory created by this process for this download.
/// Never remove its contents, recurse, or follow a reparse point.
pub fn clean_empty_reservation(root: &Path, id: u64, selected: &Path) -> bool {
    let Some(dir) = selected.parent() else {
        return false;
    };
    let prefix = format!("chrome-{}-{id}-", std::process::id());
    if dir.parent() != Some(root)
        || !dir.file_name().and_then(OsStr::to_str).is_some_and(|name| {
            name.strip_prefix(&prefix)
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
    {
        return false;
    }
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return false;
                }
            }
            std::fs::remove_dir(dir).is_ok()
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        _ => false,
    }
}
