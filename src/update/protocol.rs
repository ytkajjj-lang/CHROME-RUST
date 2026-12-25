//! Bounded public beta channel and exact release checksum/redirect policy.
use super::{Platform, UpdateError, UpdateInfo};
use serde::Deserialize;
use std::fmt;
use std::time::{Duration, Instant};
use url::Url;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

const CHANNEL: &str =
    "https://raw.githubusercontent.com/ytkajjj-lang/CHROME-RUST/main/release-channel.json";
const TAG_API: &str = "https://api.github.com/repos/ytkajjj-lang/CHROME-RUST/releases/tags/";
pub(super) const RELEASE_ROOT: &str = "https://github.com/ytkajjj-lang/CHROME-RUST/releases";
pub(super) const CDN_HOST: &str = "release-assets.githubusercontent.com";
const MAX_METADATA: usize = 2 * 1024 * 1024;
const MAX_SIDECAR: usize = 1024;
const MAX_CHANNEL: usize = 16 * 1024;
const MAX_ASSETS: usize = 128;
const MAX_PACKAGE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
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

// These types deliberately reject unknown/duplicate fields. There is one channel
// pointer, not a mutable rolling tag or an unbounded list of recent releases.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    schema: u32,
    version: String,
    platforms: PlatformPackages,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct PlatformPackages {
    windows_x64: Option<Package>,
    windows_x86: Option<Package>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    primary: PublishedAsset,
    primary_checksum: PublishedAsset,
    portable: PublishedAsset,
    portable_checksum: PublishedAsset,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishedAsset {
    name: String,
    size: u64,
    sha256: String,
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
    sidecar_digest: String,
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
fn api_url(version: BetaVersion) -> String {
    format!("{TAG_API}v{version}")
}
fn unique_asset<'a>(assets: &'a [Asset], name: &str) -> Result<&'a Asset, UpdateError> {
    let mut found = assets.iter().filter(|asset| asset.name == name);
    let first = found.next().ok_or(UpdateError::Integrity)?;
    if found.next().is_some() {
        return Err(UpdateError::AmbiguousRelease);
    }
    Ok(first)
}

impl PlatformPackages {
    fn entries(&self) -> impl Iterator<Item = (&Package, &'static str)> {
        [
            (self.windows_x64.as_ref(), "x64"),
            (self.windows_x86.as_ref(), "x86"),
        ]
        .into_iter()
        .filter_map(|(package, arch)| package.map(|p| (p, arch)))
    }
    fn for_platform(&self, platform: Platform) -> Result<&Package, UpdateError> {
        match platform {
            Platform::WindowsX64 => self.windows_x64.as_ref(),
            Platform::WindowsX86 => self.windows_x86.as_ref(),
            Platform::LinuxX64 => return Err(UpdateError::UnsupportedPlatform),
        }
        .ok_or(UpdateError::IncompatibleRelease)
    }
}
impl Package {
    fn assets(&self) -> [&PublishedAsset; 4] {
        [
            &self.primary,
            &self.primary_checksum,
            &self.portable,
            &self.portable_checksum,
        ]
    }
    fn valid(&self, version: BetaVersion, arch: &str) -> bool {
        let expected = [
            (
                format!("Chrome-Rust-CEF-{version}-Setup-{arch}.exe"),
                MAX_PACKAGE_BYTES,
            ),
            (format!("SHA256-Setup-{arch}.txt"), MAX_SIDECAR as u64),
            (
                format!("Chrome-Rust-CEF-{version}-windows-{arch}.zip"),
                MAX_PACKAGE_BYTES,
            ),
            (format!("SHA256SUMS-{arch}.txt"), MAX_SIDECAR as u64),
        ];
        self.assets()
            .into_iter()
            .zip(expected)
            .all(|(asset, (name, cap))| {
                asset.name == name
                    && asset.size != 0
                    && asset.size <= cap
                    && hex_digest(&asset.sha256).as_deref() == Some(asset.sha256.as_str())
            })
    }
}
fn parse_channel(bytes: &[u8]) -> Result<(BetaVersion, Channel), UpdateError> {
    if bytes.len() > MAX_CHANNEL {
        return Err(UpdateError::ResponseTooLarge);
    }
    let channel: Channel =
        serde_json::from_slice(bytes).map_err(|_| UpdateError::InvalidMetadata)?;
    let version = BetaVersion::parse(&channel.version).ok_or(UpdateError::InvalidMetadata)?;
    if channel.schema != 1
        || channel.platforms.entries().count() == 0
        || !channel
            .platforms
            .entries()
            .all(|(p, arch)| p.valid(version, arch))
    {
        return Err(UpdateError::InvalidMetadata);
    }
    Ok((version, channel))
}
fn select_candidate(
    bytes: &[u8],
    version: BetaVersion,
    channel: &Channel,
    platform: Platform,
) -> Result<Candidate, UpdateError> {
    if bytes.len() > MAX_METADATA {
        return Err(UpdateError::ResponseTooLarge);
    }
    let release: Release =
        serde_json::from_slice(bytes).map_err(|_| UpdateError::InvalidMetadata)?;
    let release_url = format!("{RELEASE_ROOT}/tag/v{version}");
    if release.draft
        || !release.prerelease
        || release.tag_name != format!("v{version}")
        || release.html_url != release_url
        || release.assets.len() > MAX_ASSETS
    {
        return Err(UpdateError::InvalidMetadata);
    }
    // Every advertised platform must match the API at this exact tag; never
    // fall back to another tag/arch or treat malformed/stale data as up-to-date.
    for (package, _) in channel.platforms.entries() {
        for pinned in package.assets() {
            let actual = unique_asset(&release.assets, &pinned.name)?;
            if actual.browser_download_url != asset_url(version, &pinned.name)
                || actual.state != "uploaded"
                || actual.size != pinned.size
                || actual.digest.as_deref().and_then(parse_sha256).as_deref()
                    != Some(pinned.sha256.as_str())
            {
                return Err(UpdateError::Integrity);
            }
        }
    }
    let package = channel.platforms.for_platform(platform)?;
    Ok(Candidate {
        update: UpdateInfo {
            version: version.to_string(),
            release_url,
            asset_name: package.primary.name.clone(),
            sha256: package.primary.sha256.clone(),
        },
        sidecar_url: asset_url(version, &package.primary_checksum.name),
        sidecar_size: package.primary_checksum.size as usize,
        sidecar_digest: package.primary_checksum.sha256.clone(),
    })
}

