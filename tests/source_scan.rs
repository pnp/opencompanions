//! The source-level privacy scan that `build.rs` runs over `src/`.

#[path = "../build/source_scan.rs"]
mod source_scan;

use source_scan::{Kind, scan};

fn kinds(source: &str) -> Vec<(usize, Kind)> {
    scan(source)
        .into_iter()
        .map(|finding| (finding.line, finding.kind))
        .collect()
}

#[test]
fn approved_hosts_code_and_com_interface_ids_pass() {
    let source = r##"
/// Calls https://graph.microsoft.com/v1.0/me, fetches icons from
/// res.cdn.office.net, and opens teams.microsoft.com, outlook.office.com,
/// outlook.office365.com or contoso-my.sharepoint.com,
/// and the exact pre-production pair microsoft.sharepoint-df.com and
/// microsoft-my.sharepoint-df.com.
/// Organizational ID token issuers: sts.windows.net and login.microsoftonline.com.
const HOSTS: &[u8] = b"\0graph.microsoft.com\0.sharepoint.com\0";
const RAW: &str = r#"https://outlook.office.com/calendar"#;
fn field(start: Time, end: Time) -> bool { start.local < end.local && self.test }
const QUOTE: char = '"'; const ESCAPED: char = '\''; fn lifetime<'a>(x: &'a str) {}
let synthetic = "ada@contoso.example plan.docx v1.0 Files.Read.All";
/// `IID_IAccPropServices` (oleacc.idl).
const IID_ACC_PROP_SERVICES: GUID =
    GUID::from_u128(0x6e26_e776_04f0_495d_80e4_3330_352e_3169);
const CLSID_SAMPLE: &str = "00000000-0000-0000-c000-000000000046";
const GUID_PIXEL_FORMAT: GUID = GUID::from_u128(0x6fdd_c324_4e03_4bfe_b185_3d77_768d_c910);
let header = "Authorization: Bearer "; // Bearer authentication, never logged.
"##;
    assert_eq!(kinds(source), []);
}

#[test]
fn meeting_provider_hosts_are_exact_privacy_exceptions() {
    for host in ["zoom.us", "meet.google.com", "webex.com"] {
        assert!(kinds(&format!("let host = \"{host}\";")).is_empty());
        assert_eq!(
            kinds(&format!("let host = \"{host}.evil.net\";")),
            [(1, Kind::Host)]
        );
    }
}

#[test]
fn work_iq_help_exception_accepts_only_the_complete_public_url() {
    let url = "https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/";
    assert!(kinds(&format!("let url = \"\\0{url}\\0\";")).is_empty());
    for rejected in [
        format!("{url}private"),
        format!("{url}?tenant=private"),
        url.replace("learn.microsoft.com", "learn.microsoft.com.evil.net"),
        url.replace("learn.microsoft.com", "private.learn.microsoft.com"),
        String::from("https://learn.microsoft.com/"),
    ] {
        assert_eq!(
            kinds(&format!("let url = \"{rejected}\";")),
            [(1, Kind::Host)]
        );
    }
    assert_eq!(
        kinds(&format!(
            "let urls = (\"{url}\", \"https://private.corp/\");"
        )),
        [(1, Kind::Host)]
    );
}

#[test]
fn foreign_hosts_in_literals_and_comments_are_found() {
    let source = r##"let a = "https://contoso.com/path";
// See build01.corp for the internal mirror.
/* nested /* comment */ still text: intranet.internal */
let b = "https://teams.microsoft.com.evil.net/";
let c = r#"raw "quoted" fileserver.local"#;
let d = "escaped \"quote\" then example.org";
let e = "upper-case HOST.Example.COM";
let f = "contoso.sharepoint-df.com";
let g = "https://login.microsoftonline.com.evil.net/";
"##;
    assert_eq!(
        kinds(source),
        [
            (1, Kind::Host),
            (2, Kind::Host),
            (3, Kind::Host),
            (4, Kind::Host),
            (5, Kind::Host),
            (6, Kind::Host),
            (7, Kind::Host),
            (8, Kind::Host),
            (9, Kind::Host),
        ]
    );
    assert_eq!(Kind::Host.describe(), "hostname outside the allowlist");
}

#[test]
fn guid_shaped_literals_outside_interface_ids_are_found() {
    let source = r#"let tenant = "12345678-9abc-4def-8123-456789abcdef";
const APP: u128 = 0x1f676c76_80e1_4239_95bb_83d0f6d0da78;
let braced = "{1F676C76-80E1-4239-95BB-83D0F6D0DA78}";
let fine = "00000000-0000"; let short = 0x1234_5678;
"#;
    assert_eq!(
        kinds(source),
        [(1, Kind::Guid), (2, Kind::Guid), (3, Kind::Guid)]
    );
    assert!(Kind::Guid.describe().contains("GUID"));
}

#[test]
fn selected_public_native_client_exception_is_exact() {
    assert!(kinds(r#"const CLIENT: &str = "7acd1687-fdfb-43f1-814d-f3e8bb8d604a";"#).is_empty());
    for source in [
        r#"let clients = ("7acd1687-fdfb-43f1-814d-f3e8bb8d604a", "12345678-9abc-4def-8123-456789abcdef");"#,
        r#"let client = "7acd1687-fdfb-43f1-814d-f3e8bb8d604b";"#,
    ] {
        assert_eq!(kinds(source), [(1, Kind::Guid)]);
    }
}

#[test]
fn token_shaped_values_are_found() {
    let source = concat!(
        "let jwt = \"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ0ZXN0In0.c2lnbmF0dXJlLXZhbHVl\";\n",
        "// Authorization: Bearer 0123456789abcdefXYZ\n",
        "let secret = \"Q2xpZW50U2VjcmV0VmFsdWVGb3JUZXN0aW5nT25seTEyMw\";\n",
        "let words = \"a_very_long_identifier_with_only_lowercase_letters_here\";\n",
    );
    assert_eq!(
        kinds(source),
        [(1, Kind::Token), (2, Kind::Token), (3, Kind::Token)]
    );
    assert_eq!(Kind::Token.describe(), "token-shaped value");
}

#[test]
fn the_source_tree_is_clean() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![root];
    let mut scanned = 0;
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let findings = scan(&std::fs::read_to_string(&path).unwrap());
                // Lines and kinds only; the values are never printed.
                assert!(findings.is_empty(), "{}: {findings:?}", path.display());
                scanned += 1;
            }
        }
    }
    assert!(scanned > 20, "the scan covers every source file");
}
