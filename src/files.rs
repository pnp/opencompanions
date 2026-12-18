//! The Files model: search hits, rows, filters and the `files.bin` format.
//! File kind, filter chips and the decision to open a file in a desktop app
//! always come from the real extension in the data, never from displayed
//! text.

use alloc::string::String;
use alloc::vec::Vec;

use crate::calendar::DateTime;
use crate::json::{self, Reader, Seen};
use crate::list::{Leading, Row};
use crate::people::stable_id;
use crate::url::{AllowedUrl, OfficeApp, OfficeUri};

mod query;

pub use query::{
    Activity, activity_query, kql_address, my_activity_query, person_query, search_template,
    server_query, type_clause, user_query,
};

/// The real extension: the text after the last dot, if the stem is not
/// empty. A trailing dot or space leaves no recognized extension.
fn extension(name: &str) -> Option<&str> {
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty()).then_some(extension)
}

/// Returns a safe, lowercase file extension for icon lookup.
#[must_use]
pub fn icon_extension(name: &str) -> String {
    let Some(extension) = extension(name) else {
        return String::new();
    };
    if extension.is_empty()
        || extension.len() > 32
        || !extension
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return String::new();
    }
    extension.to_ascii_lowercase()
}

/// Fluent CDN asset for common file types; unknown extensions use its generic
/// file artwork. The file-type mapping follows Fluent UI's public icon map.
#[must_use]
pub fn icon_asset(extension: &str) -> &'static str {
    const TYPES: &[(&str, &str)] = &[
        ("accdb", "accdb mdb"),
        (
            "archive",
            "7z ace arc arj dmg gz iso lzh pkg rar sit tar tgz z zip",
        ),
        (
            "audio",
            "aac aiff alac amr ape au flac m4a m4p mid midi mp3 oga ogg ra wav wma",
        ),
        ("calendar", "ical icalendar ics ifb vcs"),
        (
            "code",
            "abap ada asm bash bat c cc clj cmd coffee cpp cs cshtml css cxx dart dtd go h hpp java js json jsx kt less lua m make php pl py pyw r rb rs sass scala scss sh sql swift ts tsx vb vue yaml yml",
        ),
        ("contact", "vcf"),
        ("csv", "csv tsv"),
        ("docx", "doc docb docm docx"),
        ("dotx", "dot dotm dotx"),
        ("email", "eml msg oft ost pst"),
        ("exe", "app apk appx exe ipa msi"),
        ("font", "otf ttf woff woff2"),
        ("html", "htm html mht mhtml xhtml"),
        ("ipynb", "ipynb"),
        ("link", "link lnk url website webloc"),
        ("loop", "fluid loop note"),
        ("md", "markdn markdown md mdown mkdn"),
        (
            "model",
            "3ds 3mf blend dae dwg dxf fbx glb gltf obj ply skp stl",
        ),
        ("mpp", "mpp"),
        ("mpt", "mpt"),
        ("one", "one onepart"),
        ("onetoc", "onepkg onetoc onetoc2"),
        ("pdf", "pdf"),
        (
            "photo",
            "bmp cr2 dng gif heic heif ico jpeg jpg nef png psd raw tif tiff",
        ),
        ("potx", "pot potm potx"),
        ("powerbi", "pbids pbix"),
        ("ppsx", "pps ppsm ppsx"),
        ("pptx", "ppt pptm pptx sldm sldx"),
        ("presentation", "gslides key odp"),
        ("pub", "pub"),
        ("spreadsheet", "gsheet numbers ods"),
        ("rtf", "epub gdoc odt pages rtf wri"),
        ("splist", "aspx"),
        ("sysfile", "bak bin cab dat db dll jar"),
        ("txt", "diff out readme txt"),
        ("vector", "ai eps indd ps svg svgz xps"),
        (
            "video",
            "3gp avi flv m4v mkv mov mp4 mpeg mpg mts swf webm wmv",
        ),
        ("vsdx", "vdx vsd vsdm vsdx vsw"),
        ("vssx", "vss vssm vssx"),
        ("vstx", "vst vstm vstx"),
        ("whiteboard", "whiteboard wbtx"),
        ("xlsx", "xlc xls xlsb xlsm xlsx xlw"),
        ("xltx", "xlt xltm xltx"),
        ("xml", "xaml xml xsl"),
        ("xsn", "xsn"),
    ];
    TYPES
        .iter()
        .find(|(_, extensions)| extensions.split(' ').any(|known| known == extension))
        .map_or("genericfile", |(asset, _)| asset)
}

/// The known document extensions and their kinds (icons and type chips).
const KINDS: [(&str, Kind); 13] = [
    ("doc", Kind::Word),
    ("docx", Kind::Word),
    ("docm", Kind::Word),
    ("dotx", Kind::Word),
    ("xls", Kind::Excel),
    ("xlsx", Kind::Excel),
    ("xlsm", Kind::Excel),
    ("xlsb", Kind::Excel),
    ("ppt", Kind::PowerPoint),
    ("pptx", Kind::PowerPoint),
    ("pptm", Kind::PowerPoint),
    ("ppsx", Kind::PowerPoint),
    ("pdf", Kind::Pdf),
];

