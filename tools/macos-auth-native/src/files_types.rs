use companion::{
    files::{self, Chip},
    json::{self, Reader, push_string},
};

pub struct Filter {
    types: Vec<Chip>,
    show_all: bool,
}

impl Filter {
    pub fn parse_types(reader: &mut Reader<'_>) -> Result<Vec<Chip>, json::Error> {
        let mut types = Vec::new();
        reader.begin_array()?;
        while reader.item()? {
            if types.len() == Chip::ALL.len() {
                return Err(json::Error::Malformed);
            }
            let chip = chip(&reader.string_bounded(10)?)?;
            if types.contains(&chip) {
                return Err(json::Error::Malformed);
            }
            types.push(chip);
        }
        Ok(types)
    }

    pub fn new(
        kind: &str,
        types: Option<Vec<Chip>>,
        show_all: Option<bool>,
    ) -> Result<Self, json::Error> {
        let (types, show_all) = match (types, show_all) {
            (None, None) if kind == "all" => (Vec::new(), true),
            (None, None) => (vec![chip(kind)?], false),
            (Some(types), Some(show_all)) if kind == "all" => (types, show_all),
            _ => return Err(json::Error::Malformed),
        };
        Ok(Self { types, show_all })
    }

    pub fn unrestricted(&self) -> bool {
        self.show_all && self.types.is_empty()
    }

    pub fn empty(&self) -> bool {
        !self.show_all && self.types.is_empty()
    }

    pub fn clause(&self) -> String {
        if self.show_all || self.types.is_empty() {
            return String::new();
        }
        let clauses: Vec<_> = self
            .types
            .iter()
            .map(|&chip| files::type_clause(Some(chip)))
            .collect();
        if clauses.len() == 1 {
            return clauses[0].clone();
        }
        let union: Vec<_> = clauses.iter().map(|clause| clause.trim()).collect();
        format!(" ({})", union.join(" OR "))
    }

    pub fn encode(&self, output: &mut String) {
        output.push_str(",\"types\":[");
        for (index, chip) in self.types.iter().enumerate() {
            if index != 0 {
                output.push(',');
            }
            push_string(output, kind_name(*chip));
        }
        output.push_str(if self.show_all {
            "],\"showAll\":true"
        } else {
            "],\"showAll\":false"
        });
    }
}

pub fn document_type(name: &str) -> &'static str {
    Chip::ALL
        .into_iter()
        .find(|chip| chip.accepts(name))
        .map_or("all", kind_name)
}

fn kind_name(chip: Chip) -> &'static str {
    match chip {
        Chip::Word => "word",
        Chip::Excel => "excel",
        Chip::PowerPoint => "powerpoint",
        Chip::Pdf => "pdf",
    }
}

fn chip(kind: &str) -> Result<Chip, json::Error> {
    match kind {
        "word" => Ok(Chip::Word),
        "excel" => Ok(Chip::Excel),
        "powerpoint" => Ok(Chip::PowerPoint),
        "pdf" => Ok(Chip::Pdf),
        _ => Err(json::Error::Malformed),
    }
}
