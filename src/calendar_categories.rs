#![forbid(unsafe_code)]
//! Bounded Outlook category names carried by calendar events.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::json::{self, Kind, Reader, Seen};

/// Maximum number of category names retained per event.
pub const MAX_EVENT_CATEGORIES: usize = 16;
/// Maximum UTF-8 bytes retained in a category name.
pub const MAX_CATEGORY_NAME_BYTES: usize = 256;
/// Maximum number of master categories retained across pages.
pub const MAX_MASTER_CATEGORIES: usize = 256;
/// Maximum number of category pages requested per refresh.
pub const MAX_CATEGORY_PAGES: usize = 8;
pub const MASTER_CATEGORIES_PATH: &str = "/v1.0/me/outlook/masterCategories";

/// Client palette for Graph's numbered presets, in `preset0` to `preset24`
/// order. Graph defines the color names, not the RGB values.
pub const PRESET_RGB: [u32; 25] = [
    0x00c5_0f1f,
    0x00ff_8c00,
    0x00a7_4109,
    0x00ea_a300,
    0x0013_a10e,
    0x0000_b7c3,
    0x0073_aa24,
    0x0000_bcf2,
    0x0071_60e8,
    0x00e4_3ba6,
    0x0085_9599,
    0x004b_6b72,
    0x007a_7574,
    0x005d_5a58,
    0x0039_3939,
    0x0075_0b1c,
    0x00da_3b01,
    0x004d_291c,
    0x00c1_9c00,
    0x000b_6a0b,
    0x0000_6666,
    0x0049_8205,
    0x0000_3966,
    0x0040_1b6c,
    0x0077_004d,
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Category {
    pub name: String,
    pub preset: Option<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    pub categories: Vec<Category>,
    pub next: Option<String>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum FetchError<E> {
    Request(E),
    Invalid,
}

/// Collects complete pages only. Limits and repeated links fail closed.
///
/// # Errors
///
/// Returns the request error or `Invalid` for a malformed or incomplete list.
pub fn fetch_all<E>(
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>, E>,
) -> Result<Vec<Category>, FetchError<E>> {
    let mut path = String::from(MASTER_CATEGORIES_PATH);
    let mut visited = Vec::new();
    let mut categories = Vec::new();
    for _ in 0..MAX_CATEGORY_PAGES {
        if visited.contains(&path) {
            return Err(FetchError::Invalid);
        }
        visited.push(path.clone());
        let body = fetch(&path).map_err(FetchError::Request)?;
        let page = parse_page(&body).map_err(|_| FetchError::Invalid)?;
        if categories.len() + page.categories.len() > MAX_MASTER_CATEGORIES {
            return Err(FetchError::Invalid);
        }
        categories.extend(page.categories);
        match page.next {
            Some(next) => path = next,
            None => return Ok(categories),
        }
    }
    Err(FetchError::Invalid)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub owner: String,
    pub tenant: String,
    pub fetched: i64,
    pub categories: Vec<Category>,
}

impl Snapshot {
    /// Reuse a complete snapshot for an hour. A future timestamp is stale.
    #[must_use]
    pub fn fresh(&self, now: i64) -> bool {
        now.checked_sub(self.fetched)
            .is_some_and(|age| (0..3600).contains(&age))
    }

    #[must_use]
    pub fn belongs_to(&self, owner: &str, tenant: &str) -> bool {
        !owner.is_empty()
            && self.owner.eq_ignore_ascii_case(owner)
            && self.tenant.eq_ignore_ascii_case(tenant)
    }

    #[must_use]
    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.owner.is_empty()
            || self.owner.len() > 128
            || self.tenant.len() > 128
            || self.categories.len() > MAX_MASTER_CATEGORIES
            || self.categories.iter().any(|category| {
                category.name.trim().is_empty()
                    || category.name.len() > MAX_CATEGORY_NAME_BYTES
                    || category.preset.is_some_and(|value| value >= 25)
            })
        {
            return None;
        }
        let mut writer = crate::codec::Writer::default();
        writer.u8(1);
        writer.text(&self.owner);
        writer.text(&self.tenant);
        writer.i64(self.fetched);
        writer.u16(u16::try_from(self.categories.len()).ok()?);
        for category in &self.categories {
            writer.text(&category.name);
            writer.u8(category.preset.unwrap_or(u8::MAX));
        }
        Some(writer.0)
    }

    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut reader = crate::codec::Reader(bytes);
        if reader.u8()? != 1 {
            return None;
        }
        let owner = reader.text()?;
        let tenant = reader.text()?;
        if owner.is_empty() || owner.len() > 128 || tenant.len() > 128 {
            return None;
        }
        let fetched = reader.i64()?;
        let count = usize::from(reader.u16()?);
        if count > MAX_MASTER_CATEGORIES {
            return None;
        }
        let mut categories = Vec::with_capacity(count);
        for _ in 0..count {
            let name = reader.text()?;
            if name.trim().is_empty() || name.len() > MAX_CATEGORY_NAME_BYTES {
                return None;
            }
            let preset = match reader.u8()? {
                value @ 0..=24 => Some(value),
                u8::MAX => None,
                _ => return None,
            };
            categories.push(Category { name, preset });
        }
        reader.is_empty().then_some(Self {
            owner,
            tenant,
            fetched,
            categories,
        })
    }
}