/// A file's kind for its icon and the filter chips.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Word,
    Excel,
    PowerPoint,
    Pdf,
    Other,
}

/// The name shown in a row: without its extension for the known document
/// kinds only (docs/visual-spec.md section 4 "Name"). Any other name keeps
/// its extension, so a spoofed or executable name is never shortened into
/// something that looks like a document.
#[must_use]
pub fn display_name(name: &str) -> &str {
    match (Kind::from_name(name), name.rsplit_once('.')) {
        (Kind::Other, _) | (_, None) => name,
        (_, Some((stem, _))) => stem,
    }
}

/// How long ago something happened, by docs/visual-spec.md "Relative-time
/// rules" (the optional previous-day branch inside 23 hours is off).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ago {
    JustNow,
    /// Rounded-up minutes, 1 to 60.
    Minutes(i64),
    /// Rounded-up hours, 1 to 23.
    Hours(i64),
    Yesterday,
    /// Within the preceding six days: the full weekday.
    Weekday,
    /// Older, same year: month and day.
    ThisYear,
    /// Older, another year: month, day and year.
    Older,
}

/// `then` and `now` are UTC seconds; `day` and `today` local day numbers,
/// and `same_year` whether both fall in the same local year. A time more
/// than a minute in the future is invalid (`None`).
#[must_use]
pub fn ago(then: i64, now: i64, day: i32, today: i32, same_year: bool) -> Option<Ago> {
    let elapsed = now - then;
    Some(if elapsed < -60 {
        return None;
    } else if elapsed < 60 {
        Ago::JustNow
    } else if elapsed < 3600 {
        Ago::Minutes((elapsed + 59) / 60)
    } else if elapsed < 23 * 3600 {
        Ago::Hours((elapsed + 3599) / 3600)
    } else if elapsed < 48 * 3600 && day == today - 1 {
        Ago::Yesterday
    } else if day >= today - 6 && day < today {
        Ago::Weekday
    } else if same_year {
        Ago::ThisYear
    } else {
        Ago::Older
    })
}

impl Kind {
    /// The kind's name for accessible names ("Word document").
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Word => "Word document",
            Self::Excel => "Excel workbook",
            Self::PowerPoint => "PowerPoint presentation",
            Self::Pdf => "PDF",
            Self::Other => "File",
        }
    }

    /// Reads the kind from a file name's real extension (case-insensitive).
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        extension(name)
            .and_then(|extension| {
                KINDS
                    .iter()
                    .find(|(known, _)| known.eq_ignore_ascii_case(extension))
            })
            .map_or(Self::Other, |&(_, kind)| kind)
    }
}

/// The Files filter chips. No chip selected shows every kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Chip {
    Word,
    Excel,
    PowerPoint,
    Pdf,
}

impl Chip {
    /// Every chip, in display order.
    pub const ALL: [Self; 4] = [Self::Word, Self::Excel, Self::PowerPoint, Self::Pdf];

    /// The chip label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Word => "Word",
            Self::Excel => "Excel",
            Self::PowerPoint => "PowerPoint",
            Self::Pdf => "PDF",
        }
    }

    /// The kind the chip selects.
    #[must_use]
    pub const fn kind(self) -> Kind {
        match self {
            Self::Word => Kind::Word,
            Self::Excel => Kind::Excel,
            Self::PowerPoint => Kind::PowerPoint,
            Self::Pdf => Kind::Pdf,
        }
    }

    /// Whether a file with this name passes the chip.
    #[must_use]
    pub fn accepts(self, name: &str) -> bool {
        Kind::from_name(name) == self.kind()
    }
}

/// Whether a file passes the selected chip, if any.
#[must_use]
pub fn passes(chip: Option<Chip>, name: &str) -> bool {
    chip.is_none_or(|chip| chip.accepts(name))
}

/// Hits read from one feed or search response.
pub const MAX_FILES: usize = 200;

/// One `driveItem` search hit: display and sharing metadata. All text is
/// untrusted; display goes through `list::Row::new`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct File {
    pub id: String,
    pub name: String,
    /// The item's `webUrl` when it passes the link allowlist.
    pub link: Option<AllowedUrl>,
    pub modified: Option<DateTime>,
    pub modifier: Option<String>,
    /// `lastModifiedBy.user.email` in lower case: identity only (never
    /// displayed), to name the user's own edits "You".
    pub modifier_mail: Option<String>,
    pub created: Option<DateTime>,
    pub creator: Option<String>,
    /// `createdBy.user.email` in lower case, identity only.
    pub creator_mail: Option<String>,
    /// The site's title (`listItem.fields.siteTitle`).
    pub site: Option<String>,
    /// The library and folders below the site, `/`-separated
    /// (`listItem.fields.parentLink` without `spSiteURL`).
    pub folder: Option<String>,
    /// When the user last opened the file ("Recent files" from
    /// `/me/insights/used`); its `modified` is then the user's own last
    /// edit. `None` for Search results.
    pub opened: Option<DateTime>,
    /// The containing folder or library (`containerWebUrl`) when it passes
    /// the link allowlist, for Open location.
    pub container: Option<AllowedUrl>,
    /// `resource.parentReference.sharepointIds`, not the parent's item ID.
    pub sharepoint_ids: Option<SharePointIds>,
    /// Search returns this on the hit, alongside `resource`.
    pub sensitivity: Option<SensitivityLabel>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SharePointIds {
    pub list_id: Option<String>,
    pub list_item_id: Option<String>,
    pub list_item_unique_id: Option<String>,
    pub site_id: Option<String>,
    pub web_id: Option<String>,
    pub site_url: Option<AllowedUrl>,
}

