//! Portable release selection and checksum/redirect policy. Tests inject responses.
use super::{Architecture, UpdateError, UpdateInfo};
use serde::Deserialize;
use std::fmt;
use std::time::{Duration, Instant};
use url::Url;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub(super) const API: &str =
    "https://api.github.com/repos/ytkajjj-lang/CHROME-RUST/releases?per_page=10";
pub(super) const RELEASE_ROOT: &str = "https://github.com/ytkajjj-lang/CHROME-RUST/releases";
pub(super) const CDN_HOST: &str = "release-assets.githubusercontent.com";
const MAX_METADATA: usize = 2 * 1024 * 1024;
const MAX_SIDECAR: usize = 1024;
const MAX_RELEASES: usize = 10;
const MAX_ASSETS: usize = 128;
const MAX_INSTALLER_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_REDIRECTS: usize = 2;
pub(super) const MAX_LOCATION: usize = 8192;
const TIME_BUDGET: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct BetaVersion {
    major: u32,
    minor: u32,
    patch: u32,
    beta: u32,
}
impl BetaVersion {
    fn parse(version: &str) -> Option<Self> {
        fn number(raw: &str) -> Option<u32> {
            if raw.is_empty()
                || (raw.len() > 1 && raw.starts_with('0'))
                || !raw.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            raw.parse().ok()
        }
        let (base, beta) = version.split_once("-beta.")?;
        let mut parts = base.split('.');
        let major = number(parts.next()?)?;
        let minor = number(parts.next()?)?;
        let patch = number(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            beta: number(beta)?,
        })
    }
}
impl fmt::Display for BetaVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}.{}.{}-beta.{}",
            self.major, self.minor, self.patch, self.beta
        )
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    state: String,
    size: u64,
    digest: Option<String>,
}
struct Candidate {
    update: UpdateInfo,
    sidecar_url: String,
    sidecar_size: usize,
    sidecar_digest: Option<String>,
}

