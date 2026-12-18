use super::{Calendar, Cause, DateTime, Vec, WorkError, calendar, empty, graph, sync};

pub(super) fn view_pages(
    start: DateTime,
    end: DateTime,
    mut size: usize,
    times: &calendar::TimeReader<'_>,
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>, WorkError>,
) -> Result<Calendar, WorkError> {
    let mut remaining = sync::MAX_PAGES;
    'round: loop {
        let mut result = empty();
        let mut path = graph::calendar_view_path(start, end, size);
        while remaining > 0 {
            remaining -= 1;
            let page = fetch(&path).and_then(|body| {
                calendar::parse_view_page(&body, times)
                    .map_err(|error| WorkError::Cause(super::calendar_cause(error)))
            });
            let (page, next) = match page {
                Err(WorkError::Cause(Cause::TooLarge)) => {
                    if let Some(smaller) = graph::smaller_page_size(size) {
                        size = smaller;
                        continue 'round;
                    }
                    return Err(WorkError::Cause(Cause::TooLarge));
                }
                other => other?,
            };
            result
                .append_page(page)
                .map_err(|error| WorkError::Cause(super::calendar_cause(error)))?;
            if let Some(next) = next {
                path = next;
            } else {
                return Ok(result);
            }
        }
        return Err(WorkError::Cause(Cause::Malformed));
    }
}

#[cfg(test)]
pub(crate) fn range_for_test(
    start: DateTime,
    end: DateTime,
    size: usize,
    times: &calendar::TimeReader<'_>,
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>, Cause>,
) -> Result<Calendar, Cause> {
    view_pages(start, end, size, times, |path| {
        fetch(path).map_err(WorkError::Cause)
    })
    .map_err(|error| match error {
        WorkError::Cause(cause) => cause,
        WorkError::Paused => Cause::Local,
    })
}
