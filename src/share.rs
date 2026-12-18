//! The request that asks the installed `OneDrive` client to open its Share
//! dialog for a cloud file (issue #5). The native adapter is `ffi::share`.
//! Opening the dialog changes no access.

use alloc::string::String;

use crate::files::File;
use crate::json::push_string;

/// The longest account ID accepted from the `OneDrive` settings.
const MAX_ACCOUNT: usize = 64;

/// Whether `file` carries everything the Share request needs: the list and
/// list item IDs from Search and a `SharePoint` site URL.
#[must_use]
pub fn shareable(file: &File) -> bool {
    !file.name.is_empty()
        && file.sharepoint_ids.as_ref().is_some_and(|ids| {
            ids.site_url.is_some()
                && ids.list_id.as_deref().is_some_and(guid)
                && ids.list_item_id.as_deref().is_some_and(item_number)
        })
}

/// The `OneDrive` account to use: the account ID (upper case) of the one
/// configured work account whose tenant is `tenant`. No match, more than
/// one match or an invalid ID gives `None`, so the action stays hidden.
#[must_use]
pub fn account<'a>(
    accounts: impl IntoIterator<Item = (&'a str, &'a str)>,
    tenant: &str,
) -> Option<String> {
    if tenant.is_empty() {
        return None;
    }
    let mut found = None;
    for (account_tenant, id) in accounts {
        if !account_tenant.eq_ignore_ascii_case(tenant) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(id);
    }
    let id = found?;
    (!id.is_empty()
        && id.len() <= MAX_ACCOUNT
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-'))
    .then(|| id.to_ascii_uppercase())
}

/// The Share request for `file` in `account` (from [`account`]), or `None`
/// when the file is not [`shareable`]. The dialog has no owner window.
#[must_use]
pub fn request(file: &File, account: &str) -> Option<String> {
    if !shareable(file) {
        return None;
    }
    let ids = file.sharepoint_ids.as_ref()?;
    let site = ids.site_url.as_ref()?;
    let personal = site
        .as_str()
        .split('/')
        .nth(2)
        .and_then(|host| host.split('.').next())
        .is_some_and(|label| label.ends_with("-my"));
    let mut out = String::with_capacity(256 + file.name.len() + site.as_str().len());
    out.push_str(r#"{"function":"launchsharedialog","args":{"version":1,"CID":"#);
    push_string(&mut out, account);
    out.push_str(r#","driveType":"#);
    out.push_str(if personal {
        r#""business""#
    } else {
        r#""documentLibrary""#
    });
    out.push_str(r#","HWND":"0","itemInfo":{"itemName":"#);
    push_string(&mut out, &file.name);
    out.push_str(r#","isFolder":false,"listItemId":"#);
    push_string(&mut out, ids.list_item_id.as_deref()?);
    out.push_str(r#","listId":"#);
    push_string(&mut out, ids.list_id.as_deref()?);
    out.push_str(r#","siteUrl":"#);
    push_string(&mut out, site.as_str());
    if let Some(link) = &file.link {
        out.push_str(r#","webUrl":"#);
        push_string(&mut out, link.as_str());
    }
    out.push_str("}}}");
    Some(out)
}

/// A list ID: a GUID with dashes and no braces, as Graph returns it.
fn guid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// A list item ID: a positive decimal number.
fn item_number(value: &str) -> bool {
    (1..=10).contains(&value.len())
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && !value.starts_with('0')
}