/// Display metadata only: a label never grants access or controls an action.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SensitivityLabel {
    pub display_name: String,
    pub tooltip: Option<String>,
    pub color: Option<[u8; 3]>,
    pub is_encrypted: Option<bool>,
}

impl SensitivityLabel {
    #[must_use]
    pub fn accessible_name(&self) -> String {
        let mut name = String::from("Sensitivity: ");
        name.push_str(&crate::text::neutralize(&self.display_name));
        if self.is_encrypted == Some(true) {
            name.push_str(". Encrypted");
        }
        if let Some(tooltip) = &self.tooltip {
            name.push_str(". ");
            name.push_str(&crate::text::neutralize(tooltip));
        }
        name
    }

    #[must_use]
    pub fn for_display(&self) -> Self {
        Self {
            display_name: crate::text::neutralize(&self.display_name),
            tooltip: self.tooltip.as_deref().map(crate::text::neutralize),
            color: self.color,
            is_encrypted: self.is_encrypted,
        }
    }
}

/// A page of a Files feed or search, in the API's order.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Feed {
    pub files: Vec<File>,
    pub partial: bool,
    /// Raw hits before duplicate or invalid entries are removed.
    pub hit_count: usize,
    /// The spelling-corrected query, only when Graph used it for the results.
    pub correction: Option<String>,
}

/// How a file opens: in the browser (the allowed `webUrl`) or, when the
/// setting asks for it and the type allows it, in the desktop app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Open {
    Browser(AllowedUrl),
    Desktop(OfficeUri),
}

impl File {
    /// Where the file lives, as rows and details show it: `OneDrive` for a
    /// personal site, else the site's title.
    #[must_use]
    pub fn location(&self) -> Option<&str> {
        let personal = self.link.as_ref().is_some_and(|link| {
            // An allowed URL is `https://<host>/...`: the host is the third
            // part between slashes. A personal site's first label ends in
            // `-my` on every allowed SharePoint host.
            link.is_sharepoint()
                && link
                    .as_str()
                    .split('/')
                    .nth(2)
                    .and_then(|host| host.split('.').next())
                    .is_some_and(|label| label.to_ascii_lowercase().ends_with("-my"))
        });
        if personal {
            Some("OneDrive")
        } else {
            self.site.as_deref().filter(|site| !site.is_empty())
        }
    }

    /// The breadcrumb below the location: the library and folder names.
    #[must_use]
    pub fn folders(&self) -> Vec<&str> {
        self.folder
            .as_deref()
            .map(|folder| folder.split('/').filter(|part| !part.is_empty()).collect())
            .unwrap_or_default()
    }

    /// The open action, or `None` when the link was refused. The kind
    /// comes from the real extension of the name, never from display text.
    #[must_use]
    pub fn open(&self, desktop: bool) -> Option<Open> {
        let link = self.link.as_ref()?;
        if desktop && OfficeApp::from_name(&self.name).is_some() {
            if let Ok(uri) = OfficeUri::new(link, &self.name) {
                return Some(Open::Desktop(uri));
            }
        }
        Some(Open::Browser(link.clone()))
    }

    /// The folder for Open location: the allowed `containerWebUrl`, else
    /// the parent of the link's path, validated as a URL in its own right;
    /// never built from the file name or the display text.
    #[must_use]
    pub fn folder_url(&self) -> Option<AllowedUrl> {
        const SCHEME: usize = "https://".len();
        if self.container.is_some() {
            return self.container.clone();
        }
        let url = self.link.as_ref()?.as_str();
        // An allowed URL starts `https://`. The path ends at the first `?`
        // or `#`; the authority at the first `/` after the scheme. Only a
        // `/` inside the path is a cut, and the folder is a prefix of the
        // link itself.
        let path_end = url.find(['?', '#']).unwrap_or(url.len());
        let rest = url.get(SCHEME..path_end)?;
        let (authority, path) = rest.split_once('/')?;
        let end = match path.rsplit_once('/') {
            Some((parent, _)) => SCHEME + authority.len() + 1 + parent.len(),
            None => SCHEME + authority.len(),
        };
        AllowedUrl::new(url.get(..end)?).ok()
    }
}

