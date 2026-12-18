use crate::calendar::{self, Calendar, DeltaPage, PageLink};
use alloc::string::String;

/// The input and output of one delta round.
pub trait Round {
    type Error;
    /// Fetches and parses one page. Retain `DeltaPage::reconcile` until a
    /// successful `complete`, including across stored continuations.
    ///
    /// # Errors
    ///
    /// Any failure stops the round; the stored link is unchanged.
    fn fetch(&mut self, path: &str) -> Result<DeltaPage, Self::Error>;
    /// Makes the dataset durable.
    ///
    /// # Errors
    ///
    /// Any failure stops the round before its link is stored.
    fn save(&mut self, dataset: &Calendar) -> Result<(), Self::Error>;
    /// Repairs an uncertain view before its terminal dataset and link commit.
    ///
    /// # Errors
    ///
    /// A failed repair must leave the terminal link uncommitted.
    fn complete(&mut self, dataset: &mut Calendar) -> Result<(), Self::Error>;
    /// Stores where the round continues. Called only after `save` succeeded.
    ///
    /// # Errors
    ///
    /// Any failure stops the round.
    fn promote(&mut self, link: &PageLink) -> Result<(), Self::Error>;
}

/// Why a round stopped.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Stop<E> {
    Io(E),
    Dataset(calendar::Error),
    TooManyPages,
}

/// Runs a delta round, following every next link. A terminal page completes
/// any repair before saving the dataset and promoting its link.
///
/// # Errors
///
/// Stops at the first failure. Discard the in-memory dataset on failure.
pub fn run<R: Round>(
    io: &mut R,
    dataset: &mut Calendar,
    first: String,
) -> Result<(), Stop<R::Error>> {
    let mut path = first;
    for _ in 0..super::MAX_PAGES {
        let page = io.fetch(&path).map_err(Stop::Io)?;
        dataset.apply(page.changes).map_err(Stop::Dataset)?;
        if matches!(page.link, PageLink::Delta(_)) {
            io.complete(dataset).map_err(Stop::Io)?;
        }
        io.save(dataset).map_err(Stop::Io)?;
        io.promote(&page.link).map_err(Stop::Io)?;
        match page.link {
            PageLink::Next(next) => path = next,
            PageLink::Delta(_) => return Ok(()),
        }
    }
    Err(Stop::TooManyPages)
}
