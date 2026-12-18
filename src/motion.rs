#![forbid(unsafe_code)]
//! Fluent motion (docs/ux-spec.md, "Motion"): easing curves, durations and
//! the small animation states the views keep. Pure and clock-free: callers
//! pass the time in milliseconds and whether the system "Animation effects"
//! setting is on. With it off every animation is at its final value at once
//! and nothing stays active, so no frame timer runs.

use crate::geometry::Edge;

/// The frame interval of the UI timer while something animates (about
/// 60 Hz; Windows rounds timers up to its tick).
pub const FRAME_MS: u32 = 16;
/// The flyout entrance: a slide in from the taskbar edge.
pub const ENTRANCE_MS: u32 = 200;
/// The entrance's content fade, on the same start.
pub const ENTRANCE_FADE_MS: u32 = 167;
/// How far the flyout slides in, in DIPs.
pub const ENTRANCE_DIPS: i32 = 32;
/// The row hover card fades in and out.
pub const HOVER_IN_MS: u32 = 100;
pub const HOVER_OUT_MS: u32 = 120;
/// A wheel scroll glides to its target.
pub const SCROLL_MS: u32 = 150;
/// No animation runs longer, whatever a caller asks for.
pub const MAX_MS: u32 = 500;
/// One wheel notch (`WHEEL_DELTA`) scrolls this many DIPs.
pub const WHEEL_DIPS: i32 = 48;
const WHEEL_DELTA: i32 = 120;

/// A CSS-style cubic Bézier easing curve from (0, 0) to (1, 1) with control
/// points (x1, y1) and (x2, y2); x1 and x2 lie in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
}

/// Fluent "decelerate" (fast out, slow in), for entrances and movement:
/// `cubic-bezier(0, 0, 0, 1)`.
pub const DECELERATE: Curve = Curve::new(0.0, 0.0, 0.0, 1.0);
/// Constant speed, for opacity cross-fades.
pub const LINEAR: Curve = Curve::new(0.0, 0.0, 1.0, 1.0);

fn bezier(first: f32, second: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    3.0 * u * u * t * first + 3.0 * u * t * t * second + t * t * t
}

impl Curve {
    #[must_use]
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self { x1, y1, x2, y2 }
    }

    /// The eased value for linear progress `t` (0..=1, clamped). Solves the
    /// curve's x for `t` by bisection: bounded, without recursion or `std`.
    #[must_use]
    pub fn ease(self, t: f32) -> f32 {
        if t.is_nan() || t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let (mut low, mut high) = (0.0_f32, 1.0_f32);
        for _ in 0..24 {
            let middle = (low + high) * 0.5;
            if bezier(self.x1, self.x2, middle) < t {
                low = middle;
            } else {
                high = middle;
            }
        }
        bezier(self.y1, self.y2, (low + high) * 0.5)
    }
}

/// A duration no animation exceeds.
#[must_use]
pub const fn clamp_duration(milliseconds: u32) -> u32 {
    if milliseconds > MAX_MS {
        MAX_MS
    } else {
        milliseconds
    }
}

/// Linear progress 0..=1 after `elapsed` of `duration` milliseconds; a
/// zero duration is complete at once.
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "Both values are at most MAX_MS, exact in f32"
)]
pub fn progress(elapsed: u64, duration: u32) -> f32 {
    if duration == 0 {
        return 1.0;
    }
    let elapsed = elapsed.min(u64::from(duration));
    elapsed as f32 / duration as f32
}

/// Rounds to the nearest whole number (`f32::round` is not in `core`).
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "Animated positions and offsets are small"
)]
pub fn round(value: f32) -> i32 {
    if value >= 0.0 {
        (value + 0.5) as i32
    } else {
        (value - 0.5) as i32
    }
}

/// One value moving from `from` to `to` along a curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    from: f32,
    to: f32,
    start: u64,
    duration: u32,
    curve: Curve,
}