/// Parses a Search API `driveItem` response (`value[].hitsContainers[].hits[]
/// .resource`), keeping the API's order. Unknown fields are skipped;
/// malformed input fails closed.
///
/// # Errors
///
/// Returns the scanner error for malformed or oversized input, or
/// `ResponseTooLarge` past [`MAX_FILES`] hits.
pub fn parse_search(input: &[u8]) -> Result<Feed, json::Error> {
    let mut feed = Feed::default();
    let mut reader = Reader::new(input)?;
    let mut value_seen = false;
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        if name != "value" {
            reader.skip()?;
            continue;
        }
        if value_seen {
            return Err(json::Error::Malformed);
        }
        value_seen = true;
        reader.begin_array()?;
        while reader.item()? {
            reader.begin_object()?;
            while let Some(name) = reader.member()? {
                match name.as_str() {
                    "hitsContainers" => {
                        reader.begin_array()?;
                        while reader.item()? {
                            read_container(&mut reader, &mut feed)?;
                        }
                    }
                    "queryAlterationResponse" => {
                        feed.correction = read_alteration(&mut reader)?;
                    }
                    _ => reader.skip()?,
                }
            }
        }
    }
    reader.finish()?;
    if value_seen {
        Ok(feed)
    } else {
        Err(json::Error::Malformed)
    }
}

fn read_alteration(reader: &mut Reader<'_>) -> Result<Option<String>, json::Error> {
    if reader.null()? {
        return Ok(None);
    }
    let (mut kind, mut corrected) = (None, None);
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "queryAlterationType" => kind = reader.optional_string()?,
            "queryAlteration" => {
                if reader.null()? {
                    continue;
                }
                reader.begin_object()?;
                while let Some(field) = reader.member()? {
                    if field == "alteredQueryString" {
                        corrected = reader.optional_string()?;
                    } else {
                        reader.skip()?;
                    }
                }
            }
            _ => reader.skip()?,
        }
    }
    Ok(corrected.filter(|text: &String| {
        kind.as_deref() == Some("Modification") && !text.is_empty() && text.len() <= 1024
    }))
}

fn read_container(reader: &mut Reader<'_>, feed: &mut Feed) -> Result<(), json::Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "moreResultsAvailable" => {
                seen.mark(0)?;
                feed.partial |= reader.boolean()?;
            }
            "hits" => {
                seen.mark(1)?;
                if reader.null()? {
                    continue;
                }
                reader.begin_array()?;
                while reader.item()? {
                    feed.hit_count = feed
                        .hit_count
                        .checked_add(1)
                        .ok_or(json::Error::ResponseTooLarge)?;
                    if feed.hit_count > MAX_FILES {
                        return Err(json::Error::ResponseTooLarge);
                    }
                    // Search can return one item more than once; the first
                    // (best-ranked) hit is kept, so every row is unique.
                    if let Some(file) = read_hit(reader)? {
                        if !feed.files.iter().any(|known| known.id == file.id) {
                            feed.files.push(file);
                        }
                    }
                }
            }
            _ => reader.skip()?,
        }
    }
    Ok(())
}

/// One hit; `None` when it has no ID or name (shown nowhere).
fn read_hit(reader: &mut Reader<'_>) -> Result<Option<File>, json::Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    let (mut id, mut file, mut sensitivity) = (None, None, None);
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "hitId" => {
                seen.mark(0)?;
                id = reader.optional_string()?;
            }
            "resource" => {
                seen.mark(1)?;
                file = Some(read_resource(reader)?);
            }
            "sensitivityLabel" => {
                seen.mark(2)?;
                sensitivity = read_sensitivity(reader)?;
            }
            _ => reader.skip()?,
        }
    }
    let (Some(id), Some(mut file)) = (id, file) else {
        return Ok(None);
    };
    if !stable_id(&id) || file.name.is_empty() {
        return Ok(None);
    }
    file.id = id;
    file.sensitivity = sensitivity;
    Ok(Some(file))
}

fn read_sensitivity(reader: &mut Reader<'_>) -> Result<Option<SensitivityLabel>, json::Error> {
    if reader.null()? {
        return Ok(None);
    }
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut label = SensitivityLabel::default();
    while let Some(member) = reader.member()? {
        match member.as_str() {
            "displayName" => {
                seen.mark(0)?;
                label.display_name = reader.optional_string()?.unwrap_or_default();
            }
            "tooltip" => {
                seen.mark(1)?;
                label.tooltip = reader
                    .optional_string()?
                    .filter(|text| !text.trim().is_empty());
            }
            "color" => {
                seen.mark(2)?;
                label.color = reader.optional_string()?.as_deref().and_then(label_color);
            }
            "isEncrypted" => {
                seen.mark(3)?;
                label.is_encrypted = if reader.null()? {
                    None
                } else {
                    Some(reader.boolean()?)
                };
            }
            _ => reader.skip()?,
        }
    }
    Ok((!label.display_name.trim().is_empty()).then_some(label))
}

fn label_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..], 16).ok()?,
    ])
}

