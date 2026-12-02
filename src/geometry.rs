//! Where the bar goes, and how far Chrome has to move to leave room for it.

use windows::Win32::Foundation::RECT;

/// Width of the bar, in 96-dpi pixels.
pub const BAR_WIDTH: i32 = 60;
/// How far the bar reaches in under Chrome, so that the gaps left by Chrome's
/// rounded corners show the bar rather than the desktop.
const UNDERLAP: i32 = 12;
/// Chrome refuses to be narrower than this.
const MIN_CHROME: i32 = 500;

const BUTTON: i32 = 40;
const FIRST_BUTTON: i32 = 14;
const BUTTON_STEP: i32 = 54;

pub fn scale(v: i32, dpi: u32) -> i32 {
    (v * dpi as i32 + 48) / 96
}

/// `frame` is what can be seen of Chrome, without its invisible resize border.
pub fn bar_rect(frame: RECT, work: RECT, zoomed: bool, dpi: u32) -> RECT {
    let width = scale(BAR_WIDTH, dpi);
    if zoomed {
        return RECT {
            right: work.left + width,
            ..work
        };
    }
    RECT {
        left: frame.left - width,
        right: frame.left + scale(UNDERLAP, dpi),
        ..frame
    }
}

/// The window rectangle Chrome should have for the bar to fit on the screen,
/// or `None` when it already does. `border` is the overhang on its left side.
pub fn make_room(window: RECT, border: i32, work: RECT, zoomed: bool, dpi: u32) -> Option<RECT> {
    let left = work.left + scale(BAR_WIDTH, dpi) - border;
    if window.left == left || (!zoomed && window.left > left) {
        return None;
    }
    let mut room = RECT { left, ..window };
    if !zoomed {
        room.right = room.right.max(left + scale(MIN_CHROME, dpi));
    }
    Some(room)
}

/// Whether a window is small enough beside its account's main one to be a
/// popup rather than a second browser window.
pub fn looks_like_popup(window: RECT, main: RECT) -> bool {
    let area = |r: RECT| i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
    area(window) * 2 < area(main)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Account(usize),
    Add,
    Settings,
}

/// The buttons of a bar: the accounts from the top with "add" after them, and
/// the settings at the bottom.
#[derive(Clone, Copy)]
pub struct Buttons {
    pub count: usize,
    pub height: i32,
    pub dpi: u32,
}

impl Buttons {
    /// The button's square, relative to the bar.
    pub fn rect(&self, button: Button) -> RECT {
        let size = scale(BUTTON, self.dpi);
        let nth = |i: usize| scale(FIRST_BUTTON + BUTTON_STEP * i as i32, self.dpi);
        let left = scale((BAR_WIDTH - BUTTON) / 2, self.dpi);
        let top = match button {
            Button::Account(i) => nth(i),
            Button::Add => nth(self.count),
            Button::Settings => self.height - scale(FIRST_BUTTON, self.dpi) - size,
        };
        RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        }
    }

    /// Those there is room for. The settings keep their place when the bar is
    /// too short for everything.
    pub fn shown(self) -> impl Iterator<Item = Button> {
        let limit = self.rect(Button::Settings).top;
        (0..self.count)
            .map(Button::Account)
            .chain([Button::Add])
            .filter(move |b| self.rect(*b).bottom <= limit)
            .chain([Button::Settings])
    }

    pub fn at(self, x: i32, y: i32) -> Option<Button> {
        self.shown().find(|b| {
            let r = self.rect(*b);
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: RECT = rect(0, 0, 1920, 1040);

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn the_bar_sits_against_the_left_edge_of_chrome() {
        let r = bar_rect(rect(300, 100, 900, 800), WORK, false, 96);
        assert_eq!(r, rect(240, 100, 312, 800));
    }

    #[test]
    fn a_window_with_room_is_left_alone() {
        assert_eq!(make_room(rect(200, 0, 900, 800), 8, WORK, false, 96), None);
    }

    #[test]
    fn a_snapped_window_gives_up_its_left_strip_only() {
        let r = make_room(rect(-8, 0, 968, 1048), 8, WORK, false, 96).unwrap();
        assert_eq!(r, rect(52, 0, 968, 1048));
        assert_eq!(make_room(r, 8, WORK, false, 96), None);
    }

    #[test]
    fn a_maximized_window_settles_after_one_move() {
        let r = make_room(rect(-8, -8, 1928, 1048), 8, WORK, true, 96).unwrap();
        assert_eq!(r, rect(52, -8, 1928, 1048));
        assert_eq!(make_room(r, 8, WORK, true, 96), None);
    }

    #[test]
    fn a_window_hanging_off_the_left_is_not_squeezed_to_nothing() {
        let r = make_room(rect(-700, 0, 100, 800), 8, WORK, false, 96).unwrap();
        assert_eq!((r.left, r.right), (52, 552));
    }

    #[test]
    fn a_second_monitor_has_its_own_left_edge() {
        let work = rect(-1920, 0, 0, 1040);
        assert_eq!(
            make_room(rect(-1800, 0, -900, 800), 8, work, false, 96),
            None
        );
        assert!(make_room(rect(-1920, 0, -900, 800), 8, work, false, 96).is_some());
    }

    #[test]
    fn a_sign_in_popup_is_not_taken_for_a_browser_window() {
        let main = rect(0, 0, 1500, 1100);
        assert!(looks_like_popup(rect(0, 0, 518, 682), main));
        assert!(!looks_like_popup(rect(50, 50, 1400, 1000), main));
    }

    #[test]
    fn clicks_find_their_button_at_any_scale() {
        for dpi in [96, 120, 144, 192] {
            let buttons = Buttons {
                count: 4,
                height: scale(600, dpi),
                dpi,
            };
            for b in [Button::Account(2), Button::Add, Button::Settings] {
                let r = buttons.rect(b);
                assert_eq!(buttons.at(r.left, r.top), Some(b));
                assert_eq!(buttons.at(r.left, r.bottom), None);
            }
        }
    }

    #[test]
    fn a_short_bar_keeps_its_settings_and_overlaps_nothing() {
        let buttons = Buttons {
            count: 4,
            height: 250,
            dpi: 96,
        };
        let shown: Vec<_> = buttons.shown().collect();
        let first = (0..3).map(Button::Account);
        assert_eq!(shown, first.chain([Button::Settings]).collect::<Vec<_>>());
    }
}
