//! Conservative browser resource policy. Unknown media state is never silence.
//! Lazy restoration and explicit user-consented unload are safe; automatic
//! discarding arbitrary CEF tabs could interrupt audio, forms and calls.

use crate::lifecycle::Key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnloadDecision {
    LastTab,
    DownloadProtected,
    NotLoaded,
    NeedsConsent,
}

pub fn manual_unload(tab_count: usize, active_download: bool, loaded: bool) -> UnloadDecision {
    if tab_count < 2 {
        UnloadDecision::LastTab
    } else if active_download {
        UnloadDecision::DownloadProtected
    } else if !loaded {
        UnloadDecision::NotLoaded
    } else {
        UnloadDecision::NeedsConsent
    }
}

/// Binds explicit consent to one exact live generation and CEF object. Native
/// dialogs and tab switches may run nested event loops; an earlier eligibility
/// check is not sufficient. Recheck after consent and immediately before close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnloadConsent {
    key: Key,
    browser_id: i32,
}
impl UnloadConsent {
    pub fn new(key: Key, browser_id: i32) -> Self {
        Self { key, browser_id }
    }

    pub fn revalidate(
        &self,
        key: Option<Key>,
        live_browser: Option<i32>,
        tab_count: usize,
        active_download: bool,
    ) -> Result<(), UnloadDecision> {
        let exact = key == Some(self.key) && live_browser == Some(self.browser_id);
        match manual_unload(tab_count, active_download, exact) {
            UnloadDecision::NeedsConsent => Ok(()),
            protected => Err(protected),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_states_never_offer_unload() {
        for count in 0..5 {
            for active_download in [false, true] {
                for loaded in [false, true] {
                    let result = manual_unload(count, active_download, loaded);
                    assert_eq!(
                        result == UnloadDecision::NeedsConsent,
                        count >= 2 && !active_download && loaded
                    );
                }
            }
        }
    }
    #[test]
    fn consent_is_invalidated_by_new_generation_browser_or_download() {
        let key = Key {
            tab_id: 7,
            generation: 4,
        };
        let consent = UnloadConsent::new(key, 17);
        let keys = [
            None,
            Some(key),
            Some(Key {
                generation: 5,
                ..key
            }),
            Some(Key { tab_id: 8, ..key }),
        ];
        for current in keys {
            for browser in [None, Some(17), Some(18)] {
                for count in 0..4 {
                    for download in [false, true] {
                        assert_eq!(
                            consent
                                .revalidate(current, browser, count, download)
                                .is_ok(),
                            current == Some(key) && browser == Some(17) && count >= 2 && !download
                        );
                    }
                }
            }
        }
        assert_eq!(
            consent.revalidate(Some(key), Some(17), 3, true),
            Err(UnloadDecision::DownloadProtected)
        );
    }
}
