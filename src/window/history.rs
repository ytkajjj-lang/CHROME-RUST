//! History presentation is derived from already-redacted URLs, never arbitrary page titles.
const VISIBLE_LIMIT: usize = 200;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HistoryRow {
    pub url: String,
    pub caption: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HistoryRows {
    pub total: usize,
    pub rows: Vec<HistoryRow>,
}
pub(super) fn present(rows: &[(String, String)]) -> HistoryRows {
    let mut result = HistoryRows {
        total: 0,
        rows: Vec::new(),
    };
    for (_, raw) in rows {
        let Ok(parsed) = url::Url::parse(raw) else {
            continue;
        };
        // The host model performs full redaction. Reject unexpected unredacted input
        // rather than displaying a query, fragment, credentials or unsupported scheme.
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            continue;
        }
        let Some(host) = parsed.host_str() else {
            continue;
        };
        result.total += 1;
        if result.rows.len() >= VISIBLE_LIMIT {
            continue;
        }
        let port = parsed.port().map_or_else(String::new, |p| format!(":{p}"));
        let caption = format!("{}://{host}{port}{}", parsed.scheme(), parsed.path());
        result.rows.push(HistoryRow {
            url: raw.clone(),
            caption,
        });
    }
    result
}
impl HistoryRows {
    pub(super) fn summary(&self) -> String {
        if self.total > self.rows.len() {
            format!("Последние {} из {}", self.rows.len(), self.total)
        } else {
            format!("Записей: {}", self.total)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_labels_are_redacted_and_preserve_exact_click_identity() {
        let rows = vec![
            (
                "private title".into(),
                "https://example.invalid:8443/path".into(),
            ),
            (
                "ignored".into(),
                "https://example.invalid/?query=ignored".into(),
            ),
            ("ignored".into(), "https://example.invalid/#fragment".into()),
            ("ignored".into(), "https://example.invalid/other".into()),
        ];
        let p = present(&rows);
        assert_eq!(p.total, 2);
        assert_eq!(
            p.rows[0],
            HistoryRow {
                url: rows[0].1.clone(),
                caption: "https://example.invalid:8443/path".into()
            }
        );
        assert_eq!(p.rows[1].url, rows[3].1);
        assert!(!p.rows[0].caption.contains("private"));
        assert_eq!(p.summary(), "Записей: 2");
    }
    #[test]
    fn history_caps_widget_rows_but_reports_total() {
        let rows = (0..500)
            .map(|i| (String::new(), format!("https://example.invalid/{i}")))
            .collect::<Vec<_>>();
        let p = present(&rows);
        assert_eq!(p.total, 500);
        assert_eq!(p.rows.len(), 200);
        assert_eq!(p.rows[0].url, rows[0].1);
        assert_eq!(p.rows[199].url, rows[199].1);
        assert_eq!(p.summary(), "Последние 200 из 500");
    }
    #[test]
    fn scheme_is_visible_and_action_url_remains_exact() {
        let input = vec![
            (String::new(), "http://example.invalid/a".into()),
            (String::new(), "https://example.invalid/a".into()),
        ];
        let p = present(&input);
        assert_ne!(p.rows[0].caption, p.rows[1].caption);
        assert_ne!(p.rows[0].url, p.rows[1].url);
    }
}