/// The resource of one hit; its `id` is set from `hitId` by the caller.
fn read_resource(reader: &mut Reader<'_>) -> Result<File, json::Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut file = File::default();
    let mut site = None;
    while let Some(member) = reader.member()? {
        match member.as_str() {
            "name" => {
                seen.mark(0)?;
                file.name = reader.optional_string()?.unwrap_or_default();
            }
            "webUrl" => {
                seen.mark(1)?;
                file.link = reader
                    .optional_string()?
                    .and_then(|value| AllowedUrl::new(&value).ok());
            }
            "lastModifiedDateTime" => {
                seen.mark(2)?;
                file.modified = read_time(reader)?;
            }
            "lastModifiedBy" => {
                seen.mark(3)?;
                (file.modifier, file.modifier_mail) = read_identity(reader)?;
            }
            "createdDateTime" => {
                seen.mark(4)?;
                file.created = read_time(reader)?;
            }
            "createdBy" => {
                seen.mark(5)?;
                (file.creator, file.creator_mail) = read_identity(reader)?;
            }
            "listItem" => {
                seen.mark(6)?;
                site = read_list_item(reader, &mut file)?;
            }
            "parentReference" => {
                seen.mark(7)?;
                read_parent_reference(reader, &mut file)?;
            }
            _ => reader.skip()?,
        }
    }
    // Search leaves `sharepointIds.siteUrl` empty; the list item's
    // `spSiteURL` names the same site and needs no extra request.
    if let Some(ids) = file.sharepoint_ids.as_mut() {
        if ids.site_url.is_none() {
            ids.site_url = site.filter(AllowedUrl::is_sharepoint);
        }
    }
    Ok(file)
}

fn read_parent_reference(reader: &mut Reader<'_>, file: &mut File) -> Result<(), json::Error> {
    if reader.null()? {
        return Ok(());
    }
    reader.begin_object()?;
    let mut seen = Seen::default();
    while let Some(member) = reader.member()? {
        if member != "sharepointIds" {
            reader.skip()?;
            continue;
        }
        seen.mark(0)?;
        if reader.null()? {
            continue;
        }
        reader.begin_object()?;
        let mut ids = SharePointIds::default();
        let mut fields = Seen::default();
        while let Some(field) = reader.member()? {
            let (index, destination) = match field.as_str() {
                "listId" => (0, &mut ids.list_id),
                "listItemId" => (1, &mut ids.list_item_id),
                "listItemUniqueId" => (2, &mut ids.list_item_unique_id),
                "siteId" => (3, &mut ids.site_id),
                "webId" => (4, &mut ids.web_id),
                "siteUrl" => {
                    fields.mark(5)?;
                    ids.site_url = reader.optional_string()?.and_then(|url| {
                        AllowedUrl::new(&url).ok().filter(AllowedUrl::is_sharepoint)
                    });
                    continue;
                }
                _ => {
                    reader.skip()?;
                    continue;
                }
            };
            fields.mark(index)?;
            *destination = reader.optional_string()?.filter(|value| !value.is_empty());
        }
        file.sharepoint_ids = Some(ids);
    }
    Ok(())
}

/// Parses `/me/insights/used` (`value[]`, filtered on the server to Word,
/// Excel, `PowerPoint` and PDF), keeping the API's order (most recently
/// used first). Items of another type, without an ID or title, and repeated
/// IDs are left out. Unknown fields are skipped; malformed input fails
/// closed.
///
/// # Errors
///
/// Returns the scanner error for malformed or oversized input, or
/// `ResponseTooLarge` past [`MAX_FILES`] items.
pub fn parse_used(input: &[u8]) -> Result<Feed, json::Error> {
    let mut feed = Feed::default();
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        if name != "value" {
            reader.skip()?;
            continue;
        }
        reader.begin_array()?;
        while reader.item()? {
            if feed.files.len() == MAX_FILES {
                return Err(json::Error::ResponseTooLarge);
            }
            let file = read_used(&mut reader)?;
            if stable_id(&file.id)
                && !file.name.is_empty()
                && !feed.files.iter().any(|known| known.id == file.id)
            {
                feed.files.push(file);
            }
        }
    }
    reader.finish()?;
    Ok(feed)
}

