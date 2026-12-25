//! Local CEF diagnostics and explicit current-profile privacy actions.
//! No remote reputation queries, cookie enumeration, profile-file access,
//! certificate exceptions, command-line flags or security preference changes.
use crate::lifecycle::{CommitProof, NavigationObservation};
use cef::*;
use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver, SyncSender};
use url::Url;

const HARDWARE_ACCELERATION: &str = "hardware_acceleration_mode.enabled";

/// Read only the single Chromium-wide hardware acceleration preference.
/// Use on the initialized browser UI thread. Absent, invalid or unexpected
/// values are unknown, not "disabled". No profile files, page contents,
/// media URLs, DevTools endpoints or other preferences are accessed.
pub fn hardware_acceleration_pref() -> Option<bool> {
    if currently_on(ThreadId::UI) == 0 {
        return None;
    }
    let manager = preference_manager_get_global()?;
    let name = CefString::from(HARDWARE_ACCELERATION);
    let value = manager.preference(Some(&name))?;
    if value.is_valid() == 0 || value.get_type() != ValueType::BOOL {
        return None;
    }
    Some(value.bool() != 0)
}

/// Actual main frame plus visible navigation entry for a stable HTTP(S) URL,
/// not the editable address or a cached prior page. Not transport proof.
fn current_entry(
    browser: &Browser,
    expected_url: &str,
) -> Option<(Url, NavigationEntry, String, String)> {
    if currently_on(ThreadId::UI) == 0
        || !crate::navigation::is_allowed_navigation_url(expected_url)
    {
        return None;
    }
    let url = Url::parse(expected_url).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let frame = browser
        .main_frame()
        .filter(|f| f.is_main() != 0 && f.is_valid() != 0)?;
    let entry = browser
        .host()?
        .visible_navigation_entry()
        .filter(|e| e.is_valid() != 0)?;
    let frame_url = CefString::from(&frame.url()).to_string();
    let visible_url = CefString::from(&entry.url()).to_string();
    if browser.is_loading() != 0 || frame_url != expected_url || visible_url != expected_url {
        return None;
    }
    Some((url, entry, frame_url, visible_url))
}

/// The exact transport proof still requires a successful committed main-frame
/// response. Same-document changes must not inherit an older TLS verdict.
fn confirmed_entry(
    browser: &Browser,
    proof: &RefCell<CommitProof>,
    expected_url: &str,
) -> Option<(Url, NavigationEntry, NavigationObservation)> {
    let (url, entry, frame_url, visible_url) = current_entry(browser, expected_url)?;
    let proof = proof.try_borrow().ok()?;
    if !proof.matches_page(expected_url, &frame_url, &visible_url, false) {
        return None;
    }
    Some((url, entry, proof.confirmed_observation()?))
}

/// An explicitly requested current-tab Media snapshot can also observe a
/// stable SPA/hash document. It never uses or returns old security proof.
pub(super) fn media_document_token(
    browser: &Browser,
    proof: &RefCell<CommitProof>,
    expected_url: &str,
) -> Option<u64> {
    let _ = current_entry(browser, expected_url)?;
    proof.try_borrow().ok()?.media_token()
}

/// The visible entry is queried on the UI thread. This is a snapshot of
/// transport information, never a site reputation verdict or network probe.
pub(super) fn page_security(
    browser: &Browser,
    proof: &RefCell<CommitProof>,
    expected_url: &str,
) -> Option<String> {
    let (url, entry, observation) = confirmed_entry(browser, proof, expected_url)?;
    // Chromium's security display formatter handles IDN. Input is only the
    // parsed tuple origin, not userinfo, path, query, or fragment. Never use
    // the formatted display value as a navigation target or authorization key.
    let origin = CefString::from(url.origin().ascii_serialization().as_str());
    let formatted = CefString::from(&format_url_for_security_display(Some(&origin))).to_string();
    if formatted.is_empty() || formatted.chars().any(char::is_control) {
        return None;
    }
    let ssl = (url.scheme() == "https")
        .then(|| entry.sslstatus())
        .flatten();
    let transport = if url.scheme() == "http" {
        "HTTP: соединение не зашифровано TLS."
    } else if let Some(ssl) = &ssl {
        // EV and revocation-checking-enabled flags are informational, not
        // certificate errors. Other/unknown flags are conservatively not a
        // verified ordinary certificate; don't convert them to a reputation.
        let informational =
            CertStatus::IS_EV.get_raw() | CertStatus::REV_CHECKING_ENABLED.get_raw();
        if ssl.is_secure_connection() == 0 {
            "HTTPS: CEF не подтвердил защищённое TLS-соединение."
        } else if ssl.cert_status().get_raw() & !informational != 0 {
            "HTTPS: CEF сообщил о нестандартном состоянии сертификата."
        } else if ssl.content_status() != SslContentStatus::NORMAL_CONTENT {
            "HTTPS: CEF сообщил о небезопасном или смешанном содержимом."
        } else {
            "HTTPS: CEF подтверждает TLS для текущего документа."
        }
    } else {
        "HTTPS: сведения о состоянии TLS недоступны."
    };
    let status = entry.http_status_code();
    let status = if (100..=599).contains(&status) {
        status.to_string()
    } else {
        "неизвестно".into()
    };
    let tls = if url.scheme() == "https" {
        let version = ssl
            .as_ref()
            .map(ImplSslstatus::sslversion)
            .map(tls_version)
            .unwrap_or("неизвестно");
        format!("\nВерсия SSL/TLS по CEF: {version}.")
    } else {
        String::new()
    };
    let elapsed = observation.elapsed.as_millis();
    Some(format!(
        "Сайт: {formatted}\n{transport}\nHTTP-статус основного документа: {status}.{tls}\nНаблюдаемая длительность загрузки: {elapsed} мс (от последнего допуска основного перехода до завершения загрузки).\nЭто не DNS, RTT или скорость сети.\nЭто снимок состояния соединения, а не проверка безопасности сайта, файлов или репутации."
    ))
}

