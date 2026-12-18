use companion::availability::{
    Availability, MAX_SCHEDULES, Slot, Status, WorkingHours, availability, parse_schedules,
    plain_address, schedule_body,
};
use companion::calendar::DateTime;

fn at(time: &str) -> i64 {
    DateTime::parse(time).unwrap().seconds()
}

#[test]
fn the_body_asks_utc_for_plain_addresses_only() {
    let start = DateTime::parse("2026-11-09T08:00:00").unwrap();
    let body = schedule_body(
        &[
            "ada@example.com",
            "evil\"],\"x\":\"@example.com",
            "back\\slash@example.com",
            "space here@example.com",
            "two@at@example.com",
            "nodomain@",
            "Grace@Example.com",
        ],
        start,
    )
    .unwrap();
    assert_eq!(
        body,
        concat!(
            r#"{"schedules":["ada@example.com","Grace@Example.com"],"#,
            r#""startTime":{"dateTime":"2026-11-09T08:00:00","timeZone":"UTC"},"#,
            r#""endTime":{"dateTime":"2026-11-09T16:00:00","timeZone":"UTC"},"#,
            r#""availabilityViewInterval":30}"#
        )
    );
    assert_eq!(schedule_body(&["nobody"], start), None);
    let many: Vec<String> = (0..30)
        .map(|index| format!("p{index}@example.com"))
        .collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let body = schedule_body(&many, start).unwrap();
    assert_eq!(body.matches("@example.com").count(), MAX_SCHEDULES);
    assert!(!plain_address("a@b.c\u{0}"));
    assert!(!plain_address("\u{e9}@example.com"));
}

const RESPONSE: &str = r#"{"value":[
 {"scheduleId":"Ada@Example.com","availabilityView":"0220",
  "scheduleItems":[
   {"isPrivate":false,"status":"busy","subject":"Never kept","location":"Nor this",
    "start":{"dateTime":"2026-11-09T09:00:00.0000000","timeZone":"UTC"},
    "end":{"dateTime":"2026-11-09T10:00:00.0000000","timeZone":"UTC"}}],
  "workingHours":{"daysOfWeek":["monday"],"startTime":"08:00:00.0000000","endTime":"17:00:00.0000000",
   "timeZone":{"name":"W. Europe Standard Time"}}},
 {"scheduleId":"away@example.com","scheduleItems":[
   {"status":"oof","start":{"dateTime":"2026-11-08T00:00:00","timeZone":"UTC"},"end":{"dateTime":"2026-11-10T00:00:00","timeZone":"UTC"}},
   {"status":"oof","start":{"dateTime":"2026-11-10T00:00:00","timeZone":"UTC"},"end":{"dateTime":"2026-11-12T00:00:00","timeZone":"UTC"}}]},
 {"scheduleId":"broken@example.com","error":{"message":"not found","responseCode":"ErrorMailRecipientNotFound"}},
 {"scheduleId":"free@example.com","scheduleItems":[]}
]}"#;

#[test]
fn schedules_keep_status_and_times_only_and_skip_failed_ones() {
    let schedules = parse_schedules(RESPONSE.as_bytes()).unwrap();
    assert_eq!(schedules.len(), 3, "the failed schedule is skipped");
    assert_eq!(schedules[0].address, "ada@example.com");
    assert_eq!(
        schedules[0].slots,
        [Slot {
            status: Status::Busy,
            start: at("2026-11-09T09:00:00"),
            end: at("2026-11-09T10:00:00"),
        }]
    );
    assert_eq!(
        schedules[0].hours,
        Some(WorkingHours {
            days: 0b10,
            start: 8 * 60,
            end: 17 * 60,
            zone: String::from("W. Europe Standard Time"),
        })
    );
    assert_eq!(schedules[1].hours, None);
    let debug = format!("{schedules:?}");
    assert!(!debug.contains("Never kept") && !debug.contains("Nor this"));
}

