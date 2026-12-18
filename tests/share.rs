use companion::files::{File, parse_search};
use companion::share::{account, request, shareable};

const LIST: &str = "0f0e0d0c-0b0a-4908-8706-050403020100";

/// A Search hit as Graph returns it: `sharepointIds.siteUrl` is empty and
/// the site comes from the list item's `spSiteURL`.
fn hit(host: &str, name: &str, list_item: &str) -> File {
    let body = format!(
        r#"{{"value":[{{"hitsContainers":[{{"hits":[{{"hitId":"hit-1","resource":{{
        "name":"{name}",
        "webUrl":"https://{host}/sites/garden/Shared%20Documents/Plan.docx",
        "listItem":{{"fields":{{"spSiteURL":"https://{host}/sites/garden"}}}},
        "parentReference":{{"sharepointIds":{{"listId":"{LIST}","listItemId":"{list_item}"}}}}
        }}}}]}}]}}]}}"#
    );
    parse_search(body.as_bytes()).unwrap().files.remove(0)
}

#[test]
fn the_site_comes_from_the_list_item_when_search_omits_it() {
    let file = hit("contoso.sharepoint.com", "Plan.docx", "42");
    let site = file.sharepoint_ids.as_ref().unwrap().site_url.as_ref();
    assert_eq!(
        site.unwrap().as_str(),
        "https://contoso.sharepoint.com/sites/garden"
    );
    assert!(shareable(&file));
    let other = hit("evil.example", "Plan.docx", "42");
    assert!(other.sharepoint_ids.unwrap().site_url.is_none());
}

#[test]
fn the_request_names_the_item_and_escapes_text() {
    let file = hit("contoso.sharepoint.com", r#"Plan \"v2\".docx"#, "42");
    assert_eq!(
        request(&file, "ABC-1").unwrap(),
        concat!(
            r#"{"function":"launchsharedialog","args":{"version":1,"CID":"ABC-1","#,
            r#""driveType":"documentLibrary","HWND":"0","itemInfo":{"#,
            r#""itemName":"Plan \"v2\".docx","isFolder":false,"listItemId":"42","#,
            r#""listId":"0f0e0d0c-0b0a-4908-8706-050403020100","#,
            r#""siteUrl":"https://contoso.sharepoint.com/sites/garden","#,
            r#""webUrl":"https://contoso.sharepoint.com/sites/garden/Shared%20Documents/Plan.docx"}}}"#,
        )
    );
    let personal = hit("contoso-my.sharepoint.com", "Plan.docx", "7");
    assert!(
        request(&personal, "ABC")
            .unwrap()
            .contains(r#""driveType":"business""#)
    );
}

#[test]
fn incomplete_or_malformed_identifiers_are_not_shareable() {
    for list_item in ["0", "042", "4a", "12345678901", ""] {
        let file = hit("contoso.sharepoint.com", "Plan.docx", list_item);
        assert!(!shareable(&file), "{list_item}");
        assert!(request(&file, "ABC").is_none());
    }
    let mut file = hit("contoso.sharepoint.com", "Plan.docx", "42");
    file.sharepoint_ids.as_mut().unwrap().list_id = Some(format!("{{{LIST}}}"));
    assert!(!shareable(&file));
    file.sharepoint_ids = None;
    assert!(!shareable(&file));
}

#[test]
fn exactly_one_account_must_match_the_tenant() {
    let accounts = [("tenant-a", "abc123"), ("tenant-b", "def456")];
    assert_eq!(account(accounts, "TENANT-A").as_deref(), Some("ABC123"));
    assert_eq!(account(accounts, "tenant-c"), None);
    assert_eq!(account(accounts, ""), None);
    assert_eq!(
        account([("tenant-a", "abc"), ("tenant-a", "def")], "tenant-a"),
        None
    );
    for id in ["", "not hex", &"a".repeat(65)] {
        assert_eq!(account([("tenant-a", id)], "tenant-a"), None, "{id}");
    }
}