/// Returns only a known Graph preset. `none` and unknown values use fallback.
#[must_use]
pub fn preset(value: &str) -> Option<u8> {
    let prefix = value.get(..6)?;
    if !prefix.eq_ignore_ascii_case("preset") {
        return None;
    }
    let digits = value.get(6..)?;
    if digits.is_empty()
        || digits.len() > 2
        || (digits.len() > 1 && digits.starts_with('0'))
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    digits.parse::<u8>().ok().filter(|index| *index < 25)
}

/// Light and dark surfaces followed by light and dark accents.
#[must_use]
pub fn colors(index: u8) -> Option<[u32; 4]> {
    let base = *PRESET_RGB.get(usize::from(index))?;
    let mix = |toward: u8, amount: u32| {
        let channel = |shift: u32| {
            let value = (base >> shift) & 0xff_u32;
            (value * (100 - amount) + u32::from(toward) * amount + 50) / 100
        };
        (channel(16) << 16) | (channel(8) << 8) | channel(0)
    };
    Some([mix(255, 91), mix(0, 88), mix(0, 35), mix(255, 45)])
}

/// Selects the first assigned category with a known preset, in event order.
#[must_use]
pub fn event_preset(names: &[String], categories: &[Category]) -> Option<u8> {
    event_preset_by(names, categories, |left, right| {
        left.to_lowercase() == right.to_lowercase()
    })
}

/// Selects the first assigned known preset with the supplied name comparison.
#[must_use]
pub fn event_preset_by(
    names: &[String],
    categories: &[Category],
    matches: impl Fn(&str, &str) -> bool,
) -> Option<u8> {
    names.iter().find_map(|name| {
        categories
            .iter()
            .find(|category| matches(name, &category.name))
            .and_then(|category| category.preset)
    })
}

/// Category names for visible event details and accessible names.
#[must_use]
pub fn display_names(names: &[String]) -> String {
    let mut label = String::new();
    for name in names {
        if label.is_empty() {
            label.push_str("Categories: ");
        } else {
            label.push_str(", ");
        }
        label.push_str(&crate::text::neutralize(name));
    }
    label
}

/// Accepts continuation URLs only for the fixed Graph endpoint.
#[must_use]
pub fn next_path(url: &str) -> Option<String> {
    let resource = crate::graph::resource();
    let prefix = url.get(..resource.len())?;
    let path = url.get(resource.len()..)?;
    let endpoint = path.get(..MASTER_CATEGORIES_PATH.len())?;
    if !prefix.eq_ignore_ascii_case(resource)
        || !endpoint.eq_ignore_ascii_case(MASTER_CATEGORIES_PATH)
        || path.as_bytes().get(MASTER_CATEGORIES_PATH.len()) != Some(&b'?')
        || path.len() <= MASTER_CATEGORIES_PATH.len() + 1
        || url.len() > crate::graph::MAX_LINK_BYTES
        || !url
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !b"\"<>\\^`{|}#".contains(&byte))
    {
        return None;
    }
    Some(path.to_string())
}

/// Reads one bounded Graph category page.
///
/// # Errors
///
/// Rejects malformed or ambiguous data, unsafe continuation links, and
/// more than the maximum number of entries.
pub fn parse_page(input: &[u8]) -> Result<Page, json::Error> {
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut categories = None;
    let mut next = None;
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "value" => {
                seen.mark(0)?;
                let mut values = Vec::new();
                reader.begin_array()?;
                while reader.item()? {
                    if values.len() == MAX_MASTER_CATEGORIES {
                        return Err(json::Error::ResponseTooLarge);
                    }
                    values.push(read_category(&mut reader)?);
                }
                categories = Some(values);
            }
            "@odata.nextLink" => {
                seen.mark(1)?;
                next = Some(next_path(&reader.string()?).ok_or(json::Error::Malformed)?);
            }
            _ => reader.skip()?,
        }
    }
    reader.finish()?;
    Ok(Page {
        categories: categories.ok_or(json::Error::Malformed)?,
        next,
    })
}

fn read_category(reader: &mut Reader<'_>) -> Result<Category, json::Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut name = None;
    let mut color = None;
    while let Some(member) = reader.member()? {
        match member.as_str() {
            "displayName" => {
                seen.mark(0)?;
                name = Some(reader.string()?);
            }
            "color" => {
                seen.mark(1)?;
                color = reader.optional_string()?;
            }
            _ => reader.skip()?,
        }
    }
    let name = name.ok_or(json::Error::Malformed)?;
    if name.trim().is_empty() || name.len() > MAX_CATEGORY_NAME_BYTES {
        return Err(json::Error::Malformed);
    }
    Ok(Category {
        name,
        preset: color.as_deref().and_then(preset),
    })
}

/// Reads category names in Graph order. An invalid optional value does not
/// prevent the event from being shown.
///
/// # Errors
///
/// Returns an error when the JSON itself is malformed.
pub fn read_names(reader: &mut Reader<'_>) -> Result<Vec<String>, json::Error> {
    let mut names = Vec::new();
    if reader.kind()? != Kind::Array {
        reader.skip()?;
        return Ok(names);
    }
    reader.begin_array()?;
    while reader.item()? {
        if names.len() < MAX_EVENT_CATEGORIES && reader.kind()? == Kind::String {
            let name = reader.string()?;
            if !name.trim().is_empty() && name.len() <= MAX_CATEGORY_NAME_BYTES {
                names.push(name);
            }
        } else {
            reader.skip()?;
        }
    }
    Ok(names)
}

/// Writes retained names into the account-bound Calendar store.
pub fn write_names(output: &mut String, names: &[String]) {
    if names.is_empty() {
        return;
    }
    output.push_str(",\"categories\":[");
    for (index, name) in names.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        json::push_string(output, name);
    }
    output.push(']');
}
