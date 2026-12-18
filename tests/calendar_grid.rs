use companion::calendar::{Availability, Date, DateTime, Event, MAX_EVENTS};
use companion::calendar_grid::{Error, TodayControl, arrange};

fn timestamp(day: Date, hour: u8, minute: u8, second: u8) -> DateTime {
    DateTime {
        date: day,
        hour,
        minute,
        second,
    }
}

fn event(start: DateTime, end: DateTime, all_day: bool) -> Event {
    Event {
        id: String::new(),
        uid: String::new(),
        start,
        end,
        utc_start: start,
        utc_end: end,
        all_day,
        cancelled: false,
        self_response: None,
        subject: String::from("Synthetic event"),
        location: None,
        categories: Vec::new(),
        availability: Availability::Busy,
        response: companion::calendar::Response::None,
        join: None,
        outlook: None,
        attendees: Vec::new(),
        more_attendees: 0,
        organizer: None,
        organizer_address: String::new(),
        recurring: false,
    }
}

#[test]
fn overlapping_events_share_columns_without_collisions() {
    let day = Date::new(2028, 2, 28).unwrap();
    let values = [
        event(timestamp(day, 9, 0, 0), timestamp(day, 10, 0, 0), false),
        event(timestamp(day, 9, 30, 0), timestamp(day, 11, 0, 0), false),
        event(timestamp(day, 10, 0, 0), timestamp(day, 10, 30, 0), false),
        event(timestamp(day, 11, 0, 0), timestamp(day, 12, 0, 0), false),
    ];
    let result = arrange(day, &values, &[3, 2, 1, 0]).unwrap();
    let positions: Vec<_> = result
        .iter()
        .map(|entry| (entry.event, entry.column, entry.columns))
        .collect();
    assert_eq!(positions, [(0, 0, 2), (1, 1, 2), (2, 0, 2), (3, 0, 1)]);
}

#[test]
fn midnight_spans_and_seconds_are_clipped_to_the_selected_day() {
    let day = Date::new(2028, 2, 28).unwrap();
    let tomorrow = day.next().unwrap();
    let values = [
        event(
            timestamp(day, 23, 30, 15),
            timestamp(tomorrow, 0, 30, 1),
            false,
        ),
        event(timestamp(day, 9, 0, 3), timestamp(day, 9, 0, 20), false),
    ];
    let today = arrange(day, &values, &[0, 1]).unwrap();
    assert_eq!((today[0].start, today[0].end), (540, 541));
    assert_eq!((today[1].start, today[1].end), (1410, 1440));
    let next = arrange(tomorrow, &values, &[0]).unwrap();
    assert_eq!((next[0].start, next[0].end), (0, 31));
}

#[test]
fn all_day_events_do_not_consume_timed_columns() {
    let day = Date::new(2028, 2, 28).unwrap();
    let tomorrow = day.next().unwrap();
    let values = [
        event(timestamp(day, 9, 0, 0), timestamp(day, 10, 0, 0), false),
        event(timestamp(day, 0, 0, 0), timestamp(tomorrow, 0, 0, 0), true),
        event(timestamp(day, 0, 0, 0), timestamp(tomorrow, 0, 0, 0), true),
    ];
    let result = arrange(day, &values, &[0, 1, 2]).unwrap();
    assert_eq!(
        result
            .iter()
            .map(|entry| (entry.event, entry.column, entry.columns))
            .collect::<Vec<_>>(),
        [(1, 0, 2), (2, 1, 2), (0, 0, 1)]
    );
}

#[test]
fn maximum_overlapping_events_use_distinct_bounded_columns() {
    let day = Date::new(2028, 2, 28).unwrap();
    let values: Vec<_> = (0..MAX_EVENTS)
        .map(|_| event(timestamp(day, 9, 0, 0), timestamp(day, 10, 0, 0), false))
        .collect();
    let indices: Vec<_> = (0..MAX_EVENTS).rev().collect();
    let result = arrange(day, &values, &indices).unwrap();
    for (column, placement) in result.iter().enumerate() {
        assert_eq!(usize::from(placement.column), column);
        assert_eq!(usize::from(placement.columns), MAX_EVENTS);
    }
    let mut too_many = indices;
    too_many.push(0);
    assert_eq!(arrange(day, &values, &too_many), Err(Error));
}

#[test]
fn invalid_indices_and_duplicate_entries_fail_closed() {
    let day = Date::new(2028, 2, 28).unwrap();
    let value = event(timestamp(day, 9, 0, 0), timestamp(day, 10, 0, 0), false);
    assert_eq!(
        arrange(day, core::slice::from_ref(&value), &[1]),
        Err(Error)
    );
    assert_eq!(
        arrange(day, core::slice::from_ref(&value), &[0, 0]),
        Err(Error)
    );
    assert_eq!(arrange(day.next().unwrap(), &[value], &[0]), Err(Error));
}

#[test]
fn clipped_events_still_reject_invalid_timestamps_and_dates() {
    let day = Date::new(2028, 2, 28).unwrap();
    let tomorrow = day.next().unwrap();
    let mut value = event(
        timestamp(day, 23, 0, 0),
        timestamp(tomorrow, 1, 0, 0),
        false,
    );
    value.start.hour = 24;
    assert_eq!(
        arrange(tomorrow, core::slice::from_ref(&value), &[0]),
        Err(Error)
    );
    value.start.hour = 23;
    value.end.minute = 60;
    assert_eq!(
        arrange(day, core::slice::from_ref(&value), &[0]),
        Err(Error)
    );
    let invalid_day = Date {
        year: 2028,
        month: 2,
        day: 30,
    };
    assert_eq!(arrange(invalid_day, &[], &[]), Err(Error));
}

#[test]
fn previous_date_handles_leap_days_and_year_boundaries() {
    assert_eq!(
        Date::new(2028, 3, 1).unwrap().previous(),
        Date::new(2028, 2, 29)
    );
    assert_eq!(
        Date::new(2027, 3, 1).unwrap().previous(),
        Date::new(2027, 2, 28)
    );
    assert_eq!(
        Date::new(2028, 1, 1).unwrap().previous(),
        Date::new(2027, 12, 31)
    );
    assert_eq!(Date::new(1, 1, 1).unwrap().previous(), None);
}

#[test]
fn the_header_reads_today_and_is_a_button_only_away_from_today() {
    let today = Date::new(2028, 2, 29).unwrap();
    let yesterday = Date::new(2028, 2, 28).unwrap();
    let tomorrow = Date::new(2028, 3, 1).unwrap();
    let later = Date::new(2028, 3, 14).unwrap();
    let earlier = Date::new(2028, 2, 21).unwrap();
    assert_eq!(TodayControl::for_date(today, today), TodayControl::Badge);
    for other in [yesterday, tomorrow, later, earlier] {
        assert_eq!(
            TodayControl::for_date(other, today),
            TodayControl::Button,
            "{other:?}"
        );
    }
    assert_eq!(TodayControl::LABEL, "Today");
}
