//! Pointer and touch gestures on the terminal grid, as a small state
//! machine that turns events into [`Effect`]s. It knows nothing of Slint or
//! of the session, so it is tested on its own; `workspace` applies the
//! effects.
//!
//! - **Mouse:** when the program asked for mouse reports (`reporting`),
//!   presses, drags and releases go to it. Otherwise dragging selects and a
//!   double click selects a word. Shift always selects (the caller leaves
//!   `reporting` off), as in xterm.
//! - **Touch:** a drag scrolls; a long press selects a word and a drag after
//!   it extends the selection; a tap clears the selection, or clicks when the
//!   program asked for mouse reports.

use pd_terminal::SelectionKind;
use pd_terminal::input::{Modifiers, MouseAction, MouseButton};

/// How far a finger moves (logical pixels) before a touch is a drag.
pub const TOUCH_SLOP: f32 = 8.0;

/// A pointer event on the grid, already converted to a cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerEvent {
    pub kind: Kind,
    pub button: Option<MouseButton>,
    pub row: usize,
    pub col: usize,
    /// Vertical position in logical pixels (for touch scrolling).
    pub y: f32,
    pub mods: Modifiers,
    pub touch: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Down,
    Move,
    Up,
    DoubleClick,
    Cancel,
}

/// What the terminal should do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Report to the program.
    Mouse(MouseAction, usize, usize, Modifiers),
    SelectStart(usize, usize, SelectionKind),
    SelectExtend(usize, usize),
    SelectClear,
    /// Scroll by rows; positive goes back (as the wheel does).
    Scroll(f32),
    /// Start the long-press timer; it calls [`Gestures::long_press`].
    ArmLongPress,
    CancelLongPress,
}

#[derive(Debug, Default, Clone, Copy)]
struct Touch {
    start_y: f32,
    last_y: f32,
    row: usize,
    col: usize,
    dragging: bool,
    selecting: bool,
}

/// The gesture state between events.
#[derive(Debug, Default)]
pub struct Gestures {
    /// The button pressed while reporting: the program gets its release
    /// even if reporting stops meanwhile.
    reported: Option<MouseButton>,
    /// Where a left press without reporting started.
    anchor: Option<(usize, usize)>,
    selecting: bool,
    last_cell: Option<(usize, usize)>,
    touch: Option<Touch>,
}

impl Gestures {
    /// One event. `reporting`: the program wants mouse reports and the view
    /// shows the live screen. `cell_h`: row height in logical pixels.
    pub fn event(&mut self, e: PointerEvent, reporting: bool, cell_h: f32) -> Vec<Effect> {
        if e.touch {
            return self.touch(e, reporting, cell_h);
        }
        let cell = (e.row, e.col);
        match e.kind {
            Kind::Down => {
                self.last_cell = Some(cell);
                match e.button {
                    Some(b) if reporting => {
                        self.reported = Some(b);
                        vec![Effect::Mouse(MouseAction::Press(b), e.row, e.col, e.mods)]
                    }
                    Some(MouseButton::Left) => {
                        self.anchor = Some(cell);
                        self.selecting = false;
                        vec![Effect::SelectClear]
                    }
                    _ => Vec::new(),
                }
            }
            Kind::Move => {
                if self.last_cell == Some(cell) {
                    return Vec::new(); // same cell: nothing to report or extend
                }
                self.last_cell = Some(cell);
                if self.reported.is_some() || (reporting && self.anchor.is_none()) {
                    return vec![Effect::Mouse(
                        MouseAction::Move(self.reported),
                        e.row,
                        e.col,
                        e.mods,
                    )];
                }
                let Some((r, c)) = self.anchor else {
                    return Vec::new();
                };
                let mut out = Vec::new();
                if !self.selecting {
                    self.selecting = true;
                    out.push(Effect::SelectStart(r, c, SelectionKind::Simple));
                }
                out.push(Effect::SelectExtend(e.row, e.col));
                out
            }
            Kind::Up => {
                self.anchor = None;
                self.selecting = false;
                match self.reported.take() {
                    Some(b) => vec![Effect::Mouse(MouseAction::Release(b), e.row, e.col, e.mods)],
                    None => Vec::new(),
                }
            }
            Kind::DoubleClick if !reporting => {
                self.anchor = None;
                vec![Effect::SelectStart(e.row, e.col, SelectionKind::Word)]
            }
            Kind::DoubleClick => Vec::new(),
            Kind::Cancel => {
                *self = Self::default();
                Vec::new()
            }
        }
    }

