//! Honest states (R03): every state has its own text, and only states with
//! something meaningful to do offer a recovery hint.

use companion::status::{Noun, State};

const FILES: Noun = Noun {
    one: "file",
    many: "files",
};

#[test]
fn every_state_has_distinct_text_and_its_own_recovery() {
    let cases = [
        (
            State::Sample { shown: 1 },
            "Sample data, no account \u{b7} 1 file",
            None,
            true,
        ),
        (
            State::Ready {
                shown: 3,
                partial: false,
            },
            "3 files",
            None,
            true,
        ),
        (
            State::Ready {
                shown: 20,
                partial: true,
            },
            "20 files \u{b7} Partial",
            None,
            true,
        ),
        (State::Empty, "No files found", None, false),
        (
            State::Refreshing {
                updated: "09:15".into(),
            },
            "Updated 09:15 \u{b7} Refreshing",
            None,
            false,
        ),
        (
            State::Offline {
                updated: Some("09:15".into()),
            },
            "Offline \u{b7} Updated 09:15",
            Some("Reopen when you're connected"),
            false,
        ),
        (
            State::Offline { updated: None },
            "You're offline",
            Some("Reopen when you're connected"),
            false,
        ),
        (
            State::SignIn,
            "Sign-in required",
            Some("Sign in to Windows with your work or school account"),
            false,
        ),
        (
            State::NoAccess,
            "This account has no access to files",
            Some("Ask your administrator about access"),
            false,
        ),
        (
            State::Busy {
                until: Some("10:00".into()),
            },
            "Microsoft Graph is busy until 10:00",
            Some("Reopen later; no request is sent before then"),
            false,
        ),
        (
            State::Busy { until: None },
            "Microsoft Graph is busy \u{b7} try again later",
            Some("Reopen later; no request is sent before then"),
            false,
        ),
        (
            State::Failed { kept: true },
            "Couldn't refresh \u{b7} showing earlier data",
            Some("Reopen to try again"),
            false,
        ),
        (
            State::Failed { kept: false },
            "Couldn't load files",
            Some("Reopen to try again"),
            false,
        ),
    ];
    let mut seen = Vec::new();
    for (state, text, recovery, actions) in cases {
        let shown = state.text(FILES);
        assert_eq!(shown, text, "{state:?}");
        assert_eq!(state.recovery(), recovery, "{state:?}");
        assert_eq!(state.actions_allowed(), actions, "{state:?}");
        assert!(!seen.contains(&shown), "{shown} is shared by two states");
        seen.push(shown);
    }
}

#[test]
fn the_count_uses_the_singular_noun_only_for_one() {
    for (shown, text) in [(0, "0 files"), (1, "1 file"), (2, "2 files")] {
        let state = State::Ready {
            shown,
            partial: false,
        };
        assert_eq!(state.text(FILES), text);
    }
}

#[test]
fn a_failure_maps_to_its_honest_state() {
    use companion::graph::Failure;
    let until = || Some(String::from("10:00"));
    assert_eq!(State::after(Failure::SignedOut, true, None), State::SignIn);
    assert_eq!(State::after(Failure::NoAccess, true, None), State::NoAccess);
    assert_eq!(
        State::after(Failure::Busy, true, until()),
        State::Busy { until: until() }
    );
    assert_eq!(
        State::after(Failure::Offline, false, until()),
        State::Offline { updated: until() }
    );
    assert_eq!(
        State::after(Failure::Failed, true, None),
        State::Failed { kept: true }
    );
}

#[test]
fn loading_and_a_first_refresh_have_their_own_text() {
    assert_eq!(State::Loading.text(FILES), "Loading files...");
    assert_eq!(State::Loading.recovery(), None);
    assert!(!State::Loading.actions_allowed());
    let first = State::Refreshing {
        updated: String::new(),
    };
    assert_eq!(first.text(FILES), "Refreshing");
    assert!(!first.actions_allowed());
}

