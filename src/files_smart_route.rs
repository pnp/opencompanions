#[path = "files_smart_punctuation.rs"]
mod punctuation;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Graph,
    WorkIq,
}

/// Mac-compatible Files policy. Routing does not submit or normalize the saved query.
#[must_use]
pub fn route(query: &str, enabled: bool) -> Route {
    if !enabled {
        return Route::Graph;
    }
    let query = query.trim().to_lowercase();
    let count = query.split_whitespace().count();
    if count < 3 {
        return Route::Graph;
    }
    let filename = query.trim_matches(['"', '\'', '?', '!']);
    let basename = filename.rsplit('/').next().unwrap_or(filename);
    if basename.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && matches!(
                extension,
                "doc"
                    | "docx"
                    | "docm"
                    | "xls"
                    | "xlsx"
                    | "xlsm"
                    | "ppt"
                    | "pptx"
                    | "pdf"
                    | "md"
                    | "json"
                    | "txt"
                    | "csv"
                    | "xml"
                    | "html"
                    | "zip"
            )
    }) {
        return Route::Graph;
    }
    let Some(first) = query.split_whitespace().next() else {
        return Route::Graph;
    };
    if matches!(
        first,
        "what"
            | "whats"
            | "what's"
            | "which"
            | "where"
            | "were"
            | "who"
            | "when"
            | "why"
            | "how"
            | "is"
            | "are"
            | "was"
            | "can"
            | "could"
            | "would"
            | "should"
            | "did"
            | "does"
            | "hva"
            | "hvilket"
            | "hvilken"
            | "hvilke"
            | "hvor"
            | "hvem"
            | "n\u{e5}r"
            | "hvordan"
    ) {
        return Route::WorkIq;
    }
    if count >= 5
        && matches!(first, "find" | "show" | "locate" | "finn" | "vis")
        && query.split_whitespace().any(|word| {
            matches!(
                word.trim_matches(punctuation::punctuation),
                "tagged"
                    | "mentioned"
                    | "discussed"
                    | "shared"
                    | "sent"
                    | "meeting"
                    | "yesterday"
                    | "last"
                    | "tagget"
                    | "nevnte"
                    | "delte"
                    | "sendte"
                    | "m\u{f8}te"
                    | "forrige"
            )
        })
    {
        Route::WorkIq
    } else {
        Route::Graph
    }
}