fn tls_version(version: SslVersion) -> &'static str {
    match version {
        SslVersion::SSL2 => "SSL 2",
        SslVersion::SSL3 => "SSL 3",
        SslVersion::TLS1 => "TLS 1.0",
        SslVersion::TLS1_1 => "TLS 1.1",
        SslVersion::TLS1_2 => "TLS 1.2",
        SslVersion::TLS1_3 => "TLS 1.3",
        SslVersion::QUIC => "QUIC (отметка CEF)",
        _ => "неизвестно",
    }
}

/// A completion signal, not the synchronous acceptance of an operation.
/// CookiesDeleted with store_flushed=false reports partial confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrivacyCompletion {
    CookiesDeleted { count: u32, store_flushed: bool },
    HttpCacheCleared,
    Failed(&'static str),
}

impl PrivacyCompletion {
    pub fn message(&self) -> String {
        match self {
            Self::CookiesDeleted {
                count,
                store_flushed: true,
            } => format!(
                "CEF подтвердил удаление cookies текущего профиля ({count}) и завершение записи. Открытые страницы могут создать их снова."
            ),
            Self::CookiesDeleted {
                count,
                store_flushed: false,
            } => format!(
                "CEF сообщил об удалении cookies ({count}), но запись на диск не подтверждена."
            ),
            Self::HttpCacheCleared => {
                "CEF подтвердил завершение очистки HTTP-кэша текущего профиля.".to_owned()
            }
            Self::Failed(message) => (*message).to_owned(),
        }
    }
}

wrap_completion_callback! {
    struct PrivacyDone { sender: SyncSender<PrivacyCompletion>, result: PrivacyCompletion }
    impl CompletionCallback {
        fn on_complete(&self) {
            // Never block the browser UI thread, even if the native panel was closed.
            let _ = self.sender.try_send(self.result.clone());
        }
    }
}

wrap_delete_cookies_callback! {
    struct CookiesDeleted { sender: SyncSender<PrivacyCompletion> }
    impl DeleteCookiesCallback {
        fn on_complete(&self, num_deleted: i32) {
            let Ok(count) = u32::try_from(num_deleted) else {
                let _ = self.sender.try_send(PrivacyCompletion::Failed("CEF не подтвердил удаление cookies."));
                return;
            };
            // There is exactly one initialized global context per running app
            // profile (exclusive profile lock). Do not enumerate cookies or
            // open files. This callback is on the CEF UI thread.
            let manager = request_context_get_global_context().and_then(|context| context.cookie_manager(None));
            let mut done = PrivacyDone::new(self.sender.clone(), PrivacyCompletion::CookiesDeleted { count, store_flushed: true });
            if !manager.is_some_and(|manager| manager.flush_store(Some(&mut done)) != 0) {
                let _ = self.sender.try_send(PrivacyCompletion::CookiesDeleted { count, store_flushed: false });
            }
        }
    }
}

/// Explicitly clear *all* cookies in the initialized current-profile global
/// context. The native caller must obtain consent (sign-outs) and poll the
/// receiver for completion. Never inspect cookie names or values.
pub fn clear_profile_cookies() -> Result<Receiver<PrivacyCompletion>, String> {
    if currently_on(ThreadId::UI) == 0 {
        return Err("CEF UI ещё не готов.".to_owned());
    }
    let manager = request_context_get_global_context()
        .and_then(|context| context.cookie_manager(None))
        .ok_or_else(|| "Хранилище cookies текущего профиля недоступно.".to_owned())?;
    let (sender, receiver) = mpsc::sync_channel(1);
    let mut callback = CookiesDeleted::new(sender);
    let empty = CefString::from("");
    if manager.delete_cookies(Some(&empty), Some(&empty), Some(&mut callback)) == 0 {
        return Err("CEF отклонил запрос удаления cookies.".to_owned());
    }
    Ok(receiver)
}

/// Clears only the HTTP cache, not website storage, the session, history,
/// bookmarks, downloads, cookies, or any other browser's data. Require native
/// user confirmation before starting; only the callback confirms completion.
pub fn clear_profile_http_cache() -> Result<Receiver<PrivacyCompletion>, String> {
    if currently_on(ThreadId::UI) == 0 {
        return Err("CEF UI ещё не готов.".to_owned());
    }
    let context = request_context_get_global_context()
        .ok_or_else(|| "Контекст текущего профиля недоступен.".to_owned())?;
    let (sender, receiver) = mpsc::sync_channel(1);
    let mut callback = PrivacyDone::new(sender, PrivacyCompletion::HttpCacheCleared);
    context.clear_http_cache(Some(&mut callback));
    Ok(receiver)
}
