use super::*;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::VecDeque;

const EXE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SIDE_HASH: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
const ZIP_HASH: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const CURRENT: &str = "0.1.0-beta.4";
const NEW: &str = "0.1.0-beta.10";
const CDN: &str =
    "https://release-assets.githubusercontent.com/github-production-release-asset/42/x?sig=test";

fn exe_name(version: &str, arch: &str) -> String {
    format!("Chrome-Rust-CEF-{version}-Setup-{arch}.exe")
}
fn side_bytes(version: &str, arch: &str) -> Vec<u8> {
    format!("{EXE_HASH}  {}\n", exe_name(version, arch)).into_bytes()
}
fn package(version: &str, arch: &str) -> Value {
    json!({
        "primary":{"name":exe_name(version, arch),"size":400_000_000,"sha256":EXE_HASH},
        "primary_checksum":{"name":format!("SHA256-Setup-{arch}.txt"),"size":side_bytes(version,arch).len(),"sha256":SIDE_HASH},
        "portable":{"name":format!("Chrome-Rust-CEF-{version}-windows-{arch}.zip"),"size":500_000_000,"sha256":ZIP_HASH},
        "portable_checksum":{"name":format!("SHA256SUMS-{arch}.txt"),"size":111,"sha256":SIDE_HASH},
    })
}
fn channel(version: &str) -> Value {
    json!({"schema":1,"version": version,"platforms": {
        "windows-x64": package(version, "x64"),
        "windows-x86": package(version, "x86")
    }})
}
fn release(channel: &Value) -> Value {
    let version = channel["version"].as_str().unwrap();
    let mut assets = Vec::new();
    for package in channel["platforms"].as_object().unwrap().values() {
        for pinned in package.as_object().unwrap().values() {
            let name = pinned["name"].as_str().unwrap();
            let sha256 = pinned["sha256"].as_str().unwrap();
            assets.push(json!({"name":name,"size":pinned["size"],"state":"uploaded","digest":format!("sha256:{sha256}"),"browser_download_url":format!("{RELEASE_ROOT}/download/v{version}/{name}")}));
        }
    }
    json!({"tag_name":format!("v{version}"),"html_url":format!("{RELEASE_ROOT}/tag/v{version}"),"draft":false,"prerelease":true,"assets":assets})
}
fn encoded(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}
fn choose(chan: &Value, rel: &Value, platform: Platform) -> Result<Candidate, UpdateError> {
    let (version, chan) = parse_channel(&encoded(chan))?;
    select_candidate(&encoded(rel), version, &chan, platform)
}

#[test]
fn strict_beta_semver_numeric_order_not_string_order() {
    for value in [
        "v0.1.0-beta.4",
        "0.1.0",
        "0.1.0-rc.4",
        "0.1.0-alpha.4",
        "00.1.0-beta.4",
        "0.01.0-beta.4",
        "0.1.0-beta.04",
        "0.1.0-beta.-1",
        "0.1.0-beta.4+test",
        "0.1.0-beta.4 ",
        "0.1.0-beta.",
        "0.1-beta.4",
        "0.1.0.0-beta.4",
        "0.1.0-beta.4294967296",
    ] {
        assert!(BetaVersion::parse(value).is_none(), "{value}");
    }
    let current = BetaVersion::parse(CURRENT).unwrap();
    assert!(BetaVersion::parse(NEW).unwrap() > current);
    assert!(
        BetaVersion::parse("0.2.0-beta.1").unwrap() > BetaVersion::parse("0.1.0-beta.999").unwrap()
    );
    assert!(BetaVersion::parse("0.0.99-beta.999").unwrap() < current);
}

#[test]
fn checked_in_public_channel_schema_is_valid() {
    let (version, chan) = parse_channel(include_bytes!("../../release-channel.json")).unwrap();
    assert_eq!(version.to_string(), chan.version);
    assert!(chan.platforms.for_platform(Platform::WindowsX64).is_ok());
    assert!(chan.platforms.for_platform(Platform::WindowsX86).is_ok());
    assert_eq!(
        chan.platforms.for_platform(Platform::LinuxX64).err(),
        Some(UpdateError::UnsupportedPlatform)
    );
}

