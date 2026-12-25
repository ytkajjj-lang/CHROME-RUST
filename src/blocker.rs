use crate::navigation::{exact_host, host_of};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::{Arc, RwLock};

const DEFAULT_RULES: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "adservice.google.com",
];
const MAX_RULES: usize = 512;

#[derive(Clone)]
pub struct Blocker(Arc<RwLock<Rules>>);
struct Rules {
    enabled: bool,
    domains: BTreeSet<String>,
    exceptions: BTreeSet<String>,
}

impl Blocker {
    pub fn load(profile: &Path) -> Self {
        let mut domains: BTreeSet<String> = DEFAULT_RULES.iter().map(|s| s.to_string()).collect();
        if let Ok(file) = File::open(profile.join("adblock-domains.txt"))
            && file.metadata().is_ok_and(|m| m.len() <= 65536)
        {
            for line in BufReader::new(file).lines().take(MAX_RULES) {
                let Ok(line) = line else { break };
                let text = line.split('#').next().unwrap_or("").trim();
                if domains.len() >= MAX_RULES {
                    break;
                }
                if let Some(domain) = domain_rule(text) {
                    domains.insert(domain);
                }
            }
        }
        Self(Arc::new(RwLock::new(Rules {
            enabled: false,
            domains,
            exceptions: BTreeSet::new(),
        })))
    }
    pub fn configure(&self, enabled: bool, exceptions: &[String]) {
        let Ok(mut rules) = self.0.write() else {
            return;
        };
        rules.enabled = enabled;
        rules.exceptions = exceptions
            .iter()
            .filter_map(|s| exact_host(s))
            .take(1024)
            .collect();
    }
    pub fn is_enabled(&self) -> bool {
        self.0.read().is_ok_and(|r| r.enabled)
    }
    pub fn should_block(&self, request_uri: &str, page_uri: &str) -> bool {
        let page = host_of(page_uri);
        self.should_block_host(request_uri, page.as_deref())
    }
    /// IO callback receives the normalized main-page host (computed once on
    /// navigation), not the full URL to parse for every candidate request.
    pub(crate) fn should_block_host(&self, request_uri: &str, page: Option<&str>) -> bool {
        let Ok(rules) = self.0.read() else {
            return false;
        };
        if !rules.enabled {
            return false;
        }
        let (Some(request), Some(page)) = (host_of(request_uri), page) else {
            return false;
        };
        if request == page || rules.exceptions.contains(page) {
            return false;
        }
        matches_domain(&rules.domains, &request)
    }
}
fn matches_domain(domains: &BTreeSet<String>, request: &str) -> bool {
    // Exact match or a suffix after a literal label boundary. The former
    // linear scan visited up to 512 rules per resource. Number of lookups is
    // now bounded by labels in the request, independent of rule count.
    domains.contains(request)
        || request
            .match_indices('.')
            .any(|(i, _)| domains.contains(&request[i + 1..]))
}

fn domain_rule(raw: &str) -> Option<String> {
    let v = raw.trim_end_matches('.').to_ascii_lowercase();
    if v.len() > 253
        || !v.contains('.')
        || !v.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    Some(v)
}
#[cfg(test)]
mod tests {
    #[test]
    fn suffix_lookup_equals_original_rule_scan() {
        use super::*;
        let rules: BTreeSet<_> = (0..512).map(|i| format!("ad{i}.example.test")).collect();
        for i in 0..600 {
            for request in [
                format!("ad{i}.example.test"),
                format!("a.b.ad{i}.example.test"),
                format!("notad{i}.example.test"),
                format!("ad{i}.example.test.other"),
            ] {
                let old = rules.iter().any(|d| {
                    request == *d || request.strip_suffix(d).is_some_and(|p| p.ends_with('.'))
                });
                assert_eq!(matches_domain(&rules, &request), old);
                assert!(request.match_indices('.').count() + 1 < 8);
            }
        }
    }
    use super::*;
    fn b() -> Blocker {
        Blocker(Arc::new(RwLock::new(Rules {
            enabled: false,
            domains: ["ads.example.invalid".into()].into_iter().collect(),
            exceptions: BTreeSet::new(),
        })))
    }
    #[test]
    fn disabled_and_site_exceptions_are_respected() {
        let b = b();
        let req = "https://ads.example.invalid/a";
        let page = "https://site.test/";
        assert!(!b.should_block(req, page));
        b.configure(true, &[]);
        assert!(b.should_block(req, page));
        b.configure(true, &["site.test".into()]);
        assert!(!b.should_block(req, page));
        assert!(b.should_block(req, "https://sub.site.test/"));
        b.configure(true, &["localhost".into()]);
        assert!(!b.should_block(req, "http://localhost:8080/"));
    }
    #[test]
    fn only_domain_boundary_and_third_party() {
        let b = b();
        b.configure(true, &[]);
        let page = "https://site.test/";
        assert!(b.should_block("https://sub.ads.example.invalid/a", page));
        assert!(!b.should_block("https://notads.example.invalid/a", page));
        assert!(!b.should_block("https://ads.example.invalid.evil.test/", page));
        assert!(!b.should_block(
            "https://ads.example.invalid/a",
            "https://ads.example.invalid/"
        ));
        assert!(!b.should_block("https://ads.example.invalid/a", "about:blank"));
        assert!(domain_rule("http://x.test").is_none());
    }
}
