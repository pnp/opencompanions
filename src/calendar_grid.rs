#![forbid(unsafe_code)]

use alloc::vec::Vec;

use crate::calendar::{Date, DateTime, Event, MAX_EVENTS};

const DAY_MINUTES: u16 = 24 * 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placement {
    pub event: usize,
    pub start: u16,
    pub end: u16,
    pub column: u8,
    pub columns: u8,
    pub all_day: bool,
}

fn minute(value: DateTime) -> Result<u16, Error> {
    if value.hour >= 24 || value.minute >= 60 || value.second >= 60 {
        return Err(Error);
    }
    Ok(u16::from(value.hour) * 60 + u16::from(value.minute))
}

/// Places a day's filtered events in non-overlapping visual columns.
///
/// Rows (`start`/`end`) are local wall-clock minutes, for drawing only.
/// Which events share a group and need separate columns is decided by their
/// UTC instants: two timed events conflict when they overlap in real time,
/// or when their drawn rows overlap (so blocks never cover each other where
/// the repeated autumn hour maps two real hours onto the same rows).
///
/// # Errors
///
/// Rejects invalid indices, timestamps and more than the supported event limit.
pub fn arrange(date: Date, events: &[Event], indices: &[usize]) -> Result<Vec<Placement>, Error> {
    if indices.len() > MAX_EVENTS || Date::new(date.year, date.month, date.day) != Some(date) {
        return Err(Error);
    }
    let mut result: Vec<Placement> = Vec::new();
    for &index in indices {
        let event = events.get(index).ok_or(Error)?;
        // A range across the repeated hour reads backwards on the wall
        // clock; it is laid out by its elapsed time (`Event::layout_end`).
        let layout_end = event.layout_end();
        if !event.start.is_valid()
            || !layout_end.is_valid()
            || !(event.occurs_on(date) || (event.start.date == date && layout_end > event.start))
            || event.start >= layout_end
            || result.iter().any(|entry| entry.event == index)
        {
            return Err(Error);
        }
        let start = if event.all_day || event.start.date < date {
            0
        } else {
            minute(event.start)?
        };
        let end = if event.all_day || layout_end.date > date {
            DAY_MINUTES
        } else {
            minute(layout_end)? + u16::from(layout_end.second != 0)
        };
        if start >= end || end > DAY_MINUTES {
            return Err(Error);
        }
        let entry = Placement {
            event: index,
            start,
            end,
            column: 0,
            columns: 0,
            all_day: event.all_day,
        };
        let position = result
            .iter()
            .position(|other| {
                (entry.all_day && !other.all_day)
                    || (entry.all_day == other.all_day && entry.start < other.start)
            })
            .unwrap_or(result.len());
        result.insert(position, entry);
    }
    assign_columns(events, &mut result)?;
    Ok(result)
}

/// Whether two placed events need separate columns.
fn conflict(a: (&Placement, (i64, i64)), b: (&Placement, (i64, i64))) -> bool {
    let ((a, a_utc), (b, b_utc)) = (a, b);
    a.all_day == b.all_day
        && ((a.start < b.end && b.start < a.end)
            || (!a.all_day && a_utc.0 < b_utc.1 && b_utc.0 < a_utc.1))
}

/// Groups conflicting events (connected by `conflict`) and gives each the
/// first column free of conflicts within its group.
fn assign_columns(events: &[Event], result: &mut [Placement]) -> Result<(), Error> {
    let mut utc = [(0_i64, 0_i64); MAX_EVENTS];
    for (slot, entry) in utc.iter_mut().zip(result.iter()) {
        let event = events.get(entry.event).ok_or(Error)?;
        let start = event.utc_start.seconds();
        *slot = (start, event.utc_end.seconds().max(start + 60));
    }
    let count = result.len();
    // Union-find over at most MAX_EVENTS entries.
    let mut parent = [0_usize; MAX_EVENTS];
    for (index, slot) in parent.iter_mut().enumerate() {
        *slot = index;
    }
    let root = |parent: &[usize; MAX_EVENTS], mut index: usize| {
        while parent[index] != index {
            index = parent[index];
        }
        index
    };
    for later in 0..count {
        for earlier in 0..later {
            if conflict(
                (&result[earlier], utc[earlier]),
                (&result[later], utc[later]),
            ) {
                let (a, b) = (root(&parent, earlier), root(&parent, later));
                parent[a.max(b)] = a.min(b);
            }
        }
    }
    let mut columns = [0_u8; MAX_EVENTS];
    for later in 0..count {
        let mut column = 0_u8;
        while (0..later).any(|earlier| {
            result[earlier].column == column
                && root(&parent, earlier) == root(&parent, later)
                && conflict(
                    (&result[earlier], utc[earlier]),
                    (&result[later], utc[later]),
                )
        }) {
            column = column.checked_add(1).ok_or(Error)?;
        }
        result[later].column = column;
        let group = root(&parent, later);
        columns[group] = columns[group].max(column + 1);
    }
    for index in 0..count {
        result[index].columns = columns[root(&parent, index)];
    }
    Ok(())
}

/// The control at the end of the date heading. Its label is always "Today":
/// a relative name such as "Tomorrow" describes a date but cannot be an
/// action, and reading it while another day is shown is wrong.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodayControl {
    /// Today is shown: a passive badge, not a button.
    Badge,
    /// Another day is shown: a button that returns to today.
    Button,
}

impl TodayControl {
    pub const LABEL: &'static str = "Today";

    /// The control for the selected date.
    #[must_use]
    pub fn for_date(selected: Date, today: Date) -> Self {
        if selected == today {
            Self::Badge
        } else {
            Self::Button
        }
    }
}
