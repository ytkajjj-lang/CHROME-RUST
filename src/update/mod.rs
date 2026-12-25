//! Public, anonymous opt-in update metadata check. It never fetches or launches
//! an installer, never uses browser cookies/account state, and exposes only the
//! official release page after verifying metadata plus the published checksum.
use std::fmt;

#[cfg(any(windows, test))]
mod protocol;
#[cfg(windows)]
mod winhttp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Architecture {
    X64,
    X86,
}
#[cfg(any(windows, test))]
impl Architecture {
    fn suffix(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::X86 => "x86",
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
            Self::UnsupportedPlatform => f.write_str("Проверка обновлений доступна в Windows."),
        }
    }
}
impl std::error::Error for UpdateError {}

/// Blocking check: call only from explicit startup opt-in/manual worker thread.
/// No installer download, no execution, no account/cookie/token access.
#[cfg(windows)]
pub fn check_for_update(
    current_version: &str,
    arch: Architecture,
) -> Result<Option<UpdateInfo>, UpdateError> {
    protocol::check_with(&winhttp::WinHttp, current_version, arch)
}
#[cfg(not(windows))]
pub fn check_for_update(
    _current_version: &str,
    _arch: Architecture,
) -> Result<Option<UpdateInfo>, UpdateError> {
    Err(UpdateError::UnsupportedPlatform)
}
