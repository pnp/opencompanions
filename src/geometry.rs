#![forbid(unsafe_code)]

/// Physical screen coordinates, including negative virtual-screen positions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// A rectangle with exclusive right and bottom edges.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Desired physical-pixel dimensions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidGeometry;

/// Convert device-independent units to physical pixels.
#[must_use]
#[inline(never)]
pub fn scale_dips(value: i32, dpi: u32) -> Option<i32> {
    i32::try_from((i64::from(value) * i64::from(dpi) + 48) / 96).ok()
}

/// The origin and size of the rectangle Windows suggests with
/// `WM_DPICHANGED`, which keeps the window on the monitor whose scale it now
/// has. `None` for an empty, inverted or overflowing rectangle (ignored).
/// Coordinates may be negative (monitors left of or above the primary).
#[must_use]
pub fn suggested(rect: Rect) -> Option<(Point, Size)> {
    if !rect.is_valid() {
        return None;
    }
    let width = rect.right.checked_sub(rect.left)?;
    let height = rect.bottom.checked_sub(rect.top)?;
    Some((
        Point {
            x: rect.left,
            y: rect.top,
        },
        Size { width, height },
    ))
}

impl Rect {
    fn is_valid(self) -> bool {
        self.left < self.right && self.top < self.bottom
    }

    fn contains(self, point: Point) -> bool {
        point.x >= self.left && point.x < self.right && point.y >= self.top && point.y < self.bottom
    }

    fn contains_rect(self, rect: Self) -> bool {
        rect.left >= self.left
            && rect.top >= self.top
            && rect.right <= self.right
            && rect.bottom <= self.bottom
    }
}

/// Infer the taskbar edge from its window bounds on the selected monitor.
#[must_use]
pub fn taskbar_edge(monitor: Rect, taskbar: Rect) -> Option<Edge> {
    if !monitor.is_valid() || !taskbar.is_valid() {
        return None;
    }

    let width = i64::from(taskbar.right) - i64::from(taskbar.left);
    let height = i64::from(taskbar.bottom) - i64::from(taskbar.top);
    let center_x = i64::from(taskbar.left) + width / 2;
    let center_y = i64::from(taskbar.top) + height / 2;
    if width >= height {
        let top_distance = (center_y - i64::from(monitor.top)).abs();
        let bottom_distance = (center_y - i64::from(monitor.bottom)).abs();
        Some(if top_distance < bottom_distance {
            Edge::Top
        } else {
            Edge::Bottom
        })
    } else {
        let left_distance = (center_x - i64::from(monitor.left)).abs();
        let right_distance = (center_x - i64::from(monitor.right)).abs();
        Some(if left_distance < right_distance {
            Edge::Left
        } else {
            Edge::Right
        })
    }
}

fn infer_edge(monitor: Rect, work: Rect) -> Edge {
    let mut edge = Edge::Bottom;
    let mut largest = i64::from(monitor.bottom) - i64::from(work.bottom);
    let top = i64::from(work.top) - i64::from(monitor.top);
    if top > largest {
        edge = Edge::Top;
        largest = top;
    }
    let left = i64::from(work.left) - i64::from(monitor.left);
    if left > largest {
        edge = Edge::Left;
        largest = left;
    }
    if i64::from(monitor.right) - i64::from(work.right) > largest {
        edge = Edge::Right;
    }
    edge
}

/// The edge the flyout is placed against: the taskbar's, or else the side
/// where the work area leaves the most room (as [`place`] decides).
#[must_use]
pub fn flyout_edge(monitor: Rect, work: Rect, edge: Option<Edge>) -> Edge {
    edge.unwrap_or_else(|| infer_edge(monitor, work))
}

/// The space between the flyout and the taskbar edge, like Windows 11 Start.
/// The same space separates it from the other work-area edges.
pub const TASKBAR_GAP_DIPS: i32 = 12;

