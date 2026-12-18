use crate::Failure;
use companion::{
    auth::Owner,
    calendar::DateTime,
    graph,
    json::{self, Reader, Seen},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Window,
}

impl Mode {
    pub fn select(arguments: &[String]) -> Result<Option<Self>, Failure> {
        if arguments.iter().any(|value| value == "--calendar-search") {
            return Err(Failure::new("arguments", 0));
        }
        let selected = arguments.iter().find_map(|value| match value.as_str() {
            "--calendar-window" => Some(Self::Window),
            _ => None,
        });
        if selected.is_some() && arguments.len() != 1 {
            return Err(Failure::new("arguments", 0));
        }
        Ok(selected)
    }
}

pub struct Request {
    pub start: String,
    pub end: String,
    pub start_utc: DateTime,
    pub end_utc: DateTime,
    pub time_zone: String,
    pub query: String,
    expected_owner: Option<Owner>,
}

impl Request {
    pub fn parse(bytes: &[u8]) -> Result<Self, json::Error> {
        if bytes.len() > 4096 {
            return Err(json::Error::ResponseTooLarge);
        }
        std::str::from_utf8(bytes).map_err(|_| json::Error::Malformed)?;
        let mut reader = Reader::new(bytes)?;
        let mut seen = Seen::default();
        let (mut start, mut end, mut time_zone, mut query) = (None, None, None, None);
        let (mut tenant, mut owner) = (None, None);
        reader.begin_object()?;
        while let Some(name) = reader.member()? {
            let index = match name.as_str() {
                "start" => 0,
                "end" => 1,
                "timeZone" => 2,
                "query" => 3,
                "tenant" => 4,
                "owner" => 5,
                _ => return Err(json::Error::Malformed),
            };
            seen.mark(index)?;
            match index {
                0 => start = Some(reader.string_bounded(20)?),
                1 => end = Some(reader.string_bounded(20)?),
                2 => time_zone = Some(reader.string_bounded(128)?),
                3 => query = Some(reader.string_bounded(2048)?),
                4 => tenant = Some(reader.string_bounded(36)?),
                _ => owner = Some(reader.string_bounded(36)?),
            }
        }
        reader.finish()?;
        let (Some(start), Some(end), Some(time_zone), Some(query)) = (start, end, time_zone, query)
        else {
            return Err(json::Error::Malformed);
        };
        let start_utc = utc(&start)?;
        let end_utc = utc(&end)?;
        let duration = end_utc.seconds() - start_utc.seconds();
        if !(1..=32 * 86_400).contains(&duration)
            || !graph::safe_zone_name(&time_zone)
            || !query.is_empty()
        {
            return Err(json::Error::Malformed);
        }
        let expected_owner = match (tenant, owner) {
            (None, None) => None,
            (Some(tenant), Some(owner)) => {
                Some(Owner::new(&tenant, &owner).map_err(|_| json::Error::Malformed)?)
            }
            _ => return Err(json::Error::Malformed),
        };
        Ok(Self {
            start,
            end,
            start_utc,
            end_utc,
            time_zone,
            query,
            expected_owner,
        })
    }

    pub fn check_owner(&self, owner: Owner) -> Result<(), Failure> {
        if self
            .expected_owner
            .is_some_and(|expected| expected != owner)
        {
            return Err(Failure::new("calendar_owner_mismatch", 0));
        }
        Ok(())
    }
}

fn utc(value: &str) -> Result<DateTime, json::Error> {
    if value.len() != 20 {
        return Err(json::Error::Malformed);
    }
    let text = value.strip_suffix('Z').ok_or(json::Error::Malformed)?;
    DateTime::parse(text).map_err(|_| json::Error::Malformed)
}
