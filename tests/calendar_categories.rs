use companion::calendar::{self, DateTime, Source};
use companion::calendar_categories::{
    self, Category, MAX_CATEGORY_NAME_BYTES, MAX_EVENT_CATEGORIES, PRESET_RGB, Snapshot,
};

fn event(categories: &str) -> String {
    format!(
        r#"{{"value":[{{"start":{{"dateTime":"2028-02-28T09:00:00","timeZone":"UTC"}},"end":{{"dateTime":"2028-02-28T10:00:00","timeZone":"UTC"}},"isAllDay":false,"subject":"Synthetic","categories":{categories}}}]}}"#
    )
}

#[test]
fn snapshot_roundtrip_rejects_bad_data_and_future_dates() {
    let snapshot = Snapshot {
        owner: "owner".into(),
        tenant: "tenant".into(),
        fetched: 100,
        categories: vec![
            Category {
                name: "Synthetic".into(),
                preset: Some(10),
            },
            Category {
                name: "Uncolored".into(),
                preset: None,
            },
        ],
    };
    let encoded = snapshot.encode().unwrap();
    assert_eq!(Snapshot::decode(&encoded), Some(snapshot.clone()));
    assert!(!snapshot.fresh(99));
    assert!(snapshot.belongs_to("OWNER", "TENANT"));
    assert!(!snapshot.belongs_to("other", "tenant"));
    assert!(!snapshot.belongs_to("owner", "other"));
    assert!(snapshot.fresh(3699));
    assert!(!snapshot.fresh(3700));
    assert!(Snapshot::decode(&encoded[..encoded.len() - 1]).is_none());
    let mut invalid = encoded;
    invalid.push(0);
    assert!(Snapshot::decode(&invalid).is_none());
}

#[test]
fn event_categories_are_bounded_and_survive_cache_roundtrip() {
    let names = (0..20)
        .map(|index| format!("\"Category {index}\""))
        .collect::<Vec<_>>()
        .join(",");
    let input = event(&format!("[{names}]"));
    let time = calendar::from_utc(Some);
    let parsed = calendar::parse(input.as_bytes(), &time, Source::Graph).unwrap();
    assert_eq!(parsed.events[0].categories.len(), MAX_EVENT_CATEGORIES);
    assert_eq!(parsed.events[0].categories[0], "Category 0");
    let encoded = calendar::encode(&parsed, DateTime::parse("2028-02-28T08:00:00").unwrap());
    let decoded = calendar::parse(encoded.as_bytes(), &time, Source::Cache).unwrap();
    assert_eq!(parsed.events[0].categories, decoded.events[0].categories);
}

#[test]
fn bad_optional_categories_do_not_hide_an_event() {
    let time = calendar::from_utc(Some);
    for value in ["null", "42", "{}", r#"["",null,42,"Good"]"#] {
        let parsed = calendar::parse(event(value).as_bytes(), &time, Source::Graph).unwrap();
        assert_eq!(
            parsed.events[0].categories,
            if value.contains("Good") {
                vec!["Good"]
            } else {
                vec![]
            }
        );
    }
    let too_long = "x".repeat(MAX_CATEGORY_NAME_BYTES + 1);
    let parsed = calendar::parse(
        event(&format!("[\"{too_long}\"]")).as_bytes(),
        &time,
        Source::Graph,
    )
    .unwrap();
    assert!(parsed.events[0].categories.is_empty());
}

#[test]
fn all_graph_presets_are_mapped_and_unknowns_fall_back() {
    for (index, _) in PRESET_RGB.iter().enumerate() {
        assert_eq!(
            calendar_categories::preset(&format!("PrEsEt{index}")),
            Some(u8::try_from(index).unwrap())
        );
    }
    for invalid in ["none", "", "preset", "preset25", "preset01", "preset-1"] {
        assert_eq!(calendar_categories::preset(invalid), None);
    }
}

