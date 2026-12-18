//! Bounded source metadata. Targets are never normalized or fetched.

use crate::url::{HttpsUrl, InvalidUrl};
use alloc::{borrow::Cow, string::String, vec::Vec};

pub const MAX_SOURCES: usize = 128;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Source {
    pub label: String,
    pub target: String,
}

fn useful(label: &str) -> bool {
    !label.trim().is_empty() && !label.trim().bytes().all(|b| b.is_ascii_digit())
}

impl Source {
    fn has_title(&self) -> bool {
        let label = self.label.trim();
        useful(label)
            && label != self.target
            && !self
                .url()
                .is_ok_and(|url| label.eq_ignore_ascii_case(url.host()))
    }

    #[must_use]
    pub fn title(&self) -> Cow<'_, str> {
        if self.has_title() {
            Cow::Borrowed(self.label.trim())
        } else {
            self.url()
                .ok()
                .and_then(Self::search_title)
                .map_or(Cow::Borrowed("Untitled source"), Cow::Owned)
        }
    }

    fn search_title(url: HttpsUrl<'_>) -> Option<String> {
        let address = url.as_str().split_once("://")?.1;
        let tail = address.get(address.find(['/', '?', '#'])?..)?;
        let (path, query) = tail.split_once('?')?;
        if path != "/search" {
            return None;
        }
        let mut value = None;
        for pair in query.split('#').next()?.split('&') {
            if let Some(("q" | "%71", terms)) = pair.split_once('=') {
                if value.replace(terms).is_some() {
                    return None;
                }
            }
        }
        let value = value?;
        if value.len() > 480 {
            return None;
        }
        let mut decoded = [0_u8; 160];
        let mut length = 0;
        let mut bytes = value.bytes();
        while let Some(byte) = bytes.next() {
            let byte = match byte {
                b'+' => b' ',
                b'%' => {
                    let high = char::from(bytes.next()?).to_digit(16)?;
                    let low = char::from(bytes.next()?).to_digit(16)?;
                    u8::try_from(high * 16 + low).ok()?
                }
                byte => byte,
            };
            *decoded.get_mut(length)? = byte;
            length += 1;
        }
        let decoded = core::str::from_utf8(decoded.get(..length)?).ok()?;
        if decoded.trim().is_empty()
            || decoded
                .chars()
                .any(|c| crate::text::is_display_control(c) || (c.is_whitespace() && c != ' '))
        {
            return None;
        }
        let decoded = decoded.trim();
        let mut title = String::with_capacity(8 + decoded.len());
        title.push_str("Search: ");
        title.push_str(decoded);
        Some(title)
    }

    /// Validates again at the explicit action boundary.
    ///
    /// # Errors
    ///
    /// Rejects targets outside the shared explicit-source HTTPS policy.
    pub fn url(&self) -> Result<HttpsUrl<'_>, InvalidUrl> {
        HttpsUrl::new(&self.target)
    }
}

#[derive(Default)]
pub(super) struct Catalog {
    pub sources: Vec<Source>,
    references: Vec<(String, usize)>,
}

impl Catalog {
    pub fn add(&mut self, label: &str, target: &str) -> Option<usize> {
        if let Some(index) = self
            .sources
            .iter()
            .position(|source| source.target == target)
        {
            if !self.sources[index].has_title() && useful(label) {
                self.sources[index].label = String::from(label);
            }
            return Some(index + 1);
        }
        if self.sources.len() == MAX_SOURCES {
            return None;
        }
        self.sources.push(Source {
            label: String::from(label),
            target: String::from(target),
        });
        Some(self.sources.len())
    }

    pub fn reference(&mut self, key: &str, label: &str) -> Option<usize> {
        let index = self.references.iter().find(|(name, _)| name == key)?.1;
        if !self.sources[index - 1].has_title() && useful(label) {
            self.sources[index - 1].label = String::from(label);
        }
        Some(index)
    }

    pub fn footer<'a>(&mut self, input: &'a str) -> &'a str {
        let mut offset = 0;
        let mut code = false;
        for line in input.split_inclusive('\n') {
            let heading = line.trim().trim_matches(['#', '*', ':', ' ']);
            if line.trim().starts_with("```") {
                code = !code;
            }
            if !code && heading.eq_ignore_ascii_case("sources") {
                let mut candidate = Self::default();
                let mut valid = true;
                for entry in input[offset + line.len()..]
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                {
                    let Some((key, target)) = entry
                        .trim()
                        .strip_prefix('[')
                        .and_then(|entry| entry.split_once(']'))
                        .map(|(key, rest)| (key, rest.trim_start_matches(':').trim()))
                        .filter(|(key, target)| {
                            !key.is_empty()
                                && key.bytes().all(|b| b.is_ascii_digit())
                                && HttpsUrl::new(target).is_ok()
                        })
                    else {
                        valid = false;
                        break;
                    };
                    let Some(index) = candidate.add("", target) else {
                        valid = false;
                        break;
                    };
                    if candidate.references.len() == MAX_SOURCES
                        || candidate.references.iter().any(|(name, _)| name == key)
                    {
                        valid = false;
                        break;
                    }
                    candidate.references.push((String::from(key), index));
                }
                if valid && !candidate.sources.is_empty() {
                    *self = candidate;
                    return &input[..offset];
                }
            }
            offset += line.len();
        }
        input
    }
}