#[test]
fn working_hours_take_only_well_formed_times() {
    let with = |hours: &str| {
        let input = format!(
            r#"{{"value":[{{"scheduleId":"a@example.com","scheduleItems":[],"workingHours":{hours}}}]}}"#
        );
        parse_schedules(input.as_bytes()).unwrap().remove(0).hours
    };
    for malformed in [
        r#"{"startTime":"8:00","endTime":"17:00:00"}"#,
        r#"{"startTime":"24:00:00","endTime":"17:00:00"}"#,
        r#"{"startTime":"08:60:00","endTime":"17:00:00"}"#,
        r#"{"startTime":"08:00:00"}"#,
        "{}",
    ] {
        assert_eq!(with(malformed), None, "{malformed}");
    }
    // Malformed, duplicate or null values give no work hours for that
    // person; the rest of the response (their slots, other people) stays.
    for odd in [
        r#"{"startTime":"08:00junk","endTime":"17:00:00"}"#,
        r#"{"startTime":"08:00:61","endTime":"17:00:00"}"#,
        r#"{"startTime":"08:00:00.12345678","endTime":"17:00:00"}"#,
        r#"{"startTime":"08:00:00","startTime":"09:00:00","endTime":"17:00:00"}"#,
        r#"{"startTime":null,"endTime":"17:00:00"}"#,
        r#"{"startTime":8,"endTime":"17:00:00"}"#,
        r#"{"daysOfWeek":[1],"startTime":"08:00:00","endTime":"17:00:00"}"#,
        r#"{"daysOfWeek":null,"startTime":"08:00:00","endTime":"17:00:00"}"#,
        "null",
        "[]",
        "\"9-5\"",
    ] {
        assert_eq!(with(odd), None, "{odd}");
    }
    // Graph's own form and its shorter variants are accepted.
    for good in ["08:00", "08:00:00", "08:00:00.0000000"] {
        let hours = with(&format!(r#"{{"startTime":"{good}","endTime":"17:00:00"}}"#)).unwrap();
        assert_eq!((hours.start, hours.end), (480, 1020), "{good}");
    }
    // A zone name that is not a string, or repeated, is no zone.
    for zone in [r#"{"name":5}"#, r#"{"name":"A","name":"B"}"#, "null"] {
        let hours = with(&format!(
            r#"{{"startTime":"08:00:00","endTime":"17:00:00","timeZone":{zone}}}"#
        ))
        .unwrap();
        assert_eq!(hours.zone, "", "{zone}");
    }
    let long = "x".repeat(200);
    let hours = with(&format!(
        r#"{{"daysOfWeek":["Friday","someday"],"startTime":"09:30:00","endTime":"18:00:00","timeZone":{{"name":"{long}","bias":1}}}}"#
    ))
    .unwrap();
    assert_eq!(
        (hours.days, hours.start, hours.zone.as_str()),
        (0b10_0000, 570, "")
    );
}

#[test]
fn hostile_schedules_fail_closed() {
    for hostile in [
        r#"{"value":[{"scheduleId":"a@example.com","scheduleItems":[{"status":"busy","start":{"dateTime":"2026-11-09T09:00:00","timeZone":"Pacific Standard Time"},"end":{"dateTime":"2026-11-09T10:00:00","timeZone":"UTC"}}]}]}"#,
        r#"{"value":[{"scheduleId":"a@example.com","scheduleItems":[{"status":"busy","start":{"dateTime":"2026-11-09T11:00:00","timeZone":"UTC"},"end":{"dateTime":"2026-11-09T10:00:00","timeZone":"UTC"}}]}]}"#,
        r#"{"value":[{"scheduleId":"a@example.com","scheduleItems":[{"status":"busy","start":{"dateTime":"yesterday","timeZone":"UTC"},"end":{"dateTime":"2026-11-09T10:00:00","timeZone":"UTC"}}]}]}"#,
        r#"{"value":[{"scheduleId":"a@example.com","scheduleItems":[{"status":"busy"}]}]}"#,
        r#"{"value":[{"scheduleId":"a@example.com","scheduleItems":["#,
        "\u{feff}{\"value\":[]}",
    ] {
        assert!(parse_schedules(hostile.as_bytes()).is_err(), "{hostile}");
    }
    let unplain = r#"{"value":[{"scheduleId":"a b@example.com","scheduleItems":[]}]}"#;
    assert!(parse_schedules(unplain.as_bytes()).unwrap().is_empty());
}

#[test]
fn availability_follows_the_composition_rules() {
    let schedules = parse_schedules(RESPONSE.as_bytes()).unwrap();
    let ada = &schedules[0];
    assert_eq!(
        availability(ada, at("2026-11-09T08:00:00")),
        Some(Availability::FreeUntil(at("2026-11-09T09:00:00")))
    );
    assert_eq!(
        availability(ada, at("2026-11-09T09:30:00")),
        Some(Availability::InMeeting)
    );
    assert_eq!(
        availability(ada, at("2026-11-09T10:00:00")),
        None,
        "nothing known ahead"
    );
    assert_eq!(
        availability(ada, at("2026-11-08T23:00:00")),
        None,
        "busy beyond the 8-hour window is not a reason to say free until then"
    );
    assert_eq!(
        availability(&schedules[1], at("2026-11-09T12:00:00")),
        Some(Availability::OutOfOfficeUntil(at("2026-11-12T00:00:00"))),
        "back-to-back out-of-office slots join"
    );
    assert_eq!(
        availability(&schedules[2], at("2026-11-09T12:00:00")),
        None,
        "empty is not free"
    );
    let tentative = companion::availability::Schedule {
        address: String::from("t@example.com"),
        slots: vec![Slot {
            status: Status::Tentative,
            start: at("2026-11-09T09:00:00"),
            end: at("2026-11-09T10:00:00"),
        }],
        hours: None,
    };
    assert_eq!(availability(&tentative, at("2026-11-09T09:30:00")), None);
    assert_eq!(
        availability(&tentative, at("2026-11-09T08:30:00")),
        Some(Availability::FreeUntil(at("2026-11-09T09:00:00")))
    );
}