impl Tween {
    /// A value at rest.
    #[must_use]
    pub const fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: 0,
            duration: 0,
            curve: LINEAR,
        }
    }

    /// A move starting at `now`. Without animations (or without a change) it
    /// is at `to` immediately.
    #[must_use]
    pub fn new(from: f32, to: f32, now: u64, duration: u32, curve: Curve, enabled: bool) -> Self {
        let still = from.to_bits() == to.to_bits();
        Self {
            from,
            to,
            start: now,
            duration: if enabled && !still {
                clamp_duration(duration)
            } else {
                0
            },
            curve,
        }
    }

    #[must_use]
    pub fn value(&self, now: u64) -> f32 {
        let t = progress(now.saturating_sub(self.start), self.duration);
        if t >= 1.0 {
            self.to
        } else {
            self.from + (self.to - self.from) * self.curve.ease(t)
        }
    }

    #[must_use]
    pub const fn target(&self) -> f32 {
        self.to
    }

    #[must_use]
    pub fn done(&self, now: u64) -> bool {
        now.saturating_sub(self.start) >= u64::from(self.duration)
    }
}

/// A cross-fade between at most two keys (the row the pointer entered fades
/// in while the one it left fades out). Selection is not a fade: callers
/// draw it at full strength.
#[derive(Clone, Copy, Debug)]
pub struct Fade<K> {
    shown: Option<K>,
    entering: Tween,
    hidden: Option<K>,
    leaving: Tween,
    now: u64,
    active: bool,
}

impl<K: Copy + Eq> Default for Fade<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Copy + Eq> Fade<K> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            shown: None,
            entering: Tween::at(1.0),
            hidden: None,
            leaving: Tween::at(0.0),
            now: 0,
            active: false,
        }
    }

    /// Shows `key` (or nothing). A reversed fade continues from the
    /// strength it had reached.
    pub fn set(&mut self, key: Option<K>, now: u64, enabled: bool) {
        if key == self.shown {
            return;
        }
        let entering = key.map_or(0.0, |key| self.alpha_at(key, now));
        let leaving = self.shown.map_or(0.0, |key| self.alpha_at(key, now));
        self.hidden = self.shown;
        self.leaving = Tween::new(leaving, 0.0, now, HOVER_OUT_MS, LINEAR, enabled);
        self.shown = key;
        self.entering = Tween::new(entering, 1.0, now, HOVER_IN_MS, LINEAR, enabled);
        self.now = now;
        self.active = !self.leaving.done(now) || !self.entering.done(now);
        if !self.active {
            self.hidden = None;
        }
    }

    /// Shows `key` at full strength at once (the rows changed).
    pub fn reset(&mut self, key: Option<K>) {
        *self = Self::new();
        self.shown = key;
    }

    /// The strength 0..=1 of `key` at the last `set` or `step`.
    #[must_use]
    pub fn alpha(&self, key: K) -> f32 {
        self.alpha_at(key, self.now)
    }

    fn alpha_at(&self, key: K, now: u64) -> f32 {
        if self.shown == Some(key) {
            self.entering.value(now)
        } else if self.hidden == Some(key) {
            self.leaving.value(now)
        } else {
            0.0
        }
    }

    /// The key fading in or shown.
    #[must_use]
    pub const fn shown(&self) -> Option<K> {
        self.shown
    }

    /// Advances to `now`; whether the fade still runs.
    pub fn step(&mut self, now: u64) -> bool {
        self.now = now;
        if self.active && self.leaving.done(now) && self.entering.done(now) {
            self.active = false;
            self.hidden = None;
        }
        self.active
    }

    #[must_use]
    pub const fn active(&self) -> bool {
        self.active
    }
}

/// A wheel scroll gliding to its target. The view owns the real position
/// (and its accessibility proxy); this only says where to show next, and
/// yields when anything else (keys, assistive technology, a new filter)
/// moved the position meanwhile.
#[derive(Clone, Copy, Debug)]
pub struct Scroll {
    tween: Tween,
    last: i32,
    active: bool,
}

impl Default for Scroll {
    fn default() -> Self {
        Self::new()
    }
}