fn validate_sidecar(
    candidate: &Candidate,
    bytes: &[u8],
    sha256: impl FnOnce(&[u8]) -> Result<String, UpdateError>,
) -> Result<(), UpdateError> {
    if bytes.len() != candidate.sidecar_size || bytes.len() > MAX_SIDECAR || !bytes.is_ascii() {
        return Err(UpdateError::Integrity);
    }
    if sha256(bytes)? != candidate.sidecar_digest {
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
        RequestKind::Channel if raw == CHANNEL => {}
        RequestKind::Release if url.host_str() == Some("api.github.com") => {
            let Some(version) = raw
                .strip_prefix(TAG_API)
                .and_then(|tag| tag.strip_prefix('v'))
                .and_then(BetaVersion::parse)
            else {
                return Err(UpdateError::UnsafeRedirect);
            };
            if raw != api_url(version) {
                return Err(UpdateError::UnsafeRedirect);
            }
        }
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
            if !matches!(*name, "SHA256-Setup-x64.txt" | "SHA256-Setup-x86.txt")
                || raw != asset_url(version, name)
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
    Channel,
    Release,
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
fn get_checked_metadata(
    transport: &impl Transport,
    url: &str,
    kind: RequestKind,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<u8>, UpdateError> {
    if Instant::now() >= deadline {
        return Err(UpdateError::Timeout);
    }
    validated_request_url(url, kind)?;
    let response = transport.get(url, kind, limit, deadline)?;
    if Instant::now() >= deadline {
        return Err(UpdateError::Timeout);
    }
    match response.status {
        200 => Ok(response.body),
        300..=399 => Err(UpdateError::UnsafeRedirect),
        code => Err(UpdateError::HttpStatus(code)),
    }
}

pub(super) fn check_with(
    transport: &impl Transport,
    current_version: &str,
    platform: Platform,
) -> Result<Option<UpdateInfo>, UpdateError> {
    if platform == Platform::LinuxX64 {
        // Linux preview has a separate manual update route; this
        // Windows installer channel must never suggest its packages on Linux.
        return Err(UpdateError::UnsupportedPlatform);
    }
    let current = BetaVersion::parse(current_version).ok_or(UpdateError::InvalidCurrentVersion)?;
    let deadline = Instant::now() + TIME_BUDGET;
    let bytes = get_checked_metadata(
        transport,
        CHANNEL,
        RequestKind::Channel,
        MAX_CHANNEL,
        deadline,
    )?;
    let (version, channel) = parse_channel(&bytes)?;
    channel.platforms.for_platform(platform)?;
    // Confirm the exact published tag rather than relying on a page of recent
    // GitHub releases (a prerelease cannot be GitHub's "latest" stable release).
    let metadata = get_checked_metadata(
        transport,
        &api_url(version),
        RequestKind::Release,
        MAX_METADATA,
        deadline,
    )?;
    let candidate = select_candidate(&metadata, version, &channel, platform)?;
    let mut url = candidate.sidecar_url.clone();
    for redirect in 0..=MAX_REDIRECTS {
        if Instant::now() >= deadline {
            return Err(UpdateError::Timeout);
        }
        validated_request_url(&url, RequestKind::Sidecar)?;
        let response = transport.get(&url, RequestKind::Sidecar, MAX_SIDECAR, deadline)?;
        if Instant::now() >= deadline {
            return Err(UpdateError::Timeout);
        }
        match response.status {
            200 => {
                validate_sidecar(&candidate, &response.body, |bytes| transport.sha256(bytes))?;
                // A development version may be ahead of the published channel.
                // Report this only after real release metadata and the sidecar
                // have been verified; never offer an older installer.
                if version < current {
                    return Err(UpdateError::StaleChannel);
                }
                return Ok((version > current).then_some(candidate.update));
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
