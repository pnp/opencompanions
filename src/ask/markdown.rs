//! A bounded Markdown subset for the OS rich-text control. No HTML or RTF input.

use super::sources::{Catalog, Source};
use alloc::{string::String, vec::Vec};
use core::fmt::Write;

#[derive(Debug, Eq, PartialEq)]
pub struct InvalidDocument;

/// Escapes a bounded literal target for display, without parsing Markdown.
///
/// # Errors
///
/// Rejects targets larger than an answer or containing a NUL.
pub fn literal(input: &str) -> Result<String, InvalidDocument> {
    if input.len() > crate::workiq::MAX_ANSWER_BYTES || input.contains('\0') {
        return Err(InvalidDocument);
    }
    let mut out = String::from("{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Segoe UI;}}\\uc1\\fs24 ");
    text(&mut out, &crate::text::neutralize(input));
    out.push('}');
    Ok(out)
}

fn text(out: &mut String, input: &str) {
    for unit in input.encode_utf16() {
        match unit {
            9 => out.push_str("\\tab "),
            13 => {}
            32..=126 => {
                if matches!(unit, 92 | 123 | 125) {
                    out.push('\\');
                }
                out.push(char::from(unit.to_le_bytes()[0]));
            }
            _ => {
                let signed = i16::from_ne_bytes(unit.to_ne_bytes());
                let _ = write!(out, "\\u{signed}?");
            }
        }
    }
}

fn citation(out: &mut String, label: &str, index: usize) {
    if !label.trim().is_empty() && !label.trim().bytes().all(|b| b.is_ascii_digit()) {
        text(out, label);
        out.push(' ');
    }
    let _ = write!(out, "[{index}]");
}

fn inline(out: &mut String, mut input: &str, links: &mut Catalog) {
    let mut budget = input.len().saturating_mul(8);
    while let Some(ch) = input.chars().next() {
        let mut consumed = false;
        for (marker, style) in [
            ("**", "\\b "),
            ("__", "\\b "),
            ("`", "\\f1 "),
            ("*", "\\i "),
        ] {
            if let Some(after) = input.strip_prefix(marker) {
                let Some(remaining) = budget.checked_sub(after.len()) else {
                    text(out, input);
                    return;
                };
                budget = remaining;
                if let Some(end) = after.find(marker).filter(|end| *end > 0) {
                    out.push('{');
                    out.push_str(style);
                    text(out, &after[..end]);
                    out.push('}');
                    input = &after[end + marker.len()..];
                    consumed = true;
                    break;
                }
            }
        }
        if consumed {
            continue;
        }
        if let Some(after) = input.strip_prefix('[') {
            let close = after.find(']');
            let scanned = close.map_or(after.len(), |end| end + 1);
            let Some(remaining) = budget.checked_sub(scanned) else {
                text(out, input);
                return;
            };
            budget = remaining;
            if let Some(end) = close {
                let label = &after[..end];
                let remaining = &after[end + 1..];
                if let Some(target) = remaining.strip_prefix('(') {
                    let close = link_end(target);
                    let scanned = close.map_or(target.len(), |end| end + 1);
                    let Some(remaining_budget) = budget.checked_sub(scanned) else {
                        text(out, input);
                        return;
                    };
                    budget = remaining_budget;
                    if let Some(end) = close {
                        if let Some(index) = links.add(label, &target[..end]) {
                            citation(out, label, index);
                            input = &target[end + 1..];
                            continue;
                        }
                    }
                }
                if let Some(reference) = remaining.strip_prefix('[') {
                    if let Some(close) = reference.find(']') {
                        if let Some(index) = links.reference(&reference[..close], label) {
                            citation(out, label, index);
                            input = &reference[close + 1..];
                            continue;
                        }
                    }
                }
                if let Some(index) = links.reference(label, "") {
                    citation(out, "", index);
                    input = remaining;
                    continue;
                }
            }
        }
        let end = ch.len_utf8();
        text(out, &input[..end]);
        input = &input[end..];
    }
}