#[test]
fn invalid_schema_names_sizes_and_digests_fail_closed() {
    let good = channel(NEW);
    for (field, invalid) in [
        ("schema", json!(2)),
        ("version", json!("0.1.0-beta.010")),
        ("platforms", json!({})),
        ("platforms", json!({"windows-arm64":package(NEW,"x64")})),
        ("platforms", json!({"linux-x64":package(NEW,"x64")})),
    ] {
        let mut bad = good.clone();
        bad[field] = invalid;
        assert_eq!(
            parse_channel(&encoded(&bad)).err(),
            Some(UpdateError::InvalidMetadata)
        );
    }
    for (field, invalid) in [
        ("name", json!(exe_name(NEW, "x86"))),
        ("name", json!("../Setup.exe")),
        ("size", json!(0)),
        ("size", json!(MAX_PACKAGE_BYTES + 1)),
        ("sha256", json!(null)),
        ("sha256", json!("sha1:abc")),
        ("sha256", json!(EXE_HASH.to_uppercase())),
    ] {
        let mut bad = good.clone();
        bad["platforms"]["windows-x64"]["primary"][field] = invalid;
        assert_eq!(
            parse_channel(&encoded(&bad)).err(),
            Some(UpdateError::InvalidMetadata)
        );
    }
    let duplicate = format!(r#"{{"schema":1,"schema":1,"version":"{NEW}","platforms":{{}}}}"#);
    assert_eq!(
        parse_channel(duplicate.as_bytes()).err(),
        Some(UpdateError::InvalidMetadata)
    );
    let mut unknown = good;
    unknown["url"] = json!("https://example.invalid/");
    assert_eq!(
        parse_channel(&encoded(&unknown)).err(),
        Some(UpdateError::InvalidMetadata)
    );
}

#[test]
fn exact_tag_arch_and_all_advertised_assets_must_match() {
    let chan = channel(NEW);
    let rel = release(&chan);
    for (platform, arch) in [(Platform::WindowsX64, "x64"), (Platform::WindowsX86, "x86")] {
        let selected = choose(&chan, &rel, platform).unwrap();
        assert_eq!(selected.update.version, NEW);
        assert_eq!(selected.update.asset_name, exe_name(NEW, arch));
        assert_eq!(selected.update.sha256, EXE_HASH);
    }
    for (field, invalid) in [
        ("tag_name", json!("v0.1.0-beta.11")),
        ("html_url", json!(format!("{RELEASE_ROOT}/tag/v{NEW}?x=1"))),
        ("html_url", json!("https://example.invalid/release")),
        ("draft", json!(true)),
        ("prerelease", json!(false)),
    ] {
        let mut bad = rel.clone();
        bad[field] = invalid;
        assert_eq!(
            choose(&chan, &bad, Platform::WindowsX64).err(),
            Some(UpdateError::InvalidMetadata)
        );
    }
    let asset_count = rel["assets"].as_array().unwrap().len();
    for i in 0..asset_count {
        for (field, invalid) in [
            ("state", json!("new")),
            ("size", json!(0)),
            ("digest", json!(null)),
            (
                "digest",
                json!(format!("sha256:{SIDE_HASH}").replace('a', "0")),
            ),
            (
                "browser_download_url",
                json!("https://example.invalid/asset"),
            ),
        ] {
            let mut bad = rel.clone();
            bad["assets"][i][field] = invalid;
            assert_eq!(
                choose(&chan, &bad, Platform::WindowsX64).err(),
                Some(UpdateError::Integrity)
            );
        }
    }
    let mut duplicate = rel.clone();
    duplicate["assets"]
        .as_array_mut()
        .unwrap()
        .push(rel["assets"][0].clone());
    assert_eq!(
        choose(&chan, &duplicate, Platform::WindowsX64).err(),
        Some(UpdateError::AmbiguousRelease)
    );
    let mut missing = rel;
    missing["assets"].as_array_mut().unwrap().pop();
    assert_eq!(
        choose(&chan, &missing, Platform::WindowsX64).err(),
        Some(UpdateError::Integrity)
    );
}

#[test]
fn sidecar_exact_filename_line_hash_size_and_digest() {
    let chan = channel(NEW);
    let mut candidate = choose(&chan, &release(&chan), Platform::WindowsX64).unwrap();
    let side = side_bytes(NEW, "x64");
    assert!(validate_sidecar(&candidate, &side, |_| Ok(SIDE_HASH.to_owned())).is_ok());
    assert_eq!(
        validate_sidecar(&candidate, &side, |_| Ok(EXE_HASH.to_owned())),
        Err(UpdateError::Integrity)
    );
    let filename = exe_name(NEW, "x64");
    for bad in [
        format!("{EXE_HASH}  wrong.exe\n"),
        format!("{SIDE_HASH}  {filename}\n"),
        format!("{EXE_HASH} {filename}\n"),
        format!("{EXE_HASH}  {filename}\nextra\n"),
        format!("{EXE_HASH}  {filename}"),
        format!("{EXE_HASH}  ../{filename}\n"),
    ] {
        candidate.sidecar_size = bad.len();
        assert_eq!(
            validate_sidecar(&candidate, bad.as_bytes(), |_| Ok(SIDE_HASH.to_owned())),
            Err(UpdateError::Integrity)
        );
    }
    candidate.sidecar_size = side.len() + 1;
    assert_eq!(
        validate_sidecar(&candidate, &side, |_| Ok(SIDE_HASH.to_owned())),
        Err(UpdateError::Integrity)
    );
    let crlf = format!("{EXE_HASH}  {filename}\r\n");
    candidate.sidecar_size = crlf.len();
    assert!(validate_sidecar(&candidate, crlf.as_bytes(), |_| Ok(SIDE_HASH.to_owned())).is_ok());
}

#[test]
fn redirect_only_exact_https_release_asset_host_and_path() {
    assert_eq!(redirect_target(CDN).as_deref(), Ok(CDN));
    for bad in [
        "http://release-assets.githubusercontent.com/github-production-release-asset/a",
        "https://release-assets.githubusercontent.com.evil.example/github-production-release-asset/a",
        "https://evil.example/github-production-release-asset/a",
        "https://user@release-assets.githubusercontent.com/github-production-release-asset/a",
        "https://release-assets.githubusercontent.com:444/github-production-release-asset/a",
        "https://release-assets.githubusercontent.com/not-release/a",
        "https://release-assets.githubusercontent.com/github-production-release-asset/a#fragment",
        "/github-production-release-asset/a",
        "https://github.com/ytkajjj-lang/CHROME-RUST/releases/download/v0.1.0-beta.5/SHA256-Setup-x64.txt",
        "https://release-assets.githubusercontent.com\\@evil.example/github-production-release-asset/a",
    ] {
        assert_eq!(
            redirect_target(bad),
            Err(UpdateError::UnsafeRedirect),
            "{bad}"
        );
    }
    assert_eq!(
        redirect_target(&format!("{CDN}{}", "a".repeat(MAX_LOCATION))),
        Err(UpdateError::UnsafeRedirect)
    );
}
struct Fake {
    responses: RefCell<VecDeque<Result<Response, UpdateError>>>,
    requests: RefCell<Vec<(String, usize)>>,
}
impl Fake {
    fn new(responses: Vec<Response>) -> Self {
        Self {
            responses: RefCell::new(responses.into_iter().map(Ok).collect()),
            requests: RefCell::new(Vec::new()),
        }
    }
}
impl Transport for Fake {
    fn get(
        &self,
        url: &str,
        kind: RequestKind,
        limit: usize,
        deadline: Instant,
    ) -> Result<Response, UpdateError> {
        assert!(Instant::now() < deadline);
        assert!(validated_request_url(url, kind).is_ok());
        self.requests.borrow_mut().push((url.to_owned(), limit));
        self.responses
            .borrow_mut()
            .pop_front()
            .expect("unexpected extra request")
    }
    fn sha256(&self, _bytes: &[u8]) -> Result<String, UpdateError> {
        Ok(SIDE_HASH.to_owned())
    }
}
fn response(status: u16, body: Vec<u8>, location: Option<&str>) -> Response {
    Response {
        status,
        body,
        location: location.map(str::to_owned),
    }
}
fn metadata_responses(version: &str) -> Vec<Response> {
    let chan = channel(version);
    vec![
        response(200, encoded(&chan), None),
        response(200, encoded(&release(&chan)), None),
    ]
}

#[test]
fn workflow_checks_only_fixed_channel_exact_tag_and_sidecar() {
    for (platform, arch) in [(Platform::WindowsX64, "x64"), (Platform::WindowsX86, "x86")] {
        let mut responses = metadata_responses(NEW);
        responses.extend([
            response(302, vec![], Some(CDN)),
            response(200, side_bytes(NEW, arch), None),
        ]);
        let transport = Fake::new(responses);
        let info = check_with(&transport, CURRENT, platform).unwrap().unwrap();
        assert_eq!(info.asset_name, exe_name(NEW, arch));
        assert_eq!(info.version, NEW);
        assert_eq!(info.sha256, EXE_HASH);
        assert_eq!(
            *transport.requests.borrow(),
            vec![
                (CHANNEL.to_owned(), MAX_CHANNEL),
                (format!("{TAG_API}v{NEW}"), MAX_METADATA),
                (
                    format!("{RELEASE_ROOT}/download/v{NEW}/SHA256-Setup-{arch}.txt"),
                    MAX_SIDECAR
                ),
                (CDN.to_owned(), MAX_SIDECAR),
            ]
        );
    }
}

#[test]
fn same_version_verified_older_channel_and_missing_platform_fail_closed() {
    let mut responses = metadata_responses(CURRENT);
    responses.push(response(200, side_bytes(CURRENT, "x64"), None));
    let transport = Fake::new(responses);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Ok(None)
    );
    assert_eq!(transport.requests.borrow().len(), 3);
    let older = "0.1.0-beta.3";
    let mut responses = metadata_responses(older);
    responses.push(response(200, side_bytes(older, "x64"), None));
    let transport = Fake::new(responses);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Err(UpdateError::StaleChannel)
    );
    assert_eq!(transport.requests.borrow().len(), 3);
    let mut chan = channel(NEW);
    chan["platforms"]
        .as_object_mut()
        .unwrap()
        .remove("windows-x64");
    let transport = Fake::new(vec![response(200, encoded(&chan), None)]);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Err(UpdateError::IncompatibleRelease)
    );
    assert_eq!(transport.requests.borrow().len(), 1);
    let transport = Fake::new(vec![]);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::LinuxX64),
        Err(UpdateError::UnsupportedPlatform)
    );
    assert!(transport.requests.borrow().is_empty());
}

