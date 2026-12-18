use super::{
    Change, DeltaPage, Error, Fields, MAX_PAGE_ITEMS, PageLink, Source, TimeReader, graph_field,
};
use crate::json::{Reader, Seen};
use alloc::vec::Vec;

/// Parses a delta page. Missing display fields and series masters require
/// reconciliation, not deletion. Explicit tombstones and undisplayable
/// ranges remain removals.
///
/// # Errors
///
/// Rejects malformed JSON, missing IDs, oversized pages and unsafe links.
pub fn parse_delta(input: &[u8], time: &TimeReader<'_>) -> Result<DeltaPage, Error> {
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut changes = None;
    let mut link = None;
    let mut reconcile = false;
    while let Some(name) = reader.member()? {
        if name == "value" {
            seen.mark(0)?;
            let mut list = Vec::new();
            let mut count = 0;
            reader.begin_array()?;
            while reader.item()? {
                if count == MAX_PAGE_ITEMS {
                    return Err(Error::TooManyEvents);
                }
                count += 1;
                let mut fields = Fields::read(&mut reader)?;
                let id = fields.id.take().ok_or(Error::MissingField)?;
                if !fields.removed
                    && (fields.kind.as_deref() == Some("seriesMaster")
                        || fields.start.is_none()
                        || fields.end.is_none()
                        || fields.all_day.is_none())
                {
                    reconcile = true;
                    continue;
                }
                let change = if fields.removed {
                    Change::Remove(id)
                } else {
                    fields.id = Some(id.clone());
                    fields
                        .event(Source::Graph, time)
                        .map_or(Change::Remove(id), Change::Upsert)
                };
                list.push(change);
            }
            changes = Some(list);
        } else if name == graph_field(2) || name == graph_field(3) {
            seen.mark(1)?;
            let path = crate::graph::delta_path(&reader.string()?).ok_or(Error::WrongType)?;
            link = Some(if name == graph_field(2) {
                PageLink::Next(path)
            } else {
                PageLink::Delta(path)
            });
        } else {
            reader.skip()?;
        }
    }
    reader.finish()?;
    Ok(DeltaPage {
        changes: changes.ok_or(Error::MissingField)?,
        link: link.ok_or(Error::MissingField)?,
        reconcile,
    })
}