impl Scroll {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tween: Tween::at(0.0),
            last: 0,
            active: false,
        }
    }

    /// Scrolls `delta` DIPs from `current`, the shown position; a scroll
    /// still running continues from its target, so fast wheel turns add up.
    /// The target stays in `0..=max`. Returns the position to show now:
    /// the target itself when animations are off.
    #[expect(
        clippy::cast_precision_loss,
        reason = "Scroll positions are far below 2^24 DIPs"
    )]
    pub fn by(&mut self, current: i32, delta: i32, max: i32, now: u64, enabled: bool) -> i32 {
        let base = if self.active && current == self.last {
            round(self.tween.target())
        } else {
            current
        };
        let target = base.saturating_add(delta).clamp(0, max.max(0));
        if !enabled || target == current {
            self.active = false;
            self.last = target;
            return target;
        }
        self.tween = Tween::new(
            current as f32,
            target as f32,
            now,
            SCROLL_MS,
            DECELERATE,
            true,
        );
        self.last = current;
        self.active = true;
        current
    }

    /// The position to show at `now`, or `None` when nothing glides or the
    /// position moved by other means since the last step (the glide yields).
    pub fn step(&mut self, current: i32, now: u64) -> Option<i32> {
        if !self.active {
            return None;
        }
        if current != self.last {
            self.active = false;
            return None;
        }
        let value = if self.tween.done(now) {
            self.active = false;
            round(self.tween.target())
        } else {
            round(self.tween.value(now))
        };
        self.last = value;
        Some(value)
    }

    /// Records the position the view actually shows after a step (a list
    /// view rounds to whole pixels), so the next step does not mistake it
    /// for an outside move.
    pub fn settle(&mut self, shown: i32) {
        self.last = shown;
    }

    pub fn stop(&mut self) {
        self.active = false;
    }

    #[must_use]
    pub const fn active(&self) -> bool {
        self.active
    }
}

/// Turns `WM_MOUSEWHEEL` deltas into DIPs. High-resolution wheels and
/// touchpads send fractions of a notch; the remainder is kept until it adds
/// up to whole DIPs, and dropped when the direction reverses.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wheel {
    rest: i32,
}

impl Wheel {
    #[must_use]
    pub const fn new() -> Self {
        Self { rest: 0 }
    }

    /// The DIPs to scroll down (negative: up) for a wheel `delta` (positive
    /// is a turn away from the user, which scrolls up).
    pub fn scroll(&mut self, delta: i32) -> i32 {
        let down = delta.saturating_neg();
        if (down > 0 && self.rest < 0) || (down < 0 && self.rest > 0) {
            self.rest = 0;
        }
        let total = down.saturating_mul(WHEEL_DIPS).saturating_add(self.rest);
        self.rest = total % WHEEL_DELTA;
        total / WHEEL_DELTA
    }
}

/// The flyout's entrance: it starts `distance` from its place, displaced
/// toward the taskbar edge, and glides in while its content fades in.
#[derive(Clone, Copy, Debug)]
pub struct Entrance {
    slide: Tween,
    fade: Tween,
}

impl Entrance {
    /// An entrance starting at `now`; `None` without animations.
    #[must_use]
    pub fn new(now: u64, enabled: bool) -> Option<Self> {
        enabled.then(|| Self {
            slide: Tween::new(1.0, 0.0, now, ENTRANCE_MS, DECELERATE, true),
            fade: Tween::new(0.0, 1.0, now, ENTRANCE_FADE_MS, DECELERATE, true),
        })
    }

    /// The remaining displacement of a `distance` slide at `now`.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "Slide distances are a few dozen pixels"
    )]
    pub fn offset(&self, now: u64, distance: i32) -> i32 {
        round(distance as f32 * self.slide.value(now))
    }

    /// The content opacity at `now`.
    #[must_use]
    pub fn opacity(&self, now: u64) -> f32 {
        self.fade.value(now)
    }

    #[must_use]
    pub fn done(&self, now: u64) -> bool {
        self.slide.done(now) && self.fade.done(now)
    }
}

