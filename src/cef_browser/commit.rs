//! Conservative successful navigation proof. This is intentionally not an
//! address-bar or title heuristic: failed, aborted, download-only and
//! same-document events without a successful main-frame load are omitted.

#[derive(Default)]
pub(super) struct CommitProof {
    armed: bool,
    failed: bool,
    candidate: Option<String>,
}

impl CommitProof {
    pub(super) fn begin(&mut self, allowed: bool) {
        self.armed = allowed;
        self.failed = !allowed;
        self.candidate = None;
    }

    pub(super) fn fail(&mut self) {
        self.failed = true;
        self.candidate = None;
    }

    /// The caller checks HTTP(S), valid URL, no credentials, and exact
    /// main frame. Require a content response rather than an intermediate
    /// redirect, download-only, error, or no-content response.
    pub(super) fn loaded(&mut self, url: Option<String>, status: i32) {
        self.candidate = if self.armed
            && !self.failed
            && (matches!(status, 200..=299) && !matches!(status, 204 | 205) || status == 304)
        {
            url
        } else {
            None
        };
    }

    /// OnLoadingStateChange(false) follows frame end/error callbacks. Check the
    /// actual current main-frame URL again and consume the evidence once.
    pub(super) fn finish(&mut self, actual_url: Option<&str>, success: bool) -> Option<String> {
        let candidate = self.candidate.take();
        let proved = self.armed && !self.failed && success;
        self.armed = false;
        self.failed = false;
        candidate.filter(|url| proved && Some(url.as_str()) == actual_url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "https://example.test/one";
    const OTHER: &str = "https://example.test/two";

    #[test]
    fn successful_final_load_consumed_only_once() {
        let mut proof = CommitProof::default();
        for status in [200, 201, 206, 304] {
            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), status);
            assert_eq!(proof.finish(Some(URL), true).as_deref(), Some(URL));
            assert_eq!(proof.finish(Some(URL), true), None);
        }
    }

    #[test]
    fn rejects_error_no_content_download_redirect_and_stale_url() {
        for status in [-1, 0, 100, 204, 205, 301, 302, 307, 400, 404, 500] {
            let mut proof = CommitProof::default();
            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), status);
            assert_eq!(proof.finish(Some(URL), true), None, "{status}");
        }
        for actual in [None, Some(OTHER)] {
            let mut proof = CommitProof::default();
            proof.begin(true);
            proof.loaded(Some(URL.to_owned()), 200);
            assert_eq!(proof.finish(actual, true), None);
        }
        let mut proof = CommitProof::default();
        proof.begin(true);
        proof.loaded(None, 200);
        assert!(proof.finish(Some(URL), true).is_none());
    }

    #[test]
    fn fail_or_new_navigation_invalidates_old_proof() {
        let mut proof = CommitProof::default();
        proof.loaded(Some(URL.to_owned()), 200); // no main-frame begin
        assert!(proof.finish(Some(URL), true).is_none());

        proof.begin(true);
        proof.loaded(Some(URL.to_owned()), 200);
        proof.fail(); // cancellation/error after load end
        proof.loaded(Some(URL.to_owned()), 200); // no recovery without new begin
        assert!(proof.finish(Some(URL), true).is_none());

        proof.begin(true);
        proof.loaded(Some(URL.to_owned()), 200);
        assert!(proof.finish(Some(URL), false).is_none());

        proof.begin(true);
        proof.loaded(Some(URL.to_owned()), 200);
        proof.begin(true);
        assert!(proof.finish(Some(URL), true).is_none());

        proof.begin(false); // blocked navigation
        proof.loaded(Some(URL.to_owned()), 200);
        assert!(proof.finish(Some(URL), true).is_none());
    }
}