/// One used item: `lastUsed`, `resourceVisualization` and
/// `resourceReference`. The kind comes from Graph's `type` (titles carry no
/// extension); the name is the title with that kind's extension unless the
/// title already ends in one of it, so type, icon and the desktop-open
/// check never depend on display text alone.
fn read_used(reader: &mut Reader<'_>) -> Result<File, json::Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut file = File::default();
    let mut title = String::new();
    let mut kind = Kind::Other;
    while let Some(member) = reader.member()? {
        let index = match member.as_str() {
            "lastUsed" => 0,
            "resourceVisualization" => 1,
            "resourceReference" => 2,
            _ => {
                reader.skip()?;
                continue;
            }
        };
        seen.mark(index)?;
        if reader.null()? {
            continue;
        }
        reader.begin_object()?;
        let mut inner = Seen::default();
        while let Some(field) = reader.member()? {
            let at = match (index, field.as_str()) {
                (0, "lastAccessedDateTime") => 0,
                (0, "lastModifiedDateTime") => 1,
                (1, "title") => 2,
                (1, "type") => 3,
                (1, "containerDisplayName") => 4,
                (1, "containerWebUrl") => 5,
                (2, "webUrl") => 6,
                (2, "id") => 7,
                _ => {
                    reader.skip()?;
                    continue;
                }
            };
            inner.mark(at)?;
            match at {
                0 => file.opened = read_time(reader)?,
                1 => file.modified = read_time(reader)?,
                _ => {
                    let value = reader.optional_string()?.unwrap_or_default();
                    match at {
                        2 => title = value,
                        3 => {
                            kind = Chip::ALL
                                .into_iter()
                                .find(|chip| chip.label().eq_ignore_ascii_case(&value))
                                .map_or(Kind::Other, Chip::kind);
                        }
                        4 => file.site = optional(value),
                        5 => file.container = AllowedUrl::new(&value).ok(),
                        6 => file.link = AllowedUrl::new(&value).ok(),
                        // `drives/<drive>/items/<item>`: the item ID, as
                        // Search's `hitId`, so the tiers deduplicate.
                        _ => file.id = String::from(value.rsplit('/').next().unwrap_or_default()),
                    }
                }
            }
        }
    }
    let extension = match kind {
        Kind::Word => "docx",
        Kind::Excel => "xlsx",
        Kind::PowerPoint => "pptx",
        Kind::Pdf => "pdf",
        Kind::Other => return Ok(File::default()),
    };
    if !title.is_empty() {
        file.name = title;
        if Kind::from_name(&file.name) != kind {
            file.name.push('.');
            file.name.push_str(extension);
        }
    }
    Ok(file)
}

fn read_time(reader: &mut Reader<'_>) -> Result<Option<DateTime>, json::Error> {
    Ok(reader
        .optional_string()?
        .and_then(|value| DateTime::parse(value.trim_end_matches('Z')).ok()))
}

/// `user.displayName` and `user.email` (lower case) of an identity set.
fn read_identity(reader: &mut Reader<'_>) -> Result<(Option<String>, Option<String>), json::Error> {
    let (mut name, mut mail) = (None, None);
    if reader.null()? {
        return Ok((name, mail));
    }
    reader.begin_object()?;
    while let Some(member) = reader.member()? {
        if member != "user" {
            reader.skip()?;
            continue;
        }
        // `"user": null` is an identity without a user (`null()` consumed
        // the value).
        if reader.null()? {
            continue;
        }
        reader.begin_object()?;
        while let Some(field) = reader.member()? {
            match field.as_str() {
                "displayName" => name = reader.optional_string()?,
                "email" => {
                    mail = reader
                        .optional_string()?
                        .filter(|value| plain_address(value))
                        .map(|value| value.to_ascii_lowercase());
                }
                _ => reader.skip()?,
            }
        }
    }
    Ok((name.filter(|name| !name.is_empty()), mail))
}

/// An address used only for comparison: printable ASCII with one `@`.
fn plain_address(value: &str) -> bool {
    value.len() <= 320
        && value.bytes().all(|byte| byte.is_ascii_graphic())
        && value.bytes().filter(|&byte| byte == b'@').count() == 1
}

/// `listItem.fields`: the site title and the folder path below the site.
/// Returns the site URL when it is an allowed link.
fn read_list_item(
    reader: &mut Reader<'_>,
    file: &mut File,
) -> Result<Option<AllowedUrl>, json::Error> {
    if reader.null()? {
        return Ok(None);
    }
    reader.begin_object()?;
    let (mut parent, mut site) = (None, None);
    while let Some(member) = reader.member()? {
        if member != "fields" {
            reader.skip()?;
            continue;
        }
        if reader.null()? {
            continue;
        }
        reader.begin_object()?;
        while let Some(field) = reader.member()? {
            match field.as_str() {
                "siteTitle" => file.site = reader.optional_string()?,
                "parentLink" => parent = reader.optional_string()?,
                "spSiteURL" => site = reader.optional_string()?,
                _ => reader.skip()?,
            }
        }
    }
    let site = site.map(|site| String::from(site.trim_end_matches('/')));
    file.folder = parent.zip(site.as_deref()).and_then(|(parent, site)| {
        // The site must be an allowed link itself (an https SharePoint URL).
        AllowedUrl::new(site).ok()?;
        let rest = parent
            .strip_prefix(site)?
            .strip_prefix('/')?
            .trim_matches('/');
        (!rest.is_empty()).then(|| String::from(rest))
    });
    Ok(site.and_then(|site| AllowedUrl::new(&site).ok()))
}

/// Version 7 adds labels and sharing metadata; version 6 remains readable.
const FILES_VERSION: u8 = 7;