/// Place a flyout `gap` pixels from the taskbar edge of the work area and
/// clamp it to the work area inset by the same gap.
///
/// The cursor only chooses the position along the taskbar edge: with the
/// cursor on the taskbar the flyout centres on it; otherwise (Explorer launch,
/// shortcut key) it centres along the edge like Start. A work area too small
/// for the gap on both sides is used without it.
///
/// # Errors
///
/// Returns `InvalidGeometry` for invalid monitor/work rectangles, dimensions,
/// or a negative gap.
pub fn place(
    cursor: Point,
    monitor: Rect,
    work: Rect,
    edge: Option<Edge>,
    requested: Size,
    gap: i32,
) -> Result<Rect, InvalidGeometry> {
    if !monitor.is_valid()
        || !work.is_valid()
        || !monitor.contains_rect(work)
        || requested.width <= 0
        || requested.height <= 0
        || gap < 0
    {
        return Err(InvalidGeometry);
    }

    let gap = i64::from(gap);
    let inset = |low: i32, high: i32| {
        let (low, high) = (i64::from(low), i64::from(high));
        if high - low > 2 * gap {
            (low + gap, high - gap)
        } else {
            (low, high)
        }
    };
    let (left, right) = inset(work.left, work.right);
    let (top, bottom) = inset(work.top, work.bottom);
    let width = i64::from(requested.width).min(right - left);
    let height = i64::from(requested.height).min(bottom - top);
    let edge = edge.unwrap_or_else(|| infer_edge(monitor, work));
    let on_taskbar = !work.contains(cursor);
    let along_x = if on_taskbar {
        i64::from(cursor.x) - width / 2
    } else {
        left + (right - left - width) / 2
    };
    let along_y = if on_taskbar {
        i64::from(cursor.y) - height / 2
    } else {
        top + (bottom - top - height) / 2
    };

    let (x, y) = match edge {
        Edge::Bottom => (along_x, bottom - height),
        Edge::Top => (along_x, top),
        Edge::Left => (left, along_y),
        Edge::Right => (right - width, along_y),
    };
    let x = x.max(left).min(right - width);
    let y = y.max(top).min(bottom - height);

    Ok(Rect {
        left: i32::try_from(x).map_err(|_| InvalidGeometry)?,
        top: i32::try_from(y).map_err(|_| InvalidGeometry)?,
        right: i32::try_from(x + width).map_err(|_| InvalidGeometry)?,
        bottom: i32::try_from(y + height).map_err(|_| InvalidGeometry)?,
    })
}

/// Centers a bounded popup within the selected monitor's work area.
///
/// # Errors
///
/// Rejects invalid dimensions or a negative work-area inset.
pub fn center(work: Rect, requested: Size, gap: i32) -> Result<Rect, InvalidGeometry> {
    let mut bounds = place(
        Point {
            x: work.left,
            y: work.top,
        },
        work,
        work,
        None,
        requested,
        gap,
    )?;
    let width = i64::from(bounds.right) - i64::from(bounds.left);
    let height = i64::from(bounds.bottom) - i64::from(bounds.top);
    let x = i64::from(work.left) + (i64::from(work.right) - i64::from(work.left) - width) / 2;
    let y = i64::from(work.top) + (i64::from(work.bottom) - i64::from(work.top) - height) / 2;
    bounds.left = i32::try_from(x).map_err(|_| InvalidGeometry)?;
    bounds.right = i32::try_from(x + width).map_err(|_| InvalidGeometry)?;
    bounds.top = i32::try_from(y).map_err(|_| InvalidGeometry)?;
    bounds.bottom = i32::try_from(y + height).map_err(|_| InvalidGeometry)?;
    Ok(bounds)
}

#[cfg(test)]
mod tests {
    use super::{
        Edge, InvalidGeometry, Point, Rect, Size, TASKBAR_GAP_DIPS, place, scale_dips, suggested,
        taskbar_edge,
    };