fn parse_sha256(raw: &str) -> Option<String> {
    let raw = raw.strip_prefix("sha256:")?;
    hex_digest(raw)
}
fn hex_digest(raw: &str) -> Option<String> {
    (raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| raw.to_ascii_lowercase())
}
fn asset_url(version: BetaVersion, name: &str) -> String {
    format!("{RELEASE_ROOT}/download/v{version}/{name}")
}
fn unique_asset(
    assets: &[Asset],
    matches: impl Fn(&Asset) -> bool,
) -> Result<Option<&Asset>, UpdateError> {
    let mut found = assets.iter().filter(|asset| matches(asset));
    let first = found.next();
    if found.next().is_some() {
        return Err(UpdateError::AmbiguousRelease);
    }
    Ok(first)
}
fn select_candidate(
    bytes: &[u8],
    current: BetaVersion,
    arch: Architecture,
) -> Result<Option<Candidate>, UpdateError> {
    if bytes.len() > MAX_METADATA {
        return Err(UpdateError::ResponseTooLarge);
    }
    let releases: Vec<Release> =
        serde_json::from_slice(bytes).map_err(|_| UpdateError::InvalidMetadata)?;
    if releases.len() > MAX_RELEASES || releases.iter().any(|r| r.assets.len() > MAX_ASSETS) {
        return Err(UpdateError::InvalidMetadata);
    }
    let mut candidates = Vec::new();
    for release in releases {
        if release.draft || !release.prerelease {
            continue;
        }
        let Some(version) = release
            .tag_name
            .strip_prefix('v')
            .and_then(BetaVersion::parse)
        else {
            continue;
        };
        if version <= current {
            continue;
        }
        let release_url = format!("{RELEASE_ROOT}/tag/v{version}");
        if release.html_url != release_url || release.tag_name != format!("v{version}") {
            return Err(UpdateError::InvalidMetadata);
        }
        if candidates.iter().any(|(v, _)| *v == version) {
            return Err(UpdateError::AmbiguousRelease);
        }
        candidates.push((version, release));
    }
    candidates.sort_by_key(|(version, _)| std::cmp::Reverse(*version));
    for (version, release) in candidates {
        let name = format!("Chrome-Rust-CEF-{version}-Setup-{}.exe", arch.suffix());
        // Missing architecture does not make another otherwise valid beta an error.
        let Some(exe) = unique_asset(&release.assets, |asset| asset.name == name)? else {
            continue;
        };
        if exe.browser_download_url != asset_url(version, &name)
            || exe.state != "uploaded"
            || exe.size == 0
            || exe.size > MAX_INSTALLER_BYTES
        {
            return Err(UpdateError::Integrity);
        }
        let sha256 = exe
            .digest
            .as_deref()
            .and_then(parse_sha256)
            .ok_or(UpdateError::Integrity)?;
        let sidecar = unique_asset(&release.assets, |asset| match arch {
            Architecture::X64 => matches!(
                asset.name.as_str(),
                "SHA256-Setup-x64.txt" | "SHA256-Setup.txt"
            ),
            Architecture::X86 => asset.name == "SHA256-Setup-x86.txt",
        })?
        .ok_or(UpdateError::Integrity)?;
        if sidecar.browser_download_url != asset_url(version, &sidecar.name)
            || sidecar.state != "uploaded"
            || sidecar.size == 0
            || sidecar.size > MAX_SIDECAR as u64
        {
            return Err(UpdateError::Integrity);
        }
        let sidecar_digest = sidecar
            .digest
            .as_deref()
            .map(|hash| parse_sha256(hash).ok_or(UpdateError::Integrity))
            .transpose()?;
        return Ok(Some(Candidate {
            update: UpdateInfo {
                version: version.to_string(),
                release_url: release.html_url,
                asset_name: name,
                sha256,
            },
            sidecar_url: sidecar.browser_download_url.clone(),
            sidecar_size: sidecar.size as usize,
            sidecar_digest,
        }));
    }
    Ok(None)
}

fn validate_sidecar(
    candidate: &Candidate,
    bytes: &[u8],
    sha256: impl FnOnce(&[u8]) -> Result<String, UpdateError>,
) -> Result<(), UpdateError> {
    if bytes.len() != candidate.sidecar_size || bytes.len() > MAX_SIDECAR || !bytes.is_ascii() {
        return Err(UpdateError::Integrity);
    }
    if let Some(expected) = &candidate.sidecar_digest
        && sha256(bytes)? != *expected
    {
        return Err(UpdateError::Integrity);
    }
    let line = std::str::from_utf8(bytes).map_err(|_| UpdateError::Integrity)?;
    let line = line
        .strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .ok_or(UpdateError::Integrity)?;
    let (digest, name) = line.split_once("  ").ok_or(UpdateError::Integrity)?;
    if name != candidate.update.asset_name
        || hex_digest(digest).as_deref() != Some(candidate.update.sha256.as_str())
    {
        return Err(UpdateError::Integrity);
    }
    Ok(())
}

/// Only GitHub's exact signed release-asset host. Relative locations, HTTP,
/// ports other than HTTPS, userinfo, suffix-lookalikes, and fragments are denied.
pub(super) fn redirect_target(location: &str) -> Result<String, UpdateError> {
    if location.len() > MAX_LOCATION
        || location
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
        || location.contains('\\')
    {
        return Err(UpdateError::UnsafeRedirect);
    }
    let url = Url::parse(location).map_err(|_| UpdateError::UnsafeRedirect)?;
    if url.scheme() != "https"
        || url.host_str() != Some(CDN_HOST)
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !url.path().starts_with("/github-production-release-asset")
    {
        return Err(UpdateError::UnsafeRedirect);
    }
    Ok(location.to_owned())
}