fn optional(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn time(seconds: i64) -> Option<DateTime> {
    (seconds != i64::MIN)
        .then(|| DateTime::from_seconds(seconds))
        .flatten()
}

/// The stored form of `files.bin`: display and sharing metadata in Graph's
/// order. Links are stored as text and checked again when read.
#[must_use]
pub fn encode_files(files: &[File]) -> Vec<u8> {
    encode_feed(files, false)
}

/// Store a Search feed and whether more results were available.
#[must_use]
pub fn encode_feed(files: &[File], partial: bool) -> Vec<u8> {
    let mut writer = crate::codec::Writer::default();
    writer.u8(FILES_VERSION);
    writer.u8(u8::from(partial));
    let count = files.len().min(MAX_FILES);
    writer.u16(u16::try_from(count).unwrap_or(0));
    for file in files.iter().take(count) {
        writer.text(&file.id);
        writer.text(&file.name);
        writer.text(file.link.as_ref().map_or("", AllowedUrl::as_str));
        writer.i64(file.modified.map_or(i64::MIN, DateTime::seconds));
        writer.text(file.modifier.as_deref().unwrap_or_default());
        writer.text(file.modifier_mail.as_deref().unwrap_or_default());
        writer.i64(file.created.map_or(i64::MIN, DateTime::seconds));
        writer.text(file.creator.as_deref().unwrap_or_default());
        writer.text(file.creator_mail.as_deref().unwrap_or_default());
        writer.text(file.site.as_deref().unwrap_or_default());
        writer.text(file.folder.as_deref().unwrap_or_default());
        writer.i64(file.opened.map_or(i64::MIN, DateTime::seconds));
        writer.text(file.container.as_ref().map_or("", AllowedUrl::as_str));
        writer.u8(u8::from(file.sharepoint_ids.is_some()));
        if let Some(ids) = &file.sharepoint_ids {
            for value in [
                ids.list_id.as_deref(),
                ids.list_item_id.as_deref(),
                ids.list_item_unique_id.as_deref(),
                ids.site_id.as_deref(),
                ids.web_id.as_deref(),
                ids.site_url.as_ref().map(AllowedUrl::as_str),
            ] {
                writer.text(value.unwrap_or_default());
            }
        }
        writer.u8(u8::from(file.sensitivity.is_some()));
        if let Some(label) = &file.sensitivity {
            let name = if label.display_name.len() > crate::codec::MAX_FIELD {
                label.display_name.trim_start()
            } else {
                &label.display_name
            };
            writer.text(name);
            writer.text(label.tooltip.as_deref().unwrap_or_default());
            writer.u8(u8::from(label.color.is_some()));
            if let Some(color) = label.color {
                for channel in color {
                    writer.u8(channel);
                }
            }
            writer.u8(match label.is_encrypted {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            });
        }
    }
    writer.0
}

/// Reads `files.bin`. Fails closed on a version, count or field error.
#[must_use]
pub fn decode_files(bytes: &[u8]) -> Option<Vec<File>> {
    decode_feed(bytes).map(|feed| feed.files)
}

/// Reads the cached Search feed and its partial-results flag.
#[must_use]
pub fn decode_feed(bytes: &[u8]) -> Option<Feed> {
    let mut reader = crate::codec::Reader(bytes);
    let version = reader.u8()?;
    if version != FILES_VERSION && version != 6 {
        return None;
    }
    let partial = match reader.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let count = usize::from(reader.u16()?);
    if count > MAX_FILES {
        return None;
    }
    let mut files = Vec::with_capacity(count);
    for _ in 0..count {
        let id = reader.text()?;
        let name = reader.text()?;
        let link = reader.text()?;
        let modified = reader.i64()?;
        let editor = reader.text()?;
        let mut file = File {
            id,
            name,
            link: AllowedUrl::new(&link).ok(),
            modified: time(modified),
            modifier: optional(editor),
            modifier_mail: optional(reader.text()?),
            created: time(reader.i64()?),
            creator: optional(reader.text()?),
            creator_mail: optional(reader.text()?),
            site: optional(reader.text()?),
            folder: optional(reader.text()?),
            opened: time(reader.i64()?),
            container: AllowedUrl::new(&reader.text()?).ok(),
            sharepoint_ids: None,
            sensitivity: None,
        };
        if version == FILES_VERSION {
            match reader.u8()? {
                0 => {}
                1 => {
                    file.sharepoint_ids = Some(SharePointIds {
                        list_id: optional(reader.text()?),
                        list_item_id: optional(reader.text()?),
                        list_item_unique_id: optional(reader.text()?),
                        site_id: optional(reader.text()?),
                        web_id: optional(reader.text()?),
                        site_url: AllowedUrl::new(&reader.text()?)
                            .ok()
                            .filter(AllowedUrl::is_sharepoint),
                    });
                }
                _ => return None,
            }
            match reader.u8()? {
                0 => {}
                1 => {
                    let display_name = reader.text()?;
                    let tooltip = optional(reader.text()?);
                    let color = match reader.u8()? {
                        0 => None,
                        1 => Some([reader.u8()?, reader.u8()?, reader.u8()?]),
                        _ => return None,
                    };
                    let is_encrypted = match reader.u8()? {
                        0 => None,
                        1 => Some(false),
                        2 => Some(true),
                        _ => return None,
                    };
                    if display_name.trim().is_empty() {
                        return None;
                    }
                    file.sensitivity = Some(SensitivityLabel {
                        display_name,
                        tooltip,
                        color,
                        is_encrypted,
                    });
                }
                _ => return None,
            }
        }
        if file.name.is_empty() {
            return None;
        }
        // A record whose ID fails the stable-ID policy is dropped
        // (docs/data-sync-design.md "Stable IDs"); the others are read.
        // A store written before Search repeats were dropped can hold one
        // item twice: the first is kept, so the feed shows it once.
        if !stable_id(&file.id) || files.iter().any(|known: &File| known.id == file.id) {
            continue;
        }
        files.push(file);
    }
    reader.is_empty().then_some(Feed {
        files,
        partial,
        hit_count: 0,
        correction: None,
    })
}

/// Between a Files row's parts ("`OneDrive` • Avery ...").
/// Calendar and People keep " · ".
pub const SEPARATOR: &str = " \u{2022} ";

/// What a row's activity sentence describes. Only what the data
/// supports: the last modification, the creation (for Created results),
/// and "Shared with you" only for results of the shared-with-me query.
/// "opened" only for the user's own use ([`File::own_use`]): Search has no
/// access activity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verb {
    Modified,
    Created,
    Shared,
}

