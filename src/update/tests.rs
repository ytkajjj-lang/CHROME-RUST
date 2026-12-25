use super::*;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::VecDeque;

const EXE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SIDE_HASH: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
fn exe_name(version: &str, arch: &str) -> String {
    format!("Chrome-Rust-CEF-{version}-Setup-{arch}.exe")
}
fn side_bytes(version: &str, arch: &str) -> Vec<u8> {
    format!("{EXE_HASH}  {}\n", exe_name(version, arch)).into_bytes()
}
fn asset(version: &str, name: &str, size: u64, digest: Option<&str>) -> Value {
    json!({"name":name,"size":size,"state":"uploaded","digest":digest.map(|d|format!("sha256:{d}")),"browser_download_url":format!("{RELEASE_ROOT}/download/v{version}/{name}")})
}
fn release(version: &str, arch: &str, legacy: bool) -> Value {
    let side = if legacy {
        "SHA256-Setup.txt"
    } else if arch == "x64" {
        "SHA256-Setup-x64.txt"
    } else {
        "SHA256-Setup-x86.txt"
    };
    json!({"tag_name":format!("v{version}"),"html_url":format!("{RELEASE_ROOT}/tag/v{version}"),"draft":false,"prerelease":true,
    "assets":[asset(version,&exe_name(version,arch),400_000_000,Some(EXE_HASH)),asset(version,side,side_bytes(version,arch).len() as u64,Some(SIDE_HASH))]})
}
fn metadata(releases: Vec<Value>) -> Vec<u8> {
    serde_json::to_vec(&releases).unwrap()
}
fn current() -> BetaVersion {
    BetaVersion::parse("0.1.0-beta.4").unwrap()
}
fn chosen(releases: Vec<Value>, arch: Architecture) -> Result<Option<Candidate>, UpdateError> {
    select_candidate(&metadata(releases), current(), arch)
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
    assert!(BetaVersion::parse("0.1.0-beta.10").unwrap() > current());
    assert!(
        BetaVersion::parse("0.2.0-beta.1").unwrap() > BetaVersion::parse("0.1.0-beta.999").unwrap()
    );
    assert!(BetaVersion::parse("0.0.99-beta.999").unwrap() < current());
}
#[test]
fn highest_newer_beta_only_and_matching_architecture() {
    let mut draft = release("0.1.0-beta.99", "x64", false);
    draft["draft"] = json!(true);
    let mut stable = release("0.2.0-beta.1", "x64", false);
    stable["prerelease"] = json!(false);
    let selected = chosen(
        vec![
            release("0.1.0-beta.5", "x64", false),
            release("0.1.0-beta.10", "x64", false),
            release("0.1.0-beta.11", "x86", false),
            draft,
            stable,
            release("0.1.0-beta.4", "x64", false),
            release("0.1.0-beta.3", "x64", true),
        ],
        Architecture::X64,
    )
    .unwrap()
    .unwrap();
    assert_eq!(selected.update.version, "0.1.0-beta.10");
    assert_eq!(selected.update.asset_name, exe_name("0.1.0-beta.10", "x64"));
    let x86 = chosen(
        vec![
            release("0.1.0-beta.11", "x64", false),
            release("0.1.0-beta.10", "x86", false),
        ],
        Architecture::X86,
    )
    .unwrap()
    .unwrap();
    assert_eq!(x86.update.asset_name, exe_name("0.1.0-beta.10", "x86"));
    assert!(
        chosen(
            vec![
                release("0.1.0-beta.3", "x64", true),
                release("0.1.0-beta.4", "x64", false),
                release("0.1.0-beta.5", "x86", false)
            ],
            Architecture::X64
        )
        .unwrap()
        .is_none()
    );
}
#[test]
fn exact_repo_release_and_asset_paths_only() {
    for url in [
        "https://github.com/elsewhere/CHROME-RUST/releases/tag/v0.1.0-beta.5",
        "https://github.com/ytkajjj-lang/CHROME-RUST/releases/tag/v0.1.0-beta.5?x=1",
        "https://github.com.evil.example/ytkajjj-lang/CHROME-RUST/releases/tag/v0.1.0-beta.5",
        "http://github.com/ytkajjj-lang/CHROME-RUST/releases/tag/v0.1.0-beta.5",
    ] {
        let mut r = release("0.1.0-beta.5", "x64", false);
        r["html_url"] = json!(url);
        assert_eq!(
            chosen(vec![r], Architecture::X64).err(),
            Some(UpdateError::InvalidMetadata)
        );
    }
    for index in 0..2 {
        let mut r = release("0.1.0-beta.5", "x64", false);
        r["assets"][index]["browser_download_url"] = json!("https://example.invalid/asset");
        assert_eq!(
            chosen(vec![r], Architecture::X64).err(),
            Some(UpdateError::Integrity)
        );
    }
}
#[test]
fn hashes_missing_wrong_and_duplicates_fail_closed() {
    let good = release("0.1.0-beta.5", "x64", false);
    for hash in [
        json!(null),
        json!("sha1:abc"),
        json!("sha256:abc"),
        json!("sha256:gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg"),
    ] {
        let mut r = good.clone();
        r["assets"][0]["digest"] = hash;
        assert_eq!(
            chosen(vec![r], Architecture::X64).err(),
            Some(UpdateError::Integrity)
        );
    }
    let mut bad = good.clone();
    bad["assets"][0]["state"] = json!("new");
    assert_eq!(
        chosen(vec![bad], Architecture::X64).err(),
        Some(UpdateError::Integrity)
    );
    let mut dup = good.clone();
    dup["assets"]
        .as_array_mut()
        .unwrap()
        .push(good["assets"][0].clone());
    assert_eq!(
        chosen(vec![dup], Architecture::X64).err(),
        Some(UpdateError::AmbiguousRelease)
    );
    let mut dup = good.clone();
    dup["assets"].as_array_mut().unwrap().push(asset(
        "0.1.0-beta.5",
        "SHA256-Setup.txt",
        100,
        None,
    ));
    assert_eq!(
        chosen(vec![dup], Architecture::X64).err(),
        Some(UpdateError::AmbiguousRelease)
    );
    assert_eq!(
        chosen(vec![good.clone(), good.clone()], Architecture::X64).err(),
        Some(UpdateError::AmbiguousRelease)
    );
    let mut no_side = good.clone();
    no_side["assets"].as_array_mut().unwrap().pop();
    assert_eq!(
        chosen(vec![no_side], Architecture::X64).err(),
        Some(UpdateError::Integrity)
    );
    assert!(
        chosen(
            vec![release("0.1.0-beta.5", "x64", true)],
            Architecture::X64
        )
        .unwrap()
        .is_some()
    );
    let mut wrong_arch_side = release("0.1.0-beta.5", "x86", false);
    wrong_arch_side["assets"][1]["name"] = json!("SHA256-Setup.txt");
    assert_eq!(
        chosen(vec![wrong_arch_side], Architecture::X86).err(),
        Some(UpdateError::Integrity)
    );
}
#[test]
fn sidecar_exact_filename_line_hash_size_and_optional_digest() {
    let mut candidate = chosen(
        vec![release("0.1.0-beta.5", "x64", false)],
        Architecture::X64,
    )
    .unwrap()
    .unwrap();
    let side = side_bytes("0.1.0-beta.5", "x64");
    assert!(validate_sidecar(&candidate, &side, |_| Ok(SIDE_HASH.to_owned())).is_ok());
    assert_eq!(
        validate_sidecar(&candidate, &side, |_| Ok(EXE_HASH.to_owned())),
        Err(UpdateError::Integrity)
    );
    // Change API size to the incorrect content length so parsing itself is tested.
    let filename = exe_name("0.1.0-beta.5", "x64");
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
    candidate.sidecar_digest = None;
    assert!(
        validate_sidecar(&candidate, crlf.as_bytes(), |_| panic!(
            "no API sidecar digest"
        ))
        .is_ok()
    );
}
#[test]
fn redirect_only_exact_https_release_asset_host_and_path() {
    let good = "https://release-assets.githubusercontent.com/github-production-release-asset/42/x?sig=abc%2Fdef";
    assert_eq!(redirect_target(good).as_deref(), Ok(good));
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
        redirect_target(&format!("{good}{}", "a".repeat(MAX_LOCATION))),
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
        _kind: RequestKind,
        limit: usize,
        deadline: Instant,
    ) -> Result<Response, UpdateError> {
        assert!(Instant::now() < deadline);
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
#[test]
fn workflow_touches_only_metadata_and_sidecar_never_installer() {
    let version = "0.1.0-beta.5";
    let cdn = "https://release-assets.githubusercontent.com/github-production-release-asset/42/x?sig=test";
    let transport = Fake::new(vec![
        response(200, metadata(vec![release(version, "x64", false)]), None),
        response(302, vec![], Some(cdn)),
        response(200, side_bytes(version, "x64"), None),
    ]);
    let info = check_with(&transport, "0.1.0-beta.4", Architecture::X64)
        .unwrap()
        .unwrap();
    assert_eq!(info.version, version);
    assert_eq!(info.sha256, EXE_HASH);
    assert_eq!(info.asset_name, exe_name(version, "x64"));
    assert_eq!(
        *transport.requests.borrow(),
        vec![
            (API.to_owned(), MAX_METADATA),
            (
                format!("{RELEASE_ROOT}/download/v{version}/SHA256-Setup-x64.txt"),
                MAX_SIDECAR
            ),
            (cdn.to_owned(), MAX_SIDECAR)
        ]
    );
}
#[test]
fn workflow_rejects_metadata_redirect_unsafe_cdn_excess_redirects_and_bad_status() {
    let version = "0.1.0-beta.5";
    let cdn = "https://release-assets.githubusercontent.com/github-production-release-asset/42/x";
    let metadata_body = || metadata(vec![release(version, "x64", false)]);
    for (responses, error, request_count) in [
        (
            vec![response(302, vec![], Some(cdn))],
            UpdateError::UnsafeRedirect,
            1,
        ),
        (
            vec![response(403, vec![], None)],
            UpdateError::HttpStatus(403),
            1,
        ),
        (
            vec![
                response(200, metadata_body(), None),
                response(302, vec![], Some("https://evil.example/x")),
            ],
            UpdateError::UnsafeRedirect,
            2,
        ),
        (
            vec![
                response(200, metadata_body(), None),
                response(302, vec![], Some(cdn)),
                response(302, vec![], Some(cdn)),
                response(302, vec![], Some(cdn)),
            ],
            UpdateError::UnsafeRedirect,
            4,
        ),
        (
            vec![
                response(200, metadata_body(), None),
                response(404, vec![], None),
            ],
            UpdateError::HttpStatus(404),
            2,
        ),
    ] {
        let transport = Fake::new(responses);
        assert_eq!(
            check_with(&transport, "0.1.0-beta.4", Architecture::X64),
            Err(error)
        );
        assert_eq!(transport.requests.borrow().len(), request_count);
    }
}
#[test]
fn bounds_malformed_json_and_invalid_current_do_not_trigger_asset_fetch() {
    let transport = Fake::new(vec![]);
    assert_eq!(
        check_with(&transport, "0.1.0", Architecture::X64),
        Err(UpdateError::InvalidCurrentVersion)
    );
    assert!(transport.requests.borrow().is_empty());
    let transport = Fake::new(vec![response(200, vec![b'a'; MAX_METADATA + 1], None)]);
    assert_eq!(
        check_with(&transport, "0.1.0-beta.4", Architecture::X64),
        Err(UpdateError::ResponseTooLarge)
    );
    let transport = Fake::new(vec![response(200, b"not-json".to_vec(), None)]);
    assert_eq!(
        check_with(&transport, "0.1.0-beta.4", Architecture::X64),
        Err(UpdateError::InvalidMetadata)
    );
    let transport = Fake::new(vec![response(
        200,
        metadata(vec![release("0.1.0-beta.4", "x64", false)]),
        None,
    )]);
    assert_eq!(
        check_with(&transport, "0.1.0-beta.4", Architecture::X64),
        Ok(None)
    );
    assert_eq!(transport.requests.borrow().len(), 1);
}

#[test]
fn exact_parsed_download_route_denies_traversal_and_installer_requests() {
    for side in [
        "SHA256-Setup.txt",
        "SHA256-Setup-x64.txt",
        "SHA256-Setup-x86.txt",
    ] {
        let url = format!("{RELEASE_ROOT}/download/v0.1.0-beta.5/{side}");
        assert!(validated_request_url(&url, RequestKind::Sidecar).is_ok());
    }
    for suffix in [
        "v0.1.0-beta.5/../../other/SHA256-Setup.txt",
        "v0.1.0-beta.5/%2e%2e/%2e%2e/other/SHA256-Setup.txt",
        "v0.1.0-beta.5/./SHA256-Setup.txt",
        "v0.1.0-beta.5/SHA256-Setup.txt?x=1",
        "0.1.0-beta.5/SHA256-Setup.txt",
        "v0.1.0-beta.05/SHA256-Setup.txt",
        "v0.1.0-rc.5/SHA256-Setup.txt",
        "v0.1.0-beta.5/Chrome-Rust-CEF-0.1.0-beta.5-Setup-x64.exe",
        "v0.1.0-beta.5/SHA256-Setup-arm64.txt",
    ] {
        let url = format!("{RELEASE_ROOT}/download/{suffix}");
        assert_eq!(
            validated_request_url(&url, RequestKind::Sidecar),
            Err(UpdateError::UnsafeRedirect)
        );
    }
    assert_eq!(
        validated_request_url(
            "https://github.com/elsewhere/CHROME-RUST/releases/download/v0.1.0-beta.5/SHA256-Setup.txt",
            RequestKind::Sidecar
        ),
        Err(UpdateError::UnsafeRedirect)
    );
    assert!(validated_request_url(API, RequestKind::Metadata).is_ok());
    assert_eq!(
        validated_request_url(&format!("{API}&page=2"), RequestKind::Metadata),
        Err(UpdateError::UnsafeRedirect)
    );
}