/// Revalidate every destination immediately before transport dispatch. Require
/// both exact raw URL and parsed path segments of our own repository/strict tag.
/// URL normalization (including escaped dot segments) cannot authorize a
/// different GitHub asset even if the input shared the expected prefix.
pub(super) fn validated_request_url(raw: &str, kind: RequestKind) -> Result<Url, UpdateError> {
    let url = Url::parse(raw).map_err(|_| UpdateError::UnsafeRedirect)?;
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(UpdateError::UnsafeRedirect);
    }
    match kind {
        RequestKind::Metadata if raw == API => {}
        RequestKind::Sidecar if url.host_str() == Some(CDN_HOST) => {
            redirect_target(raw)?;
        }
        RequestKind::Sidecar if url.host_str() == Some("github.com") && url.query().is_none() => {
            let segments: Vec<_> = url
                .path_segments()
                .ok_or(UpdateError::UnsafeRedirect)?
                .collect();
            let [
                "ytkajjj-lang",
                "CHROME-RUST",
                "releases",
                "download",
                tag,
                name,
            ] = segments.as_slice()
            else {
                return Err(UpdateError::UnsafeRedirect);
            };
            let version = tag
                .strip_prefix('v')
                .and_then(BetaVersion::parse)
                .ok_or(UpdateError::UnsafeRedirect)?;
            if !matches!(
                *name,
                "SHA256-Setup.txt" | "SHA256-Setup-x64.txt" | "SHA256-Setup-x86.txt"
            ) || raw != asset_url(version, name)
            {
                return Err(UpdateError::UnsafeRedirect);
            }
        }
        _ => return Err(UpdateError::UnsafeRedirect),
    }
    Ok(url)
}

#[derive(Clone, Copy)]
pub(super) enum RequestKind {
    Metadata,
    Sidecar,
}
pub(super) struct Response {
    pub(super) status: u16,
    pub(super) location: Option<String>,
    pub(super) body: Vec<u8>,
}
pub(super) trait Transport {
    fn get(
        &self,
        url: &str,
        kind: RequestKind,
        limit: usize,
        deadline: Instant,
    ) -> Result<Response, UpdateError>;
    fn sha256(&self, bytes: &[u8]) -> Result<String, UpdateError>;
}
pub(super) fn check_with(
    transport: &impl Transport,
    current_version: &str,
    arch: Architecture,
) -> Result<Option<UpdateInfo>, UpdateError> {
    let current = BetaVersion::parse(current_version).ok_or(UpdateError::InvalidCurrentVersion)?;
    let deadline = Instant::now() + TIME_BUDGET;
    validated_request_url(API, RequestKind::Metadata)?;
    let metadata = transport.get(API, RequestKind::Metadata, MAX_METADATA, deadline)?;
    if (300..400).contains(&metadata.status) {
        return Err(UpdateError::UnsafeRedirect);
    }
    if metadata.status != 200 {
        return Err(UpdateError::HttpStatus(metadata.status));
    }
    let Some(candidate) = select_candidate(&metadata.body, current, arch)? else {
        return Ok(None);
    };
    let mut url = candidate.sidecar_url.clone();
    for redirect in 0..=MAX_REDIRECTS {
        if Instant::now() >= deadline {
            return Err(UpdateError::Timeout);
        }
        validated_request_url(&url, RequestKind::Sidecar)?;
        let response = transport.get(&url, RequestKind::Sidecar, MAX_SIDECAR, deadline)?;
        match response.status {
            200 => {
                validate_sidecar(&candidate, &response.body, |bytes| transport.sha256(bytes))?;
                return Ok(Some(candidate.update));
            }
            301 | 302 | 303 | 307 | 308 if redirect < MAX_REDIRECTS => {
                url = redirect_target(
                    response
                        .location
                        .as_deref()
                        .ok_or(UpdateError::UnsafeRedirect)?,
                )?;
            }
            300..=399 => return Err(UpdateError::UnsafeRedirect),
            code => return Err(UpdateError::HttpStatus(code)),
        }
    }
    Err(UpdateError::UnsafeRedirect)
}