fn link_end(input: &str) -> Option<usize> {
    let mut depth = 0_u8;
    for (index, ch) in input.char_indices() {
        match ch {
            '(' => depth = depth.checked_add(1).filter(|depth| *depth <= 8)?,
            ')' if depth == 0 => return Some(index),
            ')' => depth -= 1,
            '\r' | '\n' => return None,
            _ => {}
        }
    }
    None
}

fn separator(line: &str) -> bool {
    let line = line.trim().trim_matches('|');
    let mut cells = 0;
    for cell in line.split('|') {
        let cell = cell.trim().trim_matches(':');
        if cell.len() < 3 || !cell.bytes().all(|byte| byte == b'-') {
            return false;
        }
        cells += 1;
    }
    cells > 0
}

/// Converts display text to generated RTF without a generated source footer.
///
/// # Errors
///
/// Rejects oversized input, control characters or invalid display dimensions.
pub fn document(input: &str, width_dips: u32) -> Result<String, InvalidDocument> {
    render(input, width_dips).map(|document| document.rtf)
}

pub struct Document {
    pub rtf: String,
    pub sources: Vec<Source>,
}

/// Separates generated answer formatting from exact, inert source metadata.
///
/// # Errors
///
/// Rejects oversized input, controls or invalid display dimensions.
pub fn render(input: &str, width_dips: u32) -> Result<Document, InvalidDocument> {
    if input.len() > crate::workiq::MAX_ANSWER_BYTES
        || !(64..=4096).contains(&width_dips)
        || input
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\r' | '\n'))
    {
        return Err(InvalidDocument);
    }
    let mut out =
        String::from("{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Segoe UI;}{\\f1 Consolas;}}\\uc1\\fs24 ");
    let mut links = Catalog::default();
    let input = links.footer(input);
    let mut paragraphs = input.lines().peekable();
    let mut code = false;
    let mut table = false;
    while let Some(line) = paragraphs.next() {
        if out.len() > 1024 * 1024 {
            return Err(InvalidDocument);
        }
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            code = !code;
            continue;
        }
        if code {
            out.push_str("{\\f1 ");
            text(&mut out, line);
            out.push_str("}\\par\n");
            continue;
        }
        if separator(trimmed) && table {
            continue;
        }
        let header = paragraphs.peek().is_some_and(|next| separator(next));
        if (table || header) && trimmed.contains('|') {
            let row = trimmed.strip_prefix('|').unwrap_or(trimmed);
            let row = row.strip_suffix('|').unwrap_or(row);
            let cells: Vec<_> = row.split('|').take(9).collect();
            if (1..=8).contains(&cells.len()) {
                out.push_str("\\trowd\\trgaph80 ");
                let columns = u32::try_from(cells.len()).map_err(|_| InvalidDocument)?;
                for index in 1..=columns {
                    let _ = write!(out, "\\cellx{}", width_dips * 15 * index / columns);
                }
                out.push_str("\\pard\\intbl ");
                for cell in cells {
                    if header {
                        out.push_str("\\b ");
                    }
                    inline(&mut out, cell.trim(), &mut links);
                    out.push_str("\\b0\\cell ");
                }
                out.push_str("\\row\\pard\n");
                table = true;
                continue;
            }
        }
        table = false;
        out.push_str("\\pard\\sa100 ");
        let heading = trimmed.trim_start_matches('#');
        let content = if heading.len() != trimmed.len() && heading.starts_with(' ') {
            out.push_str("\\b\\fs30 ");
            heading.trim_start()
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            out.push_str("\\bullet\\tab ");
            item
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            out.push_str("\\li240 ");
            quote
        } else {
            line
        };
        inline(&mut out, content, &mut links);
        out.push_str("\\b0\\fs24\\par\n");
    }
    out.push('}');
    if out.len() > 1024 * 1024 {
        return Err(InvalidDocument);
    }
    Ok(Document {
        rtf: out,
        sources: links.sources,
    })
}
