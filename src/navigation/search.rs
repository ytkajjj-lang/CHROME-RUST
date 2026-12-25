//! Search is a pure, explicit GET URL construction step. Provider selection
//! never contacts the network. The same ordered form specification drives the
//! native address bar and the script-free local renderer home.
use super::{explicit_scheme, looks_like_file_path};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashSet;
use url::{Host, Url};

pub const MAX_SEARCH_TEMPLATE_BYTES: usize = 2048;
pub const MAX_SEARCH_QUERY_UNITS: usize = 1024;
const YANDEX: &str = "https://ya.ru/search/?text={query}";
const GOOGLE: &str = "https://www.google.com/search?q={query}";
const DUCKDUCKGO: &str = "https://duckduckgo.com/?q={query}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchError(&'static str);
impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for SearchError {}
fn template_error() -> SearchError {
    SearchError(
        "Нужен адрес HTTPS с доменным именем и одним параметром {query}; без учётных данных, локального адреса и фрагмента.",
    )
}

/// Private representation: neither UI nor unchecked serde can construct a
/// custom provider that skips the validator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchTemplate {
    raw: String,
    form: SearchForm,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchForm {
    pub action: String,
    pub origin: String,
    pub host: String,
    pub fields: Vec<SearchField>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchField {
    Query { name: String },
    Fixed { name: String, value: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchProvider {
    #[default]
    Yandex,
    Google,
    DuckDuckGo,
    Custom(SearchTemplate),
}
impl SearchProvider {
    pub fn custom(template: &str) -> Result<Self, SearchError> {
        Ok(Self::Custom(SearchTemplate::parse(template)?))
    }
    pub fn template(&self) -> &str {
        match self {
            Self::Yandex => YANDEX,
            Self::Google => GOOGLE,
            Self::DuckDuckGo => DUCKDUCKGO,
            Self::Custom(t) => &t.raw,
        }
    }
    pub fn host(&self) -> &str {
        match self {
            Self::Yandex => "ya.ru",
            Self::Google => "www.google.com",
            Self::DuckDuckGo => "duckduckgo.com",
            Self::Custom(t) => &t.form.host,
        }
    }
    pub fn form(&self) -> SearchForm {
        match self {
            Self::Custom(t) => t.form.clone(),
            _ => {
                SearchTemplate::parse(self.template())
                    .expect("fixed provider is valid")
                    .form
            }
        }
    }
    /// Constructs an external URL only for ordinary explicit search text. A
    /// local/UNC path or unknown scheme is not transformed into a search query.
    pub fn search_url(&self, query: &str) -> Result<String, SearchError> {
        let trimmed = query.trim();
        if query.chars().any(char::is_control)
            || trimmed.encode_utf16().count() > MAX_SEARCH_QUERY_UNITS
        {
            return Err(SearchError("Недопустимый или слишком длинный запрос."));
        }
        if looks_like_file_path(trimmed)
            || trimmed.contains('/')
            || explicit_scheme(trimmed).is_some()
        {
            return Err(SearchError(
                "Пути к файлам и адреса не передаются поисковику. Используйте адресную строку для сайтов.",
            ));
        }
        Ok(self.form().url_for_query(query))
    }
}
impl SearchForm {
    // Only the validated private provider's form is ever used for navigation.
    fn url_for_query(&self, query: &str) -> String {
        let mut url = Url::parse(&self.action).expect("validated action");
        let mut pairs = url.query_pairs_mut();
        for field in &self.fields {
            match field {
                SearchField::Query { name } => pairs.append_pair(name, query),
                SearchField::Fixed { name, value } => pairs.append_pair(name, value),
            };
        }
        pairs.finish();
        drop(pairs);
        url.into()
    }
}
impl SearchTemplate {
    fn parse(raw: &str) -> Result<Self, SearchError> {
        if raw.len() > MAX_SEARCH_TEMPLATE_BYTES
            || raw.trim() != raw
            || !raw.starts_with("https://")
            || raw.matches("{query}").count() != 1
            || raw.chars().any(|c| c.is_control() || c.is_whitespace())
            || raw.contains(['\\', '#', '"', '\'', '<', '>'])
        {
            return Err(template_error());
        }
        let (action, params) = raw.split_once('?').ok_or_else(template_error)?;
        if action.contains(['{', '}']) {
            return Err(template_error());
        }
        let url = super::parse_http_url(action).ok_or_else(template_error)?;
        let authority = action
            .strip_prefix("https://")
            .and_then(|s| s.split('/').next())
            .ok_or_else(template_error)?;
        let Some(Host::Domain(host)) = url.host() else {
            return Err(template_error());
        };
        // Syntactic domain check only, no DNS lookup or claims about its owner.
        // Require displayed canonical ASCII/punycode host, standard TLS port,
        // no local suffix/empty authority/credentials/ambiguous host encoding.
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || authority.contains(['@', '%', ':'])
            || url.port().is_some()
            || url.fragment().is_some()
            || !host.is_ascii()
            || host.len() > 253
            || !provider_domain(host)
            || [
                "localhost",
                "local",
                "localhost.localdomain",
                "internal",
                "lan",
                "home",
                "onion",
            ]
            .iter()
            .any(|s| host == *s || host.ends_with(&format!(".{s}")))
        {
            return Err(template_error());
        }
        let mut fields = Vec::new();
        let mut seen = HashSet::new();
        for pair in params.split('&') {
            if fields.len() >= 16 {
                return Err(template_error());
            }
            let (name, value) = pair.split_once('=').ok_or_else(template_error)?;
            if name.is_empty()
                || name.len() > 64
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
                || !seen.insert(name.to_ascii_lowercase())
                || credential_key(name)
            {
                return Err(template_error());
            }
            if value == "{query}" {
                fields.push(SearchField::Query { name: name.into() });
                continue;
            }
            if value.contains(['{', '}']) {
                return Err(template_error());
            }
            let value = decode_value(value).ok_or_else(template_error)?;
            if value.len() > 512 || value.chars().any(char::is_control) {
                return Err(template_error());
            }
            fields.push(SearchField::Fixed {
                name: name.into(),
                value,
            });
        }
        if !fields
            .iter()
            .any(|f| matches!(f, SearchField::Query { .. }))
        {
            return Err(template_error());
        }
        Ok(Self {
            raw: raw.into(),
            form: SearchForm {
                action: url.to_string(),
                origin: url.origin().ascii_serialization(),
                host: host.into(),
                fields,
            },
        })
    }
}
fn provider_domain(host: &str) -> bool {
    let Some((_, tld)) = host.rsplit_once('.') else {
        return false;
    };
    (tld.len() >= 2 && (tld.bytes().all(|c| c.is_ascii_alphabetic()) || tld.starts_with("xn--")))
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}
fn credential_key(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "password"
            | "passwd"
            | "token"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "auth_token"
            | "oauth_token"
            | "authorization"
            | "client_secret"
            | "api_key"
            | "apikey"
            | "session_token"
            | "secret"
    )
}
fn decode_value(raw: &str) -> Option<String> {
    let mut bytes = raw.as_bytes().iter();
    while let Some(&v) = bytes.next() {
        if v == b'%'
            && !(bytes.next().is_some_and(u8::is_ascii_hexdigit)
                && bytes.next().is_some_and(u8::is_ascii_hexdigit))
        {
            return None;
        }
    }
    percent_decode_str(&raw.replace('+', " "))
        .decode_utf8()
        .ok()
        .map(|s| s.into_owned())
}
impl Serialize for SearchTemplate {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.raw)
    }
}
impl<'de> Deserialize<'de> for SearchTemplate {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navigation::{InputAction, parse_input_with_provider};
    #[test]
    fn providers_encode_one_query_and_fixed_values_without_network() {
        let query = "кофе & чай + 100% #1";
        let custom = SearchProvider::custom(
            "https://search.example.org/find?lang=ru&q={query}&format=a%26b%3Dc",
        )
        .unwrap();
        for p in [
            SearchProvider::Yandex,
            SearchProvider::Google,
            SearchProvider::DuckDuckGo,
            custom.clone(),
        ] {
            let InputAction::Search { url: raw, query: q } = parse_input_with_provider(query, &p)
            else {
                panic!("expected search")
            };
            assert_eq!(q, query);
            let u = Url::parse(&raw).unwrap();
            assert_eq!(u.host_str(), Some(p.host()));
            let expected: Vec<_> = p
                .form()
                .fields
                .iter()
                .map(|f| match f {
                    SearchField::Query { name } => (name.clone(), query.to_string()),
                    SearchField::Fixed { name, value } => (name.clone(), value.clone()),
                })
                .collect();
            assert_eq!(u.query_pairs().into_owned().collect::<Vec<_>>(), expected);
            let serialized = serde_json::to_string(&p).unwrap();
            assert_eq!(
                serde_json::from_str::<SearchProvider>(&serialized).unwrap(),
                p
            );
        }
        assert_eq!(custom.host(), "search.example.org");
    }
    #[test]
    fn malformed_templates_never_become_providers() {
        for bad in [
            "http://example.org/?q={query}",
            "https://example.org/{query}",
            "https://example.org/?{query}=q",
            "https://example.org/?q=x{query}",
            "https://example.org/?q={query}&other={query}",
            "https://example.org/?q={query}&q=fixed",
            "https://example.org/?q={query}&Q=fixed",
            "https://example.org/?q={query}#x",
            "https://user:pass@example.org/?q={query}",
            "https://@example.org/?q={query}",
            "https://localhost/?q={query}",
            "https://127.0.0.1/?q={query}",
            "https://[::1]/?q={query}",
            "https://router.home/?q={query}",
            "https://example.org:8443/?q={query}",
            "https://example.org/?q={query}&api_key=secrets",
            "https://example.org/?q={query}&x=%FF",
            "https://example.org/?q={query}&x=%00",
            "https://example.org/?q={query}&x=bad%2",
            "https://example.org/?q={query}&x={other}",
            "https://example.org/?q={query}&x=\"<img>",
            "https://exa mple.org/?q={query}",
            "https://example.org/?q={query}\n",
        ] {
            assert!(SearchProvider::custom(bad).is_err(), "accepted {bad:?}");
            let v = serde_json::json!({"custom":bad});
            assert!(serde_json::from_value::<SearchProvider>(v).is_err());
        }
        assert!(
            SearchProvider::custom(&format!(
                "https://example.org/{}?q={{query}}",
                "x".repeat(MAX_SEARCH_TEMPLATE_BYTES)
            ))
            .is_err()
        );
    }
    #[test]
    fn non_search_inputs_dont_generate_search_urls_for_any_provider() {
        for p in [
            SearchProvider::Yandex,
            SearchProvider::Google,
            SearchProvider::DuckDuckGo,
        ] {
            for input in [
                "C:\\private.txt",
                "C:private.txt",
                "C|private.txt",
                "\\\\server\\share",
                "/home/private",
                "../private",
                "folder/private",
                "https://example.org/",
                "file:private.txt",
                "data:text/plain,x",
                "mailto:user@example.org",
                "a\u{0007}b",
            ] {
                assert!(p.search_url(input).is_err(), "{input:?}");
            }
            assert!(
                p.search_url(&"а".repeat(MAX_SEARCH_QUERY_UNITS + 1))
                    .is_err()
            );
            assert!(matches!(
                parse_input_with_provider("https://example.org/", &p),
                InputAction::Navigate(_)
            ));
        }
    }
}
