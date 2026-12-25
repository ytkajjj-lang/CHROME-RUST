//! Windows' built-in synchronous WinHTTP with certificate validation enabled.
//! Each HTTP exchange has its own unauthenticated, direct, non-cookie session.
use super::UpdateError;
use super::protocol::{MAX_LOCATION, RequestKind, Response, Transport, validated_request_url};
use std::ffi::c_void;
use std::ptr;
use std::time::Instant;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{Error, PCWSTR, w};

pub(super) struct WinHttp;
struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, UpdateError> {
        if raw.is_null() {
            Err(net_error(Error::from_thread()))
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: this RAII object owns exactly one non-null WinHTTP handle.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn net_error(error: Error) -> UpdateError {
    if is_error(&error, ERROR_WINHTTP_TIMEOUT) {
        UpdateError::Timeout
    } else {
        UpdateError::Network
    }
}
fn is_error(error: &Error, code: u32) -> bool {
    let hresult = error.code().0 as u32;
    hresult == (0x8007_0000 | code)
}
fn remaining_ms(deadline: Instant) -> Result<i32, UpdateError> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or(UpdateError::Timeout)?;
    if remaining.is_zero() {
        return Err(UpdateError::Timeout);
    }
    Ok(remaining.as_millis().clamp(1, 5_000) as i32)
}
fn set_timeouts(handle: &Handle, deadline: Instant) -> Result<(), UpdateError> {
    let ms = remaining_ms(deadline)?;
    // SAFETY: live synchronous session/request handle. All finite per-phase bounds.
    unsafe { WinHttpSetTimeouts(handle.0, ms, ms, ms, ms) }.map_err(net_error)
}
fn option(handle: &Handle, key: u32, value: u32) -> Result<(), UpdateError> {
    let bytes = value.to_ne_bytes();
    // SAFETY: DWORD option value has native width and remains live for synchronous API.
    unsafe { WinHttpSetOption(Some(handle.0.cast_const()), key, Some(&bytes)) }.map_err(net_error)
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn response_status(request: &Handle) -> Result<u16, UpdateError> {
    let mut status = 0u32;
    let mut length = std::mem::size_of::<u32>() as u32;
    let mut index = 0;
    // SAFETY: output buffer is exactly one DWORD and WinHTTP writes a numeric status.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut length,
            &mut index,
        )
    }
    .map_err(net_error)?;
    u16::try_from(status).map_err(|_| UpdateError::InvalidMetadata)
}
fn response_location(request: &Handle) -> Result<String, UpdateError> {
    let mut location = vec![0u16; MAX_LOCATION + 1];
    let mut length = (location.len() * 2) as u32;
    let mut index = 0u32;
    // SAFETY: bounded UTF-16 output buffer and index provided for exact header enumeration.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(location.as_mut_ptr().cast()),
            &mut length,
            &mut index,
        )
    }
    .map_err(|_| UpdateError::UnsafeRedirect)?;
    if length as usize > MAX_LOCATION * 2 || length % 2 != 0 {
        return Err(UpdateError::UnsafeRedirect);
    }
    let end = location
        .iter()
        .position(|ch| *ch == 0)
        .ok_or(UpdateError::UnsafeRedirect)?;
    let value = String::from_utf16(&location[..end]).map_err(|_| UpdateError::UnsafeRedirect)?;
    // More than one Location header is ambiguous. A second query must explicitly
    // report header-not-found rather than silently ignoring other query failures.
    let mut extra = vec![0u16; MAX_LOCATION + 1];
    let mut extra_length = (extra.len() * 2) as u32;
    let result = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(extra.as_mut_ptr().cast()),
            &mut extra_length,
            &mut index,
        )
    };
    match result {
        Err(error) if is_error(&error, ERROR_WINHTTP_HEADER_NOT_FOUND) => Ok(value),
        _ => Err(UpdateError::UnsafeRedirect),
    }
}

