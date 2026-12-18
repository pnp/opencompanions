use companion::url::{AllowedUrl, Contact, OfficeApp, OfficeUri};

#[test]
fn accepts_only_normalized_approved_https_hosts() {
    for (input, expected) in [
        (
            "HTTPS://TEAMS.MICROSOFT.COM:443/join",
            "https://teams.microsoft.com:443/join",
        ),
        (
            "https://OUTLOOK.OFFICE.COM/a",
            "https://outlook.office.com/a",
        ),
        (
            "https://outlook.office365.com/?item=1",
            "https://outlook.office365.com/?item=1",
        ),
        (
            "https://example.sharepoint.com/path",
            "https://example.sharepoint.com/path",
        ),
        (
            "https://tenant-my.sharepoint.com/path",
            "https://tenant-my.sharepoint.com/path",
        ),
        (
            "https://teams.microsoft.com/🌱?view=1#item",
            "https://teams.microsoft.com/🌱?view=1#item",
        ),
        (
            "https://teams.microsoft.com?view=1",
            "https://teams.microsoft.com?view=1",
        ),
        (
            "https://teams.microsoft.com#item",
            "https://teams.microsoft.com#item",
        ),
    ] {
        assert_eq!(AllowedUrl::new(input).unwrap().as_str(), expected);
    }
    assert!(
        AllowedUrl::new("https://teams.microsoft.com/")
            .unwrap()
            .is_teams()
    );
    assert!(
        !AllowedUrl::new("https://outlook.office.com/")
            .unwrap()
            .is_teams()
    );
}

/// Search returns `SharePoint` `webUrl`s with raw spaces in folder and file
/// names (175 of 200 in a live feed on 2026-11-08); they were all refused,
/// so every such file showed "Link unavailable".
#[test]
fn spaces_after_the_authority_are_percent_encoded_and_nothing_else_is_relaxed() {
    let url = AllowedUrl::new(
        "https://contoso.sharepoint.com/sites/Team/Shared Documents/Q1 plan.docx?web=1 2",
    )
    .unwrap();
    assert_eq!(
        url.as_str(),
        "https://contoso.sharepoint.com/sites/Team/Shared%20Documents/Q1%20plan.docx?web=1%202"
    );
    assert!(!url.as_str().contains(' '));
    // The desktop path gets the encoded form, never a raw space.
    let desktop = OfficeUri::new(
        &AllowedUrl::new("https://contoso.sharepoint.com/a b/Plan.docx").unwrap(),
        "Plan.docx",
    )
    .unwrap();
    assert_eq!(
        desktop.as_str(),
        "ms-word:ofe|u|https://contoso.sharepoint.com/a%20b/Plan.docx"
    );
    assert!(AllowedUrl::new("https://teams.microsoft.com/l/meetup-join/a b").is_err());
    assert!(AllowedUrl::new("https://outlook.office.com/calendar/a b").is_err());
    for hostile in [
        "https://contoso.sharepoint.com /x",
        "https://teams.microsoft.com @evil.example/x",
        "https:// contoso.sharepoint.com/x",
        " https://contoso.sharepoint.com/x",
        "https://contoso.sharepoint.com/a\tb",
        "https://contoso.sharepoint.com/a\u{a0}b",
        "https://contoso.sharepoint.com/a\u{2003}b",
        "https://contoso.sharepoint.com/a\nb",
        "https://contoso.sharepoint.com/a \"b",
    ] {
        assert!(AllowedUrl::new(hostile).is_err(), "{hostile:?}");
    }
}

/// Microsoft's pre-production `SharePoint` pair is approved by exact host
/// (decisions log, 2026-11-09): most of a dogfood tenant's live files link
/// there. No wider wildcard comes with it.
#[test]
fn the_pre_production_sharepoint_pair_is_allowed_by_exact_host_only() {
    for allowed in [
        "https://microsoft.sharepoint-df.com/sites/Team/Plan.docx",
        "https://microsoft-my.sharepoint-df.com/personal/a_b/Documents/Plan.docx",
        "HTTPS://MICROSOFT-MY.SHAREPOINT-DF.COM/personal/a b/Plan.docx",
        "https://microsoft.sharepoint-df.com:443/x",
    ] {
        let url = AllowedUrl::new(allowed).unwrap();
        assert!(url.is_sharepoint(), "{allowed:?}");
        assert!(!url.as_str().contains(' '));
    }
    assert_eq!(
        office(
            "https://microsoft-my.sharepoint-df.com/personal/a_b/Documents/Plan.docx",
            "Plan.docx"
        )
        .unwrap()
        .as_str(),
        "ms-word:ofe|u|https://microsoft-my.sharepoint-df.com/personal/a_b/Documents/Plan.docx"
    );
    for hostile in [
        "https://evil.sharepoint-df.com/x",
        "https://contoso.sharepoint-df.com/x",
        "https://sharepoint-df.com/x",
        "https://.sharepoint-df.com/x",
        "https://xmicrosoft.sharepoint-df.com/x",
        "https://microsoftx.sharepoint-df.com/x",
        "https://microsoft-myx.sharepoint-df.com/x",
        "https://microsoft.sharepoint-df.com.evil.example/x",
        "https://microsoft-my.sharepoint-df.com.evil.example/x",
        "https://microsoft.sharepoint-df.com./x",
        "https://microsoft-my.sharepoint-df.com@evil.example/x",
        "https://evil.example@microsoft.sharepoint-df.com/x",
        "https://evil.example/microsoft.sharepoint-df.com",
        "https://evil.example?microsoft.sharepoint-df.com",
        "https://a.microsoft.sharepoint-df.com/x",
        "https://microsoft.sharepoint-df.co/x",
        "https://microsoft.sharepoint-dfcom/x",
        "https://microsoft.sharepoint-df.com:8443/x",
        "https://xn--microsoft-8ya.sharepoint-df.com/x",
        "https://microsoft\u{2024}sharepoint-df.com/x",
        "https://microsoft.sharepoint\u{2011}df.com/x",
        "http://microsoft.sharepoint-df.com/x",
        "https://microsoft.sharepoint-df.com /x",
    ] {
        assert!(AllowedUrl::new(hostile).is_err(), "{hostile:?}");
    }
}