#[test]
fn fetch_time_is_separate_from_retry_time_and_survives_failure_or_pause() {
    let updated = "2026-11-09 09:15";
    for (state, expected) in [
        (
            State::Busy {
                until: Some("10:00".into()),
            },
            "Microsoft Graph is busy until 10:00 \u{b7} Cached \u{b7} Updated 2026-11-09 09:15",
        ),
        (
            State::Failed { kept: true },
            "Couldn't refresh \u{b7} showing earlier data \u{b7} Cached \u{b7} Updated 2026-11-09 09:15",
        ),
        (
            State::Paused,
            "Refresh paused \u{b7} reopen to continue \u{b7} Cached \u{b7} Updated 2026-11-09 09:15",
        ),
    ] {
        assert_eq!(
            state.with_fetch(state.text(FILES), Some(updated), true),
            expected
        );
        assert!(!state.actions_allowed());
    }
    let loading = State::Loading;
    assert_eq!(
        loading.with_fetch(loading.text(FILES), None, false),
        "Loading files..."
    );
    assert_eq!(
        State::CacheUnavailable.text(FILES),
        "Cache unavailable \u{b7} Loading..."
    );
    assert!(!State::CacheUnavailable.actions_allowed());
}

#[test]
fn an_account_check_held_back_only_by_the_shared_wait_says_graph_is_busy() {
    use companion::calendar::DateTime;
    use companion::graph::Cause;
    use companion::status::Check;
    let busy = State::Busy {
        until: Some(String::from("21:52")),
    }
    .text(FILES);
    let wait = Cause::Deferred(DateTime::parse("2030-05-14T10:15:00").unwrap());
    assert_eq!(Check::after(wait), Check::Waiting);
    assert_eq!(
        Check::Waiting.line(&busy),
        "Microsoft Graph is busy until 21:52 \u{b7} actions return after it answers"
    );
    // Another line (a later search's count) names Graph itself.
    assert_eq!(
        Check::Waiting.line("3 files"),
        "3 files \u{b7} actions return once Microsoft Graph answers"
    );
    // A check that ran and failed remains distinct from a deferred check.
    for cause in [
        Cause::Local,
        Cause::Http(503),
        Cause::Http(500),
        Cause::Token,
    ] {
        assert_eq!(Check::after(cause), Check::Failed, "{cause:?}");
    }
    assert_eq!(
        Check::Failed.line(&busy),
        "Microsoft Graph is busy until 21:52 \u{b7} account not confirmed"
    );
    assert_eq!(
        Check::Failed.line("Couldn't load people"),
        "Couldn't confirm your account \u{b7} Couldn't load people"
    );
}

#[test]
fn a_status_line_that_does_not_fit_drops_whole_parts_never_part_of_a_word() {
    use companion::status::fit;
    let within = |limit: usize| move |text: &str| text.chars().count() <= limit;
    let text = "Microsoft Graph is busy until 21:52 \u{b7} updated 21:43";
    assert_eq!(fit(text, within(80)), text);
    // The least important (trailing) part goes first, whole.
    assert_eq!(fit(text, within(50)), "Microsoft Graph is busy until 21:52");
    let three = "7 files \u{b7} Offline \u{b7} Updated 14:05";
    assert_eq!(fit(three, within(20)), "7 files \u{b7} Offline");
    assert_eq!(fit(three, within(8)), "7 files");
    // Not even the first part fits: whole words and an ellipsis.
    assert_eq!(fit(text, within(20)), "Microsoft Graph is\u{2026}");
    // At least one word is kept; the renderer may still clip it.
    assert_eq!(fit(text, within(3)), "Microsoft\u{2026}");
    assert_eq!(fit("Offline", within(3)), "Offline");
    assert_eq!(fit("", within(0)), "");
    // Every result is a prefix of whole words of the original.
    for limit in 0..60 {
        let shown = fit(text, within(limit));
        let stem = shown.trim_end_matches('\u{2026}');
        assert!(text.starts_with(stem), "{shown}");
        let next = text[stem.len()..].chars().next();
        assert!(matches!(next, None | Some(' ')), "{shown} cuts a word");
    }
}
