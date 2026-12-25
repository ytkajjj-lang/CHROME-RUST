//! The only native external application action: a user explicitly clicks the
//! folder of a completed, validated browser-owned download. Never execute a
//! downloaded file, shell URL, script, command interpreter, or page argument.
use super::*;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

fn system_explorer() -> Result<PathBuf, String> {
    // Resolve the Windows installation through the official API, not PATH,
    // working directory or a user-controlled website string.
    let mut buffer = vec![0u16; 32_768];
    // SAFETY: the initialized UTF-16 output buffer is live and correctly sized.
    let length = unsafe { GetSystemWindowsDirectoryW(Some(&mut buffer)) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err("Не найден системный каталог Windows.".into());
    }
    let root = PathBuf::from(OsString::from_wide(&buffer[..length]));
    let explorer = root.join("explorer.exe");
    if !root.is_absolute() || !explorer.is_file() {
        return Err("Не найден системный Проводник Windows.".into());
    }
    Ok(explorer)
}

impl App {
    pub(super) fn open_completed_download_folder(&self, id: u64) {
        let result = self.downloads.completed_folder(id).and_then(|directory| {
            let explorer = system_explorer()?;
            // Fixed absolute executable and one separately escaped local
            // directory argument; no shell, file execution or URL handling.
            let system_dir = explorer
                .parent()
                .ok_or("Некорректный системный каталог.")?
                .to_owned();
            std::process::Command::new(explorer)
                .current_dir(system_dir)
                .arg(directory)
                .spawn()
                .map(|_| ())
                .map_err(|error| error.to_string())
        });
        if let Err(message) = result {
            self.status(&message);
        }
    }
}