#[test]
fn rejects_attacker_controlled_authorities_and_characters() {
    assert!(
        AllowedUrl::new(
            "https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/"
        )
        .is_err(),
        "the fixed help action must not expand document permissions"
    );
    for input in [
        "https://teams.microsoft.com@evil.com/",
        "https://teams.microsoft.com.evil.com/",
        "https://teams.microsoft.com./",
        "https://teams.microsoft.com:444/",
        "https://teams.microsoft.com:443:444/",
        "https://teams.microsoft.com\\@evil.com/",
        "https://teams.microsoft.com/%0A hello",
        "https://teams.microsoft.com/\nnext",
        "https://teams.microsoft.com/\0",
        "https://te%61ms.microsoft.com/",
        "https://xn--example.sharepoint.com/",
        "https://tést.sharepoint.com/",
        "https://teams.microsoft.com🌱/path",
        "https://sharepoint.com/",
        "https://a.b.sharepoint.com/",
        "https://-tenant.sharepoint.com/",
        "https://tenant-.sharepoint.com/",
        "https://tenant_.sharepoint.com/",
        "javascript:alert(1)",
        "file://teams.microsoft.com/a",
        "ms-teams://teams.microsoft.com/a",
        "//teams.microsoft.com/",
        "https://[::1]/",
        " https://teams.microsoft.com/",
        "https://teams.microsoft.com/\"--flag",
        "https://teams.microsoft.com/<a>",
    ] {
        assert!(AllowedUrl::new(input).is_err(), "accepted {input:?}");
    }
}

fn office(url: &str, name: &str) -> Result<OfficeUri, ()> {
    let url = AllowedUrl::new(url).map_err(|_| ())?;
    OfficeUri::new(&url, name).map_err(|_| ())
}

#[test]
fn office_uri_opens_sharepoint_files_in_the_matching_app() {
    for (url, name, expected, app) in [
        (
            "https://contoso.sharepoint.com/sites/a/Shared%20Documents/Plan.docx",
            "Plan.docx",
            "ms-word:ofe|u|https://contoso.sharepoint.com/sites/a/Shared%20Documents/Plan.docx",
            OfficeApp::Word,
        ),
        (
            "https://CONTOSO-my.sharepoint.com/personal/u/Documents/Budget.XLSX?web=1",
            "Budget.XLSX",
            "ms-excel:ofe|u|https://contoso-my.sharepoint.com/personal/u/Documents/Budget.XLSX?web=1",
            OfficeApp::Excel,
        ),
        (
            "https://contoso.sharepoint.com/Q1's%20plan.doc",
            "Q1's plan.doc",
            "ms-word:ofe|u|https://contoso.sharepoint.com/Q1's%20plan.doc",
            OfficeApp::Word,
        ),
        (
            "https://contoso.sharepoint.com/Deck.ppt#slide=2",
            "deck.PPT",
            "ms-powerpoint:ofe|u|https://contoso.sharepoint.com/Deck.ppt#slide=2",
            OfficeApp::PowerPoint,
        ),
    ] {
        let uri = office(url, name).unwrap();
        assert_eq!(uri.as_str(), expected);
        assert_eq!(uri.app(), app);
    }
}