#[test]
fn older_channel_is_not_reported_verified_without_matching_release_and_sidecar() {
    let older = "0.1.0-beta.3";
    let mut responses = metadata_responses(older);
    responses.push(response(200, side_bytes(CURRENT, "x64"), None));
    let transport = Fake::new(responses);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Err(UpdateError::Integrity)
    );
    assert_eq!(transport.requests.borrow().len(), 3);
    let mut responses = vec![response(200, encoded(&channel(older)), None)];
    responses.push(response(503, vec![], None));
    let transport = Fake::new(responses);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Err(UpdateError::HttpStatus(503))
    );
    assert_eq!(transport.requests.borrow().len(), 2);
}

#[test]
fn workflow_rejects_redirects_status_timeout_and_oversized_bodies() {
    let transport = Fake::new(vec![]);
    assert_eq!(
        check_with(&transport, "0.1.0", Platform::WindowsX64),
        Err(UpdateError::InvalidCurrentVersion)
    );
    assert!(transport.requests.borrow().is_empty());
    let transport = Fake::new(vec![response(200, vec![b'a'; MAX_CHANNEL + 1], None)]);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Err(UpdateError::ResponseTooLarge)
    );
    let transport = Fake::new(vec![response(200, b"not-json".to_vec(), None)]);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Err(UpdateError::InvalidMetadata)
    );
    let transport = Fake::new(vec![response(302, vec![], Some(CDN))]);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Err(UpdateError::UnsafeRedirect)
    );
    let transport = Fake::new(vec![response(403, vec![], None)]);
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Err(UpdateError::HttpStatus(403))
    );
    let transport = Fake::new(vec![]);
    transport
        .responses
        .borrow_mut()
        .push_back(Err(UpdateError::Timeout));
    assert_eq!(
        check_with(&transport, CURRENT, Platform::WindowsX64),
        Err(UpdateError::Timeout)
    );
    assert_eq!(transport.requests.borrow().len(), 1);
    for (bad, error) in [
        (
            response(302, vec![], Some(CDN)),
            UpdateError::UnsafeRedirect,
        ),
        (response(404, vec![], None), UpdateError::HttpStatus(404)),
        (response(429, vec![], None), UpdateError::HttpStatus(429)),
        (
            response(200, vec![b'a'; MAX_METADATA + 1], None),
            UpdateError::ResponseTooLarge,
        ),
    ] {
        let transport = Fake::new(vec![response(200, encoded(&channel(NEW)), None), bad]);
        assert_eq!(
            check_with(&transport, CURRENT, Platform::WindowsX64),
            Err(error)
        );
        assert_eq!(transport.requests.borrow().len(), 2);
    }
    for (tail, error) in [
        (
            vec![response(302, vec![], Some("https://example.invalid/x"))],
            UpdateError::UnsafeRedirect,
        ),
        (
            vec![
                response(302, vec![], Some(CDN)),
                response(302, vec![], Some(CDN)),
                response(302, vec![], Some(CDN)),
            ],
            UpdateError::UnsafeRedirect,
        ),
        (
            vec![response(404, vec![], None)],
            UpdateError::HttpStatus(404),
        ),
        (
            vec![response(200, b"wrong".to_vec(), None)],
            UpdateError::Integrity,
        ),
    ] {
        let mut responses = metadata_responses(NEW);
        responses.extend(tail);
        let transport = Fake::new(responses);
        assert_eq!(
            check_with(&transport, CURRENT, Platform::WindowsX64),
            Err(error)
        );
    }
}