impl Transport for WinHttp {
    fn get(
        &self,
        raw: &str,
        kind: RequestKind,
        limit: usize,
        deadline: Instant,
    ) -> Result<Response, UpdateError> {
        let url = validated_request_url(raw, kind)?;
        let host = wide(url.host_str().ok_or(UpdateError::UnsafeRedirect)?);
        let mut object = url.path().to_owned();
        if let Some(query) = url.query() {
            object.push('?');
            object.push_str(query);
        }
        let object = wide(&object);
        remaining_ms(deadline)?;
        // SAFETY: synchronous direct session with a fixed agent name, no proxy,
        // no credentials, and no certificate-ignore flags.
        let session = Handle::new(unsafe {
            WinHttpOpen(
                w!("Chrome-Rust-update-check"),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        })?;
        set_timeouts(&session, deadline)?;
        // TLS 1.2 is supported on all target Windows 10/11 versions and by GitHub.
        // Certificate chain/name validation remains WinHTTP's default; no overrides.
        option(
            &session,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
        )?;
        option(&session, WINHTTP_OPTION_CONNECT_RETRIES, 1)?;
        option(&session, WINHTTP_OPTION_MAX_RESPONSE_HEADER_SIZE, 32 * 1024)?;
        // SAFETY: URL host validated, object is NUL-terminated percent-escaped path/query.
        let connect =
            Handle::new(unsafe { WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0) })?;
        let request = Handle::new(unsafe {
            WinHttpOpenRequest(
                connect.0,
                w!("GET"),
                PCWSTR(object.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE,
            )
        })?;
        option(
            &request,
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_COOKIES
                | WINHTTP_DISABLE_AUTHENTICATION
                | WINHTTP_DISABLE_REDIRECTS
                | WINHTTP_DISABLE_KEEP_ALIVE,
        )?;
        option(
            &request,
            WINHTTP_OPTION_REDIRECT_POLICY,
            WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        )?;
        option(
            &request,
            WINHTTP_OPTION_AUTOLOGON_POLICY,
            WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
        )?;
        set_timeouts(&request, deadline)?;
        // Explicit identity encoding avoids transparent decompression and bounds raw bytes.
        let headers = match kind {
            RequestKind::Release => {
                "Accept: application/vnd.github+json\r\nAccept-Encoding: identity\r\n"
            }
            RequestKind::Channel | RequestKind::Sidecar => {
                "Accept: text/plain, application/octet-stream\r\nAccept-Encoding: identity\r\n"
            }
        };
        let headers: Vec<u16> = headers.encode_utf16().collect();
        // SAFETY: bounded headers, no request body, synchronous WinHTTP calls.
        unsafe { WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0) }
            .map_err(net_error)?;
        set_timeouts(&request, deadline)?;
        unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) }.map_err(net_error)?;
        remaining_ms(deadline)?;
        let status = response_status(&request)?;
        if status != 200 {
            // Never read a redirect/error body; only the one Location field of
            // supported sidecar redirects. Metadata redirects fail closed above.
            let location = if matches!(kind, RequestKind::Sidecar)
                && matches!(status, 301 | 302 | 303 | 307 | 308)
            {
                Some(response_location(&request)?)
            } else {
                None
            };
            return Ok(Response {
                status,
                location,
                body: Vec::new(),
            });
        }
        let mut body = Vec::with_capacity(limit.min(4096));
        let mut chunk = [0u8; 4096];
        loop {
            set_timeouts(&request, deadline)?;
            let size = chunk.len().min(limit.saturating_sub(body.len()) + 1);
            let mut read = 0u32;
            // SAFETY: WinHTTP reads no more than the size of the fixed buffer.
            unsafe {
                WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), size as u32, &mut read)
            }
            .map_err(net_error)?;
            remaining_ms(deadline)?;
            if read == 0 {
                break;
            }
            if read as usize > size || body.len() + read as usize > limit {
                return Err(UpdateError::ResponseTooLarge);
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
        Ok(Response {
            status,
            location: None,
            body,
        })
    }
    fn sha256(&self, bytes: &[u8]) -> Result<String, UpdateError> {
        let mut digest = [0u8; 32];
        // SAFETY: Windows 10+ built-in SHA-256 pseudo-handle, bounded buffer;
        // no key/secret and no custom cryptographic implementation.
        let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) };
        if status.0 < 0 {
            return Err(UpdateError::Integrity);
        }
        Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
    }
}