impl File {
    /// The timestamp the row's sentence uses for `verb`.
    #[must_use]
    pub fn time(&self, verb: Verb) -> Option<DateTime> {
        match verb {
            Verb::Created if self.creator.is_some() || self.created.is_some() => self.created,
            _ => self.own_use().map_or(self.modified, |(_, time)| Some(time)),
        }
    }

    /// The user's own latest use of a "Recent files" item: "modified" or
    /// "opened", whichever is later, and when. `None` for Search results.
    #[must_use]
    pub fn own_use(&self) -> Option<(&'static str, DateTime)> {
        let opened = self.opened?;
        Some(match self.modified {
            Some(modified) if modified.seconds() >= opened.seconds() => ("modified", modified),
            _ => ("opened", opened),
        })
    }
}

/// Characters of the location kept in a row (the spec caps it at 150 px).
const LOCATION_CHARACTERS: usize = 24;

/// "<Who> <verb> this <when>", with "You" for the signed-in user (`me`,
/// a lower-case address); missing parts are left out.
fn sentence(
    who: Option<&str>,
    mail: Option<&str>,
    verb: &str,
    when: Option<&str>,
    me: Option<&str>,
) -> String {
    let own = me.is_some() && mail == me;
    let who = if own { Some("You") } else { who };
    let mut text = String::new();
    if let Some(who) = who {
        text.push_str(who);
        text.push(' ');
        text.push_str(verb);
        text.push_str(" this");
    } else {
        // The verb is a fixed ASCII word ("created", "modified"): ASCII
        // case mapping avoids linking the Unicode case tables.
        let mut chars = verb.chars();
        if let Some(first) = chars.next() {
            text.push(first.to_ascii_uppercase());
            text.push_str(chars.as_str());
        }
    }
    if let Some(when) = when {
        text.push(' ');
        text.push_str(when);
    }
    text
}

/// A "Recent files" or "Results" row: the type tile from the real extension,
/// the name without its extension, and "<location> · <activity>", for
/// example "`OneDrive` • You modified this 3 h ago". `when` is the relative
/// time of [`File::time`] for `verb`; `me` is the user's address in lower
/// case. A row whose link can't be opened keeps this line; only its open
/// actions are disabled (`Row::actionable`).
#[must_use]
pub fn feed_row(file: &File, verb: Verb, when: Option<&str>, me: Option<&str>) -> Row {
    let mut parts: Vec<String> = Vec::new();
    if let Some(location) = file.location() {
        let mut short: String = location.chars().take(LOCATION_CHARACTERS).collect();
        if short.len() < location.len() {
            short.push('\u{2026}');
        }
        parts.push(short);
    }
    if verb == Verb::Shared {
        parts.push(String::from("Shared with you"));
    }
    let created = verb == Verb::Created && (file.creator.is_some() || file.created.is_some());
    let activity = if let (Some((done, _)), false) = (file.own_use(), created) {
        sentence(Some("You"), None, done, when, None)
    } else if created {
        sentence(
            file.creator.as_deref(),
            file.creator_mail.as_deref(),
            "created",
            when,
            me,
        )
    } else if file.modifier.is_some() || when.is_some() {
        sentence(
            file.modifier.as_deref(),
            file.modifier_mail.as_deref(),
            "modified",
            when,
            me,
        )
    } else {
        String::new()
    };
    if !activity.is_empty() {
        parts.push(activity);
    }
    let mut row = Row::new(
        file.id.clone(),
        Leading::File {
            kind: Kind::from_name(&file.name),
            extension: icon_extension(&file.name),
        },
        display_name(&file.name),
        &crate::text::join(&parts, SEPARATOR),
        file.link.is_some(),
    );
    row.sensitivity = file.sensitivity.as_ref().map(SensitivityLabel::for_display);
    row
}