#[test]
fn exact_parsed_routes_deny_arbitrary_metadata_and_installer_requests() {
    for side in ["SHA256-Setup-x64.txt", "SHA256-Setup-x86.txt"] {
        let url = format!("{RELEASE_ROOT}/download/v{NEW}/{side}");
        assert!(validated_request_url(&url, RequestKind::Sidecar).is_ok());
    }
    for suffix in [
        "v0.1.0-beta.5/../../other/SHA256-Setup-x64.txt",
        "v0.1.0-beta.5/%2e%2e/%2e%2e/other/SHA256-Setup-x64.txt",
        "v0.1.0-beta.5/./SHA256-Setup-x64.txt",
        "v0.1.0-beta.5/SHA256-Setup-x64.txt?x=1",
        "0.1.0-beta.5/SHA256-Setup-x64.txt",
        "v0.1.0-beta.05/SHA256-Setup-x64.txt",
        "v0.1.0-rc.5/SHA256-Setup-x64.txt",
        "v0.1.0-beta.5/Chrome-Rust-CEF-0.1.0-beta.5-Setup-x64.exe",
        "v0.1.0-beta.5/SHA256-Setup-arm64.txt",
    ] {
        let url = format!("{RELEASE_ROOT}/download/{suffix}");
        assert_eq!(
            validated_request_url(&url, RequestKind::Sidecar),
            Err(UpdateError::UnsafeRedirect)
        );
    }
    assert!(validated_request_url(CHANNEL, RequestKind::Channel).is_ok());
    assert_eq!(
        validated_request_url(&format!("{CHANNEL}?x=1"), RequestKind::Channel),
        Err(UpdateError::UnsafeRedirect)
    );
    assert!(validated_request_url(&format!("{TAG_API}v{NEW}"), RequestKind::Release).is_ok());
    for tail in [
        "v0.1.0-beta.05",
        "v0.1.0-beta.5?x=1",
        "v0.1.0-beta.5/other",
        "v0.1.0-beta.5#fragment",
        "v0.1.0-beta.5%2fother",
    ] {
        assert_eq!(
            validated_request_url(&format!("{TAG_API}{tail}"), RequestKind::Release),
            Err(UpdateError::UnsafeRedirect)
        );
    }
}