    #[test]
    fn centered_popup_uses_both_work_area_axes_and_clamps_oversized_content() {
        let work = Rect {
            left: -1800,
            top: 100,
            right: -200,
            bottom: 1000,
        };
        assert_eq!(
            super::center(
                work,
                Size {
                    width: 720,
                    height: 480
                },
                12
            ),
            Ok(Rect {
                left: -1360,
                top: 310,
                right: -640,
                bottom: 790
            })
        );
        assert_eq!(
            super::center(
                work,
                Size {
                    width: 9000,
                    height: 9000
                },
                12
            ),
            Ok(Rect {
                left: -1788,
                top: 112,
                right: -212,
                bottom: 988
            })
        );
        assert!(
            super::center(
                work,
                Size {
                    width: 0,
                    height: 480
                },
                12
            )
            .is_err()
        );
    }

    #[test]
    fn dpi_change_suggestions_accept_negative_origins_and_reject_bad_rectangles() {
        let left_monitor = Rect {
            left: -2560,
            top: -200,
            right: -1885,
            bottom: 886,
        };
        assert_eq!(
            suggested(left_monitor),
            Some((
                Point { x: -2560, y: -200 },
                Size {
                    width: 675,
                    height: 1086
                }
            ))
        );
        let inverted = Rect {
            left: 10,
            top: 10,
            right: 5,
            bottom: 20,
        };
        let empty = Rect {
            right: 10,
            ..inverted
        };
        let overflow = Rect {
            left: i32::MIN,
            top: 0,
            right: i32::MAX,
            bottom: 1,
        };
        for rect in [inverted, empty, overflow] {
            assert_eq!(suggested(rect), None, "{rect:?}");
        }
    }

    const MONITOR: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    const WORK: Rect = Rect {
        bottom: 1040,
        ..MONITOR
    };
    const SIZE: Size = Size {
        width: 450,
        height: 724,
    };

    #[test]
    fn taskbar_gap_is_twelve_dips_scaled_for_the_monitor() {
        let gap = scale_dips(TASKBAR_GAP_DIPS, 144).unwrap();
        assert_eq!(gap, 18);
        let flyout = place(
            Point { x: 1200, y: 1060 },
            MONITOR,
            WORK,
            Some(Edge::Bottom),
            SIZE,
            gap,
        )
        .unwrap();
        assert_eq!(WORK.bottom - flyout.bottom, 18);
    }

    #[test]
    fn dip_scaling_rounds_and_rejects_overflow() {
        assert_eq!(scale_dips(20, 96), Some(20));
        assert_eq!(scale_dips(20, 144), Some(30));
        assert_eq!(scale_dips(i32::MAX, u32::MAX), None);
    }

    #[test]
    fn pointer_on_bottom_taskbar_keeps_the_gap_above_the_taskbar() {
        assert_eq!(
            place(
                Point { x: 1200, y: 1060 },
                MONITOR,
                WORK,
                Some(Edge::Bottom),
                SIZE,
                12
            ),
            Ok(Rect {
                left: 975,
                top: 304,
                right: 1425,
                bottom: 1028
            })
        );
    }

    #[test]
    fn launch_inside_the_work_area_centers_above_the_taskbar() {
        // Explorer and shortcut-key launches ignore the cursor position on
        // its monitor and center like Start.
        for cursor in [Point { x: 1200, y: 400 }, Point { x: 5, y: 1000 }] {
            assert_eq!(
                place(cursor, MONITOR, WORK, None, SIZE, 12),
                Ok(Rect {
                    left: 735,
                    top: 304,
                    right: 1185,
                    bottom: 1028
                })
            );
        }
    }

    #[test]
    fn centered_launch_uses_the_cursor_monitor_work_area() {
        let monitor = Rect {
            left: -1920,
            top: -200,
            right: 0,
            bottom: 880,
        };
        let work = Rect {
            bottom: 832,
            ..monitor
        };
        assert_eq!(
            place(
                Point { x: -100, y: 0 },
                monitor,
                work,
                Some(Edge::Bottom),
                SIZE,
                12
            ),
            Ok(Rect {
                left: -1185,
                top: 96,
                right: -735,
                bottom: 820
            })
        );
    }

