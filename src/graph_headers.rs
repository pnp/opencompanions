//! Product identification and Microsoft Search response-language policy.

use alloc::string::String;
use alloc::vec::Vec;

use crate::graph::SEARCH_PATH;

// Microsoft Search's supported Accept-Language values, not the Windows locale list.
// See the supported-language reference in docs/testing-flow.md.
const SEARCH_LANGUAGES: &str = "af am ar-SA as az-Latn be bg bn-BD bn-IN bs ca \
    ca-ES-valencia cs cy da de de-DE el en-GB en-US es es-ES es-US es-MX et eu fa \
    fi fil-Latn fr fr-FR fr-CA ga gd-Latn gl gu ha-Latn he hi hr hu hy id ig-Latn \
    is it it-IT ja ka kk km kn ko kok ku-Arab ky-Cyrl lb lt lv mi-Latn mk ml \
    mn-Cyrl mr ms mt nb ne nl nl-BE nn nso or pa pa-Arab pl prs-Arab pt-BR pt-PT \
    qut-Latn quz ro ru rw sd-Arab si sk sl sq sr-Cyrl-BA sr-Cyrl-RS sr-Latn-RS \
    sv sw ta te tg-Cyrl th ti tk-Latn tn tr tt-Cyrl ug-Arab uk ur uz-Latn vi wo \
    xh yo-Latn zh-Hans zh-Hant zu";

/// Whether this request can carry a Search response-language preference.
#[must_use]
pub fn is_search(path: &str, is_post: bool) -> bool {
    is_post && path == SEARCH_PATH
}

/// Select one supported language, without forwarding arbitrary header input.
/// Extensions and private-use subtags are deliberately not transmitted.
#[must_use]
pub fn search_language(mut preferred: &str) -> Option<&'static str> {
    let mut parts = preferred.split('-');
    let primary = parts.next()?;
    if !(2..=3).contains(&primary.len())
        || !primary.bytes().all(|byte| byte.is_ascii_alphabetic())
        || preferred.len() > 85
        || parts.any(|part| {
            !(2..=8).contains(&part.len()) || !part.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
    {
        return None;
    }
    // Windows uses these region names for Chinese display-language packs.
    for (region, script) in [
        ("zh-CN", "zh-Hans"),
        ("zh-SG", "zh-Hans"),
        ("zh-TW", "zh-Hant"),
        ("zh-HK", "zh-Hant"),
        ("zh-MO", "zh-Hant"),
    ] {
        if preferred.eq_ignore_ascii_case(region) {
            return Some(script);
        }
    }
    loop {
        if let Some(language) = SEARCH_LANGUAGES
            .split_ascii_whitespace()
            .find(|language| preferred.eq_ignore_ascii_case(language))
        {
            return Some(language);
        }
        let (parent, _) = preferred.rsplit_once('-')?;
        preferred = parent;
    }
}

/// Read only the first entry of a bounded Windows UI-language `MULTI_SZ`.
#[must_use]
pub fn preferred_language(languages: &[u16]) -> Option<&'static str> {
    if !languages.ends_with(&[0, 0]) {
        return None;
    }
    let end = languages.iter().position(|unit| *unit == 0)?;
    if end == 0 || end > 85 {
        return None;
    }
    search_language(&String::from_utf16(&languages[..end]).ok()?)
}

/// Append nonsecret headers to a new fixed-host Graph request.
/// `SdkVersion` identifies this application, not an installed Graph SDK.
pub fn append(headers: &mut Vec<u16>, path: &str, is_post: bool, language: Option<&str>) {
    headers.extend(
        concat!("SdkVersion: companions/", env!("CARGO_PKG_VERSION"), "\r\n").encode_utf16(),
    );
    if is_search(path, is_post)
        && let Some(language) = language.and_then(search_language)
    {
        headers.extend("Accept-Language: ".encode_utf16());
        headers.extend(language.encode_utf16());
        headers.extend("\r\n".encode_utf16());
    }
}
