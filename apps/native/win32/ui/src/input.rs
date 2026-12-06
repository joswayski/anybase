//! Input events a backend feeds the toolkit, in DIPs.

use crate::geom::{Pos2, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Space,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    PageUp,
    PageDown,
    A,
    C,
    N,
    R,
    S,
    T,
    V,
    W,
    X,
    Y,
    Z,
    F5,
    F10,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: false,
    };
    /// Ctrl on Windows: the platform's command modifier.
    pub const COMMAND: Modifiers = Modifiers {
        shift: false,
        ctrl: true,
        alt: false,
    };
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        ctrl: false,
        alt: false,
    };

    pub fn command(&self) -> bool {
        self.ctrl
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Primary,
    Secondary,
    Middle,
}

/// A request from an assistive technology (UI Automation).
#[derive(Clone, Debug, PartialEq)]
pub enum A11yAction {
    Invoke(u64),
    Focus(u64),
    SetValue(u64, String),
    Toggle(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    PointerMoved(Pos2),
    PointerButton {
        pos: Pos2,
        button: Button,
        pressed: bool,
        /// The second press of a double click.
        double: bool,
    },
    PointerGone,
    /// Mouse capture was lost while a button was held.
    CaptureLost,
    /// Scroll distance in DIPs; positive y scrolls content down (wheel up).
    Wheel(Vec2),
    Key {
        key: Key,
        pressed: bool,
        modifiers: Modifiers,
    },
    Text(String),
    /// The window lost keyboard focus.
    FocusLost,
    /// The window has keyboard focus again.
    FocusGained,
    /// The person asked to close the window.
    CloseRequested,
    A11y(A11yAction),
}

#[derive(Clone, Debug, Default)]
pub struct RawInput {
    pub events: Vec<Event>,
    /// The content area in DIPs.
    pub screen: Vec2,
    /// Seconds since the app started.
    pub time: f64,
    pub modifiers: Modifiers,
}

/// Drains one frame's worth of queued input events without coalescing multiple
/// pointer button presses or releases into the same frame. If a rapid double
/// click (`Down, Up, DblClk, Up`) or release-then-press (`Up, Down`) arrives
/// while a frame is presenting, the second interaction stays queued for the
/// very next frame instead of being dropped.
pub fn take_frame_events(queue: &mut Vec<Event>) -> Vec<Event> {
    let mut saw_press = false;
    let mut saw_release = false;
    let mut split = queue.len();
    for (i, event) in queue.iter().enumerate() {
        if let Event::PointerButton { pressed, .. } = event {
            if *pressed {
                if saw_press || saw_release {
                    split = i;
                    break;
                }
                saw_press = true;
            } else {
                if saw_release {
                    split = i;
                    break;
                }
                saw_release = true;
            }
        }
    }
    if split == queue.len() {
        std::mem::take(queue)
    } else {
        queue.drain(..split).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::pos2;

    fn btn(pressed: bool, double: bool) -> Event {
        Event::PointerButton {
            pos: pos2(10.0, 10.0),
            button: Button::Primary,
            pressed,
            double,
        }
    }

    #[test]
    fn keeps_single_click_pair_in_one_frame() {
        let mut q = vec![
            Event::PointerMoved(pos2(10.0, 10.0)),
            btn(true, false),
            btn(false, false),
        ];
        let batch = take_frame_events(&mut q);
        assert_eq!(batch.len(), 3);
        assert!(q.is_empty());
    }

    #[test]
    fn splits_rapid_double_click_across_two_frames() {
        let mut q = vec![
            btn(true, false),
            btn(false, false),
            btn(true, true),
            btn(false, false),
        ];
        let first = take_frame_events(&mut q);
        assert_eq!(first, vec![btn(true, false), btn(false, false)]);
        let second = take_frame_events(&mut q);
        assert_eq!(second, vec![btn(true, true), btn(false, false)]);
        assert!(q.is_empty());
    }

    #[test]
    fn splits_release_followed_by_next_press() {
        let mut q = vec![btn(false, false), btn(true, false)];
        let first = take_frame_events(&mut q);
        assert_eq!(first, vec![btn(false, false)]);
        let second = take_frame_events(&mut q);
        assert_eq!(second, vec![btn(true, false)]);
        assert!(q.is_empty());
    }
}