    #[test]
    fn inferred_edge_uses_largest_inset_and_keeps_tie_priority() {
        let cursor = Point { x: 900, y: 500 };
        for (work, expected) in [
            (Rect { top: 40, ..MONITOR }, Edge::Top),
            (
                Rect {
                    left: 40,
                    ..MONITOR
                },
                Edge::Left,
            ),
            (
                Rect {
                    right: 1880,
                    ..MONITOR
                },
                Edge::Right,
            ),
            (
                Rect {
                    top: 40,
                    bottom: 1040,
                    ..MONITOR
                },
                Edge::Bottom,
            ),
            (
                Rect {
                    top: 40,
                    left: 40,
                    ..MONITOR
                },
                Edge::Top,
            ),
        ] {
            assert_eq!(
                place(cursor, MONITOR, work, None, SIZE, 12),
                place(cursor, MONITOR, work, Some(expected), SIZE, 12)
            );
        }
    }

    #[test]
    fn left_taskbar_and_negative_monitor_coordinates_work() {
        let monitor = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let work = Rect {
            left: -1880,
            ..monitor
        };
        assert_eq!(
            place(
                Point { x: -1900, y: 300 },
                monitor,
                work,
                Some(Edge::Left),
                SIZE,
                12
            ),
            Ok(Rect {
                left: -1868,
                top: 12,
                right: -1418,
                bottom: 736
            })
        );
        assert_eq!(
            place(
                Point { x: -1800, y: 300 },
                monitor,
                work,
                Some(Edge::Left),
                SIZE,
                12
            ),
            Ok(Rect {
                left: -1868,
                top: 178,
                right: -1418,
                bottom: 902
            })
        );
    }

    #[test]
    fn top_and_right_taskbars_anchor_on_the_interior_side() {
        let top_work = Rect { top: 40, ..MONITOR };
        assert_eq!(
            place(
                Point { x: 800, y: 500 },
                MONITOR,
                top_work,
                Some(Edge::Top),
                SIZE,
                12
            ),
            Ok(Rect {
                left: 735,
                top: 52,
                right: 1185,
                bottom: 776
            })
        );
        let right_work = Rect {
            right: 1880,
            ..MONITOR
        };
        assert_eq!(
            place(
                Point { x: 1000, y: 500 },
                MONITOR,
                right_work,
                Some(Edge::Right),
                SIZE,
                12
            ),
            Ok(Rect {
                left: 1418,
                top: 178,
                right: 1868,
                bottom: 902
            })
        );
    }

    #[test]
    fn oversized_flyout_shrinks_and_invalid_work_area_is_rejected() {
        let small = Rect {
            left: 10,
            top: 10,
            right: 210,
            bottom: 160,
        };
        assert_eq!(
            place(Point { x: 100, y: 100 }, MONITOR, small, None, SIZE, 12),
            Ok(Rect {
                left: 22,
                top: 22,
                right: 198,
                bottom: 148
            })
        );
        // Without room for the gap on both sides the whole work area is used.
        let tiny = Rect {
            right: 30,
            bottom: 30,
            ..small
        };
        assert_eq!(
            place(Point { x: 100, y: 100 }, MONITOR, tiny, None, SIZE, 12),
            Ok(tiny)
        );
        assert_eq!(
            place(
                Point { x: 0, y: 0 },
                MONITOR,
                Rect {
                    right: 2000,
                    ..WORK
                },
                None,
                SIZE,
                12
            ),
            Err(InvalidGeometry)
        );
    }

    #[test]
    fn taskbar_window_bounds_identify_all_four_edges() {
        assert_eq!(
            taskbar_edge(
                MONITOR,
                Rect {
                    top: 1040,
                    ..MONITOR
                }
            ),
            Some(Edge::Bottom)
        );
        assert_eq!(
            taskbar_edge(
                MONITOR,
                Rect {
                    bottom: 40,
                    ..MONITOR
                }
            ),
            Some(Edge::Top)
        );
        assert_eq!(
            taskbar_edge(
                MONITOR,
                Rect {
                    right: 40,
                    ..MONITOR
                }
            ),
            Some(Edge::Left)
        );
        assert_eq!(
            taskbar_edge(
                MONITOR,
                Rect {
                    left: 1880,
                    ..MONITOR
                }
            ),
            Some(Edge::Right)
        );
    }
}