    fn touch(&mut self, e: PointerEvent, reporting: bool, cell_h: f32) -> Vec<Effect> {
        match e.kind {
            Kind::Down => {
                self.touch = Some(Touch {
                    start_y: e.y,
                    last_y: e.y,
                    row: e.row,
                    col: e.col,
                    dragging: false,
                    selecting: false,
                });
                vec![Effect::ArmLongPress]
            }
            Kind::Move => {
                let Some(t) = &mut self.touch else {
                    return Vec::new();
                };
                if t.selecting {
                    return vec![Effect::SelectExtend(e.row, e.col)];
                }
                let mut out = Vec::new();
                if !t.dragging && (e.y - t.start_y).abs() > TOUCH_SLOP {
                    t.dragging = true;
                    out.push(Effect::CancelLongPress);
                }
                if t.dragging && cell_h > 0.0 {
                    // Finger down reveals older lines: positive, like the wheel.
                    let rows = (e.y - t.last_y) / cell_h;
                    if rows.abs() >= 1.0 {
                        let whole = rows.trunc();
                        t.last_y += whole * cell_h;
                        out.push(Effect::Scroll(whole));
                    }
                }
                out
            }
            Kind::Up => {
                let Some(t) = self.touch.take() else {
                    return Vec::new();
                };
                let mut out = vec![Effect::CancelLongPress];
                if !t.dragging && !t.selecting {
                    if reporting {
                        let left = MouseButton::Left;
                        out.push(Effect::Mouse(
                            MouseAction::Press(left),
                            t.row,
                            t.col,
                            e.mods,
                        ));
                        out.push(Effect::Mouse(
                            MouseAction::Release(left),
                            t.row,
                            t.col,
                            e.mods,
                        ));
                    } else {
                        out.push(Effect::SelectClear);
                    }
                }
                out
            }
            Kind::DoubleClick => Vec::new(),
            Kind::Cancel => {
                self.touch = None;
                vec![Effect::CancelLongPress]
            }
        }
    }