/// Where the flyout starts its entrance relative to its place, `distance`
/// pixels toward the taskbar edge (x, y).
#[must_use]
pub const fn entrance_offset(edge: Edge, distance: i32) -> (i32, i32) {
    match edge {
        Edge::Bottom => (0, distance),
        Edge::Top => (0, -distance),
        Edge::Left => (-distance, 0),
        Edge::Right => (distance, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Curve, DECELERATE, ENTRANCE_MS, Entrance, Fade, HOVER_IN_MS, HOVER_OUT_MS, LINEAR, MAX_MS,
        SCROLL_MS, Scroll, Tween, Wheel, clamp_duration, entrance_offset, progress, round,
    };
    use crate::geometry::Edge;

    fn near(actual: f32, expected: f32) -> bool {
        let difference = actual - expected;
        difference < 0.002 && difference > -0.002
    }

    #[test]
    fn curves_start_and_end_exactly_and_decelerate_front_loads() {
        for curve in [DECELERATE, LINEAR, Curve::new(0.8, 0.0, 0.2, 1.0)] {
            assert!(near(curve.ease(0.0), 0.0));
            assert!(near(curve.ease(1.0), 1.0));
            assert!(near(curve.ease(-1.0), 0.0));
            assert!(near(curve.ease(2.0), 1.0));
            assert!(near(curve.ease(f32::NAN), 0.0));
        }
        assert!(near(LINEAR.ease(0.25), 0.25));
        assert!(near(LINEAR.ease(0.5), 0.5));
        // cubic-bezier(0, 0, 0, 1) has x = t^3 and y = 3t^2 - 2t^3:
        // at x = 0.125, t = 0.5 and y = 0.5.
        assert!(near(DECELERATE.ease(0.125), 0.5));
        assert!(DECELERATE.ease(0.08) > 0.35, "most of the move comes first");
        let mut previous = 0.0;
        for step in 1..=100 {
            #[expect(clippy::cast_precision_loss, reason = "A small loop index")]
            let value = DECELERATE.ease(step as f32 / 100.0);
            assert!(value >= previous, "monotonic at {step}");
            previous = value;
        }
    }

    #[test]
    fn durations_are_clamped_and_progress_is_bounded() {
        assert_eq!(clamp_duration(100), 100);
        assert_eq!(clamp_duration(10_000), MAX_MS);
        assert!(near(progress(0, 0), 1.0));
        assert!(near(progress(50, 100), 0.5));
        assert!(near(progress(1_000, 100), 1.0));
        let long = Tween::new(0.0, 1.0, 0, 60_000, LINEAR, true);
        assert!(long.done(u64::from(MAX_MS)));
        assert_eq!(round(1.5), 2);
        assert_eq!(round(-1.5), -2);
        assert_eq!(round(0.49), 0);
    }

    #[test]
    fn without_animations_every_value_is_final_at_once() {
        let tween = Tween::new(0.0, 10.0, 5, 200, DECELERATE, false);
        assert!(tween.done(5));
        assert!(near(tween.value(5), 10.0));

        let mut fade = Fade::new();
        fade.set(Some(3_usize), 0, false);
        assert!(!fade.active());
        assert!(near(fade.alpha(3), 1.0));
        fade.set(Some(4), 1, false);
        assert!(near(fade.alpha(3), 0.0));
        assert!(near(fade.alpha(4), 1.0));
        assert!(!fade.active());

        let mut scroll = Scroll::new();
        assert_eq!(scroll.by(0, 48, 1_000, 0, false), 48);
        assert!(!scroll.active());
        assert_eq!(scroll.step(48, 1), None);

        assert!(Entrance::new(0, false).is_none());
    }

    #[test]
    fn a_hover_fade_crosses_and_finishes() {
        let mut fade = Fade::new();
        fade.set(Some(1_usize), 1_000, true);
        assert!(fade.active());
        assert!(near(fade.alpha(1), 0.0));
        assert!(fade.step(1_050));
        assert!(near(fade.alpha(1), 0.5));
        // Moving on mid-fade: row 1 leaves from where it was.
        fade.set(Some(2), 1_050, true);
        assert!(near(fade.alpha(1), 0.5));
        assert!(near(fade.alpha(2), 0.0));
        fade.step(1_050 + u64::from(HOVER_IN_MS));
        assert!(near(fade.alpha(2), 1.0));
        assert!(fade.active(), "the slower fade-out still runs");
        assert!(!fade.step(1_050 + u64::from(HOVER_OUT_MS)));
        assert!(near(fade.alpha(1), 0.0));
        assert_eq!(fade.shown(), Some(2));
        // Coming back continues from the current strength.
        fade.set(None, 2_000, true);
        fade.step(2_060);
        let left = fade.alpha(2);
        assert!(left > 0.0 && left < 1.0);
        fade.set(Some(2), 2_060, true);
        assert!(near(fade.alpha(2), left));
        fade.reset(Some(7));
        assert!(!fade.active());
        assert!(near(fade.alpha(7), 1.0));
        assert!(near(fade.alpha(2), 0.0));
    }

    #[test]
    fn a_wheel_scroll_glides_adds_up_and_yields() {
        let mut scroll = Scroll::new();
        assert_eq!(scroll.by(100, 48, 1_000, 0, true), 100);
        assert!(scroll.active());
        let first = scroll.step(100, 16).unwrap();
        assert!(first > 100 && first < 148);
        // A second notch while gliding aims past the first target.
        assert_eq!(scroll.by(first, 48, 1_000, 16, true), first);
        let mut now = 16;
        let mut position = first;
        while let Some(next) = scroll.step(position, now) {
            assert!(next >= position);
            position = next;
            now += 16;
        }
        assert_eq!(position, 196);
        assert!(now <= 16 + u64::from(SCROLL_MS) + 32);
        // The target is clamped to the content.
        assert_eq!(scroll.by(990, 48, 1_000, 0, true), 990);
        let mut position = 990;
        let mut now = 0;
        while let Some(next) = scroll.step(position, now) {
            position = next;
            now += 16;
        }
        assert_eq!(position, 1_000);
        // Another move (a key) cancels the glide.
        scroll.by(0, 480, 1_000, 0, true);
        let shown = scroll.step(0, 16).unwrap();
        assert_eq!(scroll.step(shown + 68, 32), None);
        assert!(!scroll.active());
        // A list view that rounds reports what it shows.
        scroll.by(0, 100, 1_000, 0, true);
        let wanted = scroll.step(0, 16).unwrap();
        scroll.settle(wanted - 1);
        assert!(scroll.step(wanted - 1, 32).is_some());
    }

    #[test]
    fn wheel_deltas_accumulate_partial_notches() {
        let mut wheel = Wheel::new();
        assert_eq!(wheel.scroll(120), -48);
        assert_eq!(wheel.scroll(-240), 96);
        // A touchpad's small deltas add up instead of being lost.
        let mut total = 0;
        for _ in 0..40 {
            total += wheel.scroll(-3);
        }
        assert_eq!(total, 48);
        // Reversing drops the remainder of the other direction.
        assert_eq!(wheel.scroll(-1), 0);
        assert_eq!(wheel.scroll(2), 0);
        assert_eq!(wheel.scroll(3), -2);
    }

    #[test]
    fn the_entrance_slides_from_the_taskbar_and_fades_in() {
        let entrance = Entrance::new(500, true).unwrap();
        assert_eq!(entrance.offset(500, 48), 48);
        assert!(near(entrance.opacity(500), 0.0));
        let early = entrance.offset(516, 48);
        assert!(early < 48 && early > 0);
        assert!(entrance.opacity(516) > 0.3);
        assert!(!entrance.done(516));
        let end = 500 + u64::from(ENTRANCE_MS);
        assert_eq!(entrance.offset(end, 48), 0);
        assert!(near(entrance.opacity(end), 1.0));
        assert!(entrance.done(end));
        assert_eq!(entrance_offset(Edge::Bottom, 40), (0, 40));
        assert_eq!(entrance_offset(Edge::Top, 40), (0, -40));
        assert_eq!(entrance_offset(Edge::Left, 40), (-40, 0));
        assert_eq!(entrance_offset(Edge::Right, 40), (40, 0));
    }
}