#[test]
fn graph_orange_brown_and_dark_steel_presets_have_distinct_hues() {
    let channels = |index: usize| {
        let rgb = PRESET_RGB[index];
        ((rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255)
    };
    let (orange_r, orange_g, orange_b) = channels(1);
    let (brown_r, brown_g, brown_b) = channels(2);
    let (steel_r, steel_g, steel_b) = channels(11);
    assert!(orange_r > brown_r && orange_g > brown_g && orange_b < orange_g);
    assert!(brown_r > brown_g && brown_g > brown_b);
    assert!(steel_b >= steel_g && steel_g > steel_r && steel_r > 0);
}

#[test]
fn all_category_surfaces_preserve_text_contrast() {
    fn luminance(rgb: u32) -> f64 {
        let linear = |shift: u32| {
            let component = f64::from((rgb >> shift) & 255_u32) / 255.0;
            if component <= 0.04045 {
                component / 12.92
            } else {
                ((component + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
    }
    let contrast = |a, b| {
        let a = luminance(a);
        let b = luminance(b);
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    let mix = |background: u32, foreground: u32, opacity: u32| {
        let channel = |shift: u32| {
            let back = (background >> shift) & 255_u32;
            let front = (foreground >> shift) & 255_u32;
            ((back * (100_u32 - opacity) + front * opacity + 50_u32) / 100_u32) << shift
        };
        channel(16) | channel(8) | channel(0)
    };
    for index in 0..25 {
        let [light, dark, light_accent, dark_accent] = calendar_categories::colors(index).unwrap();
        for text in [0x0024_2424, 0x0042_4242, 0x0061_6161] {
            assert!(contrast(light, text) >= 4.5, "preset {index} light");
        }
        for text in [0x00ff_ffff, 0x00d6_d6d6, 0x00ad_adad] {
            assert!(contrast(dark, text) >= 4.5, "preset {index} dark");
        }
        assert!(
            contrast(light, light_accent) >= 3.0,
            "preset {index} light accent"
        );
        assert!(
            contrast(dark, dark_accent) >= 3.0,
            "preset {index} dark accent"
        );
        for (surface, accent, background, text) in [
            (light, light_accent, 0x00f3_f3f3, 0x0061_6161),
            (dark, dark_accent, 0x0020_2020, 0x00ad_adad),
        ] {
            for opacity in [100, 55] {
                let faded = mix(background, surface, opacity);
                let selected = mix(faded, accent, 6);
                assert!(contrast(selected, text) >= 4.5, "preset {index} selected");
            }
        }
    }
    assert_eq!(calendar_categories::colors(25), None);
}

#[test]
fn first_known_category_is_selected_without_case_sensitivity() {
    let categories = vec![
        Category {
            name: "Alpha".into(),
            preset: None,
        },
        Category {
            name: "Blå".into(),
            preset: Some(10),
        },
        Category {
            name: "Other".into(),
            preset: Some(1),
        },
    ];
    let names = vec![
        "missing".into(),
        "alpha".into(),
        "BLÅ".into(),
        "other".into(),
    ];
    assert_eq!(
        calendar_categories::event_preset(&names, &categories),
        Some(10)
    );
    assert_eq!(
        calendar_categories::event_preset(&["alpha".into()], &categories),
        None
    );
}

#[test]
fn category_names_are_plain_text_for_display_and_assistive_technology() {
    assert_eq!(
        calendar_categories::display_names(&["Blue".into(), "x\u{202e}y".into()]),
        "Categories: Blue, x\u{fffd}y"
    );
    assert!(calendar_categories::display_names(&[]).is_empty());
}

#[test]
fn category_pages_reject_ambiguous_values_and_unsafe_links() {
    let page = calendar_categories::parse_page(br#"{"value":[{"displayName":"Synthetic","color":"preset10"},{"displayName":"None","color":null}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/outlook/masterCategories?$skiptoken=next"}"#).unwrap();
    assert_eq!(page.categories[0].preset, Some(10));
    assert_eq!(page.categories[1].preset, None);
    assert_eq!(
        page.next.as_deref(),
        Some("/v1.0/me/outlook/masterCategories?$skiptoken=next")
    );
    for input in [
        br#"{"value":[],"value":[]}"#.as_slice(),
        br#"{"value":[{"displayName":"a","displayName":"b","color":"preset0"}]}"#,
        br#"{"value":[],"@odata.nextLink":"https://graph.microsoft.com.evil.example/v1.0/me/outlook/masterCategories?x"}"#,
    ] {
        assert!(calendar_categories::parse_page(input).is_err());
    }
}

#[test]
fn fetch_requires_a_complete_bounded_nonrepeating_list() {
    use calendar_categories::{FetchError, fetch_all};
    let mut calls = 0;
    let all = fetch_all(|path| {
            calls += 1;
            if calls == 1 {
                assert_eq!(path, calendar_categories::MASTER_CATEGORIES_PATH);
                Ok::<_, ()>(br#"{"value":[{"displayName":"A","color":"preset0"}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/outlook/masterCategories?$skiptoken=two"}"#.to_vec())
            } else {
                Ok(br#"{"value":[{"displayName":"B","color":"preset1"}]}"#.to_vec())
            }
        })
        .unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(calls, 2);
    let repeated = fetch_all(|_| {
        Ok::<_, ()>(br#"{"value":[],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/outlook/masterCategories?$skiptoken=same"}"#.to_vec())
    });
    assert_eq!(repeated, Err(FetchError::Invalid));
    assert_eq!(
        fetch_all(|_| Err::<Vec<u8>, _>(403)),
        Err(FetchError::Request(403))
    );
    let oversized = format!(
        r#"{{"value":[{}]}}"#,
        (0..=calendar_categories::MAX_MASTER_CATEGORIES)
            .map(|_| r#"{"displayName":"A","color":"preset0"}"#)
            .collect::<Vec<_>>()
            .join(",")
    );
    assert_eq!(
        fetch_all(|_| Ok::<_, ()>(oversized.as_bytes().to_vec())),
        Err(FetchError::Invalid)
    );
}

#[test]
fn old_calendar_cache_stays_readable_but_needs_category_migration() {
    let time = calendar::from_utc(Some);
    let old = br#"{"cachedAt":"2028-02-28T08:00:00","value":[]}"#;
    let calendar = calendar::parse(old, &time, Source::Store).unwrap();
    assert!(!calendar.categories_complete);
    let rewritten = calendar::encode(&calendar, DateTime::parse("2028-02-28T08:00:00").unwrap());
    assert!(
        !calendar::parse(rewritten.as_bytes(), &time, Source::Store)
            .unwrap()
            .categories_complete
    );
}
