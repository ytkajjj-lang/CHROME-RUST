//! Conservative browser resource policy. Unknown media state is never silence.
//! Lazy restoration and explicit user-consented unload are safe; automatic
//! discarding arbitrary CEF tabs could interrupt audio, forms and calls.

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
}