#[test]
fn office_uri_rejects_hostile_and_mismatched_input() {
    for (url, name) in [
        // Not a SharePoint or OneDrive host.
        ("https://teams.microsoft.com/l/file/Plan.docx", "Plan.docx"),
        ("https://outlook.office.com/Plan.docx", "Plan.docx"),
        // Not allowed URLs at all.
        ("javascript:alert(1)//Plan.docx", "Plan.docx"),
        ("file://contoso.sharepoint.com/Plan.docx", "Plan.docx"),
        (
            "ms-word:ofe|u|https://contoso.sharepoint.com/Plan.docx",
            "Plan.docx",
        ),
        (
            "https://contoso.sharepoint.com.evil.com/Plan.docx",
            "Plan.docx",
        ),
        (
            "https://contoso.sharepoint.com@evil.com/Plan.docx",
            "Plan.docx",
        ),
        // Characters that could change the command or its arguments.
        (
            "https://contoso.sharepoint.com/a|ofv|u|x/Plan.docx",
            "Plan.docx",
        ),
        (
            "https://contoso.sharepoint.com/a%7Cofv/Plan.docx",
            "Plan.docx",
        ),
        (
            "https://contoso.sharepoint.com/a%7cofv/Plan.docx",
            "Plan.docx",
        ),
        ("https://contoso.sharepoint.com/a\"b/Plan.docx", "Plan.docx"),
        ("https://contoso.sharepoint.com/a^b/Plan.docx", "Plan.docx"),
        ("https://contoso.sharepoint.com/a`b/Plan.docx", "Plan.docx"),
        ("https://contoso.sharepoint.com/{a}/Plan.docx", "Plan.docx"),
        ("https://contoso.sharepoint.com/ä/Plan.docx", "Plan.docx"),
        ("https://contoso.sharepoint.com/a\tb/Plan.docx", "Plan.docx"),
        // Unlisted, macro-enabled, disguised or missing extensions.
        ("https://contoso.sharepoint.com/Run.exe", "Run.exe"),
        ("https://contoso.sharepoint.com/Plan.docm", "Plan.docm"),
        ("https://contoso.sharepoint.com/Plan.xlsm", "Plan.xlsm"),
        (
            "https://contoso.sharepoint.com/Plan.docx.exe",
            "Plan.docx.exe",
        ),
        ("https://contoso.sharepoint.com/Plan.docx.", "Plan.docx."),
        ("https://contoso.sharepoint.com/docx", "docx"),
        ("https://contoso.sharepoint.com/.docx", ".docx"),
        ("https://contoso.sharepoint.com/Plan.docxx", "Plan.docxx"),
        // The URL must name a file of the same type as the name.
        ("https://contoso.sharepoint.com/sites/a", "Plan.docx"),
        ("https://contoso.sharepoint.com/Plan.xlsx", "Plan.docx"),
        ("https://contoso.sharepoint.com/Plan.doc", "Plan.docx"),
        (
            "https://contoso.sharepoint.com/Doc.aspx?file=Plan.docx",
            "Plan.docx",
        ),
        (
            "https://contoso.sharepoint.com/Plan.exe?x=Plan.docx",
            "Plan.docx",
        ),
        (
            "https://contoso.sharepoint.com/Plan.exe#Plan.docx",
            "Plan.docx",
        ),
        ("https://contoso.sharepoint.com", "Plan.docx"),
    ] {
        assert!(office(url, name).is_err(), "accepted {url:?} / {name:?}");
    }
}

#[test]
fn contact_links_take_only_plain_addresses_on_fixed_hosts() {
    for (kind, expected) in [
        (
            Contact::Call,
            "https://teams.microsoft.com/l/call/0/0?users=ana.b%2Btag@contoso.example",
        ),
        (
            Contact::Video,
            "https://teams.microsoft.com/l/call/0/0?withVideo=true&users=ana.b%2Btag@contoso.example",
        ),
        (
            Contact::Chat,
            "https://teams.microsoft.com/l/chat/0/0?users=ana.b%2Btag@contoso.example",
        ),
        (
            Contact::Mail,
            "https://outlook.office.com/mail/deeplink/compose?to=ana.b%2Btag@contoso.example",
        ),
    ] {
        let url = AllowedUrl::contact(kind, "ana.b+tag@contoso.example").unwrap();
        assert_eq!(url.as_str(), expected);
        assert_eq!(url.is_teams(), kind != Contact::Mail);
        // The built link passes the general allowlist unchanged.
        assert_eq!(AllowedUrl::new(url.as_str()).unwrap(), url);
    }

    for hostile in [
        "",
        "ana",
        "@contoso.example",
        "ana@",
        "ana@contoso",
        "ana@.contoso.example",
        "ana@contoso.example.",
        "ana@b@contoso.example",
        "ana@contoso.example&users=x@evil.example",
        "ana@contoso.example#x",
        "ana@contoso.example/x",
        "ana@contoso.example?x",
        "ana%40@contoso.example",
        "ana b@contoso.example",
        "ana@contoso.example\n",
        "\u{e5}na@contoso.example",
        "javascript:alert(1)@contoso.example",
    ] {
        for kind in [Contact::Call, Contact::Video, Contact::Chat, Contact::Mail] {
            assert!(AllowedUrl::contact(kind, hostile).is_none(), "{hostile:?}");
        }
    }
    let long = format!("{}@contoso.example", "a".repeat(240));
    assert!(AllowedUrl::contact(Contact::Mail, &long).is_none());
}

#[test]
fn outlook_new_event_uses_the_fixed_validated_compose_destination() {
    let url = AllowedUrl::outlook_new_event().unwrap();
    assert_eq!(
        url.as_str(),
        "https://outlook.office.com/calendar/deeplink/compose?path=/calendar/action/compose&rru=addevent"
    );
    assert_eq!(AllowedUrl::new(url.as_str()).unwrap(), url);
    assert!(!url.is_teams());
}
