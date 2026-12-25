//! Public, anonymous opt-in update metadata check. It never fetches or launches
//! an installer, never uses browser cookies/account state, and exposes only the
//! official release page after verifying metadata plus the published checksum.
use std::fmt;

#[cfg(any(windows, test))]
mod protocol;
#[cfg(windows)]
mod winhttp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    WindowsX64,
    WindowsX86,
    LinuxX64,
}
impl Platform {
    pub fn current() -> Result<Self, UpdateError> {
        if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            Ok(Self::WindowsX64)
        } else if cfg!(all(target_os = "windows", target_arch = "x86")) {
            Ok(Self::WindowsX86)
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Ok(Self::LinuxX64)
        } else {
            Err(UpdateError::UnsupportedPlatform)
        }
    }
}

/// The asset checksum is verified against the API metadata and sidecar. Actual
/// installer bytes were NOT downloaded and have not yet been verified locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub release_url: String,
    pub asset_name: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    InvalidCurrentVersion,
    InvalidMetadata,
    AmbiguousRelease,
    Integrity,
    UnsafeRedirect,
    ResponseTooLarge,
    Timeout,
    HttpStatus(u16),
    Network,
    UnsupportedPlatform,
    IncompatibleRelease,
    StaleChannel,
    WorkerDisconnected,
}
impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCurrentVersion => f.write_str("Некорректная текущая beta-версия."),
            Self::InvalidMetadata => {
                f.write_str("Не удалось подтвердить метаданные официального релиза.")
            }
            Self::AmbiguousRelease => {
                f.write_str("В официальном релизе найдено несколько подходящих записей.")
            }
            Self::Integrity => f.write_str(
                "SHA256 установщика и опубликованный файл проверки не совпали либо отсутствуют.",
            ),
            Self::UnsafeRedirect => {
                f.write_str("Неподтверждённое перенаправление при проверке обновлений.")
            }
            Self::ResponseTooLarge => {
                f.write_str("Ответ сервера обновлений превышает допустимый размер.")
            }
            Self::Timeout => f.write_str("Не удалось завершить проверку обновлений вовремя."),
            Self::HttpStatus(code) => write!(f, "Сервер обновлений вернул HTTP {code}."),
            Self::Network => f.write_str("Не удалось безопасно подключиться к GitHub."),
            Self::UnsupportedPlatform => {
                f.write_str("Проверка обновлений недоступна на этой платформе.")
            }
            Self::IncompatibleRelease => {
                f.write_str("В опубликованной beta нет пакета для этой ОС и архитектуры.")
            }
            Self::StaleChannel => f.write_str(
                "Официальная опубликованная beta проверена и старше локальной версии. Понижение не предлагается.",
            ),
            Self::WorkerDisconnected => f.write_str("Проверка завершилась без ответа."),
        }
    }
}
impl std::error::Error for UpdateError {}

/// Blocking check: call only from explicit startup opt-in/manual worker thread.
/// No installer download, no execution, no account/cookie/token access.
#[cfg(windows)]
pub fn check_for_update(
    current_version: &str,
    platform: Platform,
) -> Result<Option<UpdateInfo>, UpdateError> {
    if Platform::current()? != platform {
        return Err(UpdateError::UnsupportedPlatform);
    }
    protocol::check_with(&winhttp::WinHttp, current_version, platform)
}
#[cfg(not(windows))]
pub fn check_for_update(
    _current_version: &str,
    _platform: Platform,
) -> Result<Option<UpdateInfo>, UpdateError> {
    Err(UpdateError::UnsupportedPlatform)
}
