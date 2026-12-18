//! Organization card outlines over the existing native, accessible list.

use companion::list::List;
use companion::organization::{MAX_DEPTH, Role};

use super::super::palette::Palette;
use crate::com::{Canvas, Rect};

pub(super) fn paint(
    canvas: &mut Canvas<'_>,
    colors: &Palette,
    list: &List,
    [left, top, right, bottom]: Rect,
    focus: &str,
    entries: &[Option<(Role, u8)>],
) {
    if right <= left || bottom <= top {
        return;
    }
    canvas.clip([left - 16, top, right, bottom]);
    let mut previous = None;
    let mut manager = None;
    let mut peer = None;
    let mut branches = [None; MAX_DEPTH as usize + 1];
    for (index, row) in list.visible().enumerate() {
        let Some((start, end)) = list.row_span(index) else {
            continue;
        };
        let Some(Some((role, depth))) = entries.get(index) else {
            continue;
        };
        let middle = top + (start + end) / 2;
        let (stem, from) = match role {
            Role::Ancestor | Role::Manager | Role::Focus => {
                let from = previous;
                previous = Some(middle);
                if *role == Role::Manager {
                    manager = Some(middle);
                }
                if *role == Role::Focus {
                    branches[0] = Some(middle);
                }
                (left - 10, from)
            }
            Role::Peer => {
                let from = peer.or(manager);
                peer = Some(middle);
                (left - 14, from)
            }
            Role::Report => {
                let level = usize::from(*depth).min(usize::from(MAX_DEPTH));
                let from = branches[level].or(branches[level.saturating_sub(1)]);
                branches[level] = Some(middle);
                for branch in branches.iter_mut().skip(level + 1) {
                    *branch = None;
                }
                (left - 10 + i32::from(*depth) * 3, from)
            }
        };
        if let Some(y) = from {
            canvas.fill([stem, y, stem + 1, middle], 0.0, &colors.border);
            canvas.fill([stem, middle, left + 4, middle + 1], 0.0, &colors.border);
        }
        let rect = [left + 4, top + start + 3, right - 4, top + end - 3];
        let selected = row.id == focus;
        if selected {
            canvas.fill(rect, 6.0, &colors.soft);
        }
        canvas.stroke(
            rect,
            6.0,
            1.0,
            if selected {
                &colors.accent
            } else {
                &colors.border
            },
        );
    }
    canvas.unclip();
}