    /// The long-press timer fired: select the word under the finger.
    pub fn long_press(&mut self) -> Vec<Effect> {
        match &mut self.touch {
            Some(t) if !t.dragging && !t.selecting => {
                t.selecting = true;
                vec![Effect::SelectStart(t.row, t.col, SelectionKind::Word)]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: Kind, button: Option<MouseButton>, row: usize, col: usize) -> PointerEvent {
        PointerEvent {
            kind,
            button,
            row,
            col,
            #[allow(clippy::cast_precision_loss)]
            y: row as f32 * 20.0,
            mods: Modifiers::default(),
            touch: false,
        }
    }

    fn finger(kind: Kind, row: usize, col: usize, y: f32) -> PointerEvent {
        PointerEvent {
            touch: true,
            y,
            ..ev(kind, None, row, col)
        }
    }

    const L: Option<MouseButton> = Some(MouseButton::Left);
    const M: Modifiers = Modifiers {
        shift: false,
        alt: false,
        ctrl: false,
        meta: false,
    };

    #[test]
    fn dragging_selects_when_the_program_has_no_mouse_mode() {
        let mut g = Gestures::default();
        assert_eq!(
            g.event(ev(Kind::Down, L, 1, 2), false, 20.0),
            [Effect::SelectClear]
        );
        assert_eq!(
            g.event(ev(Kind::Move, None, 1, 5), false, 20.0),
            [
                Effect::SelectStart(1, 2, SelectionKind::Simple),
                Effect::SelectExtend(1, 5)
            ]
        );
        assert_eq!(
            g.event(ev(Kind::Move, None, 2, 0), false, 20.0),
            [Effect::SelectExtend(2, 0)]
        );
        assert_eq!(g.event(ev(Kind::Move, None, 2, 0), false, 20.0), []);
        assert_eq!(g.event(ev(Kind::Up, L, 2, 0), false, 20.0), []);
        // Hover after release does nothing.
        assert_eq!(g.event(ev(Kind::Move, None, 3, 0), false, 20.0), []);
        assert_eq!(
            g.event(ev(Kind::DoubleClick, L, 3, 4), false, 20.0),
            [Effect::SelectStart(3, 4, SelectionKind::Word)]
        );
    }

    #[test]
    fn reports_go_to_the_program_when_it_asks() {
        let mut g = Gestures::default();
        let left = MouseButton::Left;
        assert_eq!(
            g.event(ev(Kind::Down, L, 1, 2), true, 20.0),
            [Effect::Mouse(MouseAction::Press(left), 1, 2, M)]
        );
        assert_eq!(
            g.event(ev(Kind::Move, None, 1, 3), true, 20.0),
            [Effect::Mouse(MouseAction::Move(Some(left)), 1, 3, M)]
        );
        // Reporting stops mid-drag (the user pressed Shift): the release
        // still reaches the program.
        assert_eq!(
            g.event(ev(Kind::Up, L, 1, 3), false, 20.0),
            [Effect::Mouse(MouseAction::Release(left), 1, 3, M)]
        );
        // Hover: a motion report with no button (the encoder drops it
        // unless the program asked for all motion).
        assert_eq!(
            g.event(ev(Kind::Move, None, 4, 4), true, 20.0),
            [Effect::Mouse(MouseAction::Move(None), 4, 4, M)]
        );
        assert_eq!(g.event(ev(Kind::DoubleClick, L, 4, 4), true, 20.0), []);
        let right = Some(MouseButton::Right);
        assert_eq!(
            g.event(ev(Kind::Down, right, 0, 0), true, 20.0),
            [Effect::Mouse(
                MouseAction::Press(MouseButton::Right),
                0,
                0,
                M
            )]
        );
    }

    #[test]
    fn a_touch_drag_scrolls_by_whole_rows() {
        let mut g = Gestures::default();
        assert_eq!(
            g.event(finger(Kind::Down, 5, 1, 100.0), false, 20.0),
            [Effect::ArmLongPress]
        );
        // Within the slop: nothing yet.
        assert_eq!(g.event(finger(Kind::Move, 5, 1, 105.0), false, 20.0), []);
        assert_eq!(
            g.event(finger(Kind::Move, 6, 1, 130.0), false, 20.0),
            [Effect::CancelLongPress, Effect::Scroll(1.0)]
        );
        // The remainder carries over: 10 px left from before + 50 = 3 rows.
        assert_eq!(
            g.event(finger(Kind::Move, 8, 1, 175.0), false, 20.0),
            [Effect::Scroll(2.0)]
        );
        assert_eq!(
            g.event(finger(Kind::Move, 1, 1, 40.0), false, 20.0),
            [Effect::Scroll(-6.0)]
        );
        assert_eq!(g.long_press(), [], "a drag is not a long press");
        assert_eq!(
            g.event(finger(Kind::Up, 1, 1, 40.0), false, 20.0),
            [Effect::CancelLongPress]
        );
    }

    #[test]
    fn a_long_press_selects_a_word_and_dragging_extends_it() {
        let mut g = Gestures::default();
        g.event(finger(Kind::Down, 2, 3, 50.0), false, 20.0);
        assert_eq!(
            g.long_press(),
            [Effect::SelectStart(2, 3, SelectionKind::Word)]
        );
        assert_eq!(g.long_press(), [], "once");
        assert_eq!(
            g.event(finger(Kind::Move, 4, 9, 90.0), false, 20.0),
            [Effect::SelectExtend(4, 9)]
        );
        assert_eq!(
            g.event(finger(Kind::Up, 4, 9, 90.0), false, 20.0),
            [Effect::CancelLongPress]
        );
    }

    #[test]
    fn a_tap_clears_or_clicks() {
        let mut g = Gestures::default();
        g.event(finger(Kind::Down, 2, 3, 50.0), false, 20.0);
        assert_eq!(
            g.event(finger(Kind::Up, 2, 3, 52.0), false, 20.0),
            [Effect::CancelLongPress, Effect::SelectClear]
        );
        let left = MouseButton::Left;
        g.event(finger(Kind::Down, 2, 3, 50.0), true, 20.0);
        assert_eq!(
            g.event(finger(Kind::Up, 2, 3, 50.0), true, 20.0),
            [
                Effect::CancelLongPress,
                Effect::Mouse(MouseAction::Press(left), 2, 3, M),
                Effect::Mouse(MouseAction::Release(left), 2, 3, M),
            ]
        );
    }

    #[test]
    fn cancel_forgets_the_gesture() {
        let mut g = Gestures::default();
        g.event(finger(Kind::Down, 2, 3, 50.0), false, 20.0);
        assert_eq!(
            g.event(finger(Kind::Cancel, 0, 0, 0.0), false, 20.0),
            [Effect::CancelLongPress]
        );
        assert_eq!(g.long_press(), []);
        g.event(ev(Kind::Down, L, 1, 1), false, 20.0);
        g.event(ev(Kind::Cancel, None, 0, 0), false, 20.0);
        assert_eq!(g.event(ev(Kind::Move, None, 2, 2), false, 20.0), []);
    }
}
