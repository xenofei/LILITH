//! Where the picture window opens (APP-112; Appendix J "Large pictures", "App state"):
//! `picture_window` in the shared panels' `browser.json`, `{"x", "y", "width", "height", "screen",
//! "maximized"}`, is where it was last. `x` to `height` are its client area while it is neither
//! maximised nor minimised, in Qt's device-independent pixels, and `screen` the name of the screen
//! it was on.
//!
//! It opens there again, moved and shrunk into view as the shell's own windows are
//! ([`clamp_client_to`]): on the primary screen when its own is gone. With none kept it opens in the
//! middle of the screen that the panel is on, its frame over three quarters of the free width and
//! height.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::layout_file::{Margins, Rect, Screen, clamp_client_to};

/// The smallest the window's client area gets, as its QML says too.
pub const MIN_CLIENT: (i32, i32) = (320, 240);

/// Where the picture window was last.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PictureWindow {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub screen: String,
    pub maximized: bool,
}

impl PictureWindow {
    /// What `value` holds; `None` when it isn't the shape, or names no size.
    pub fn read(value: &Value) -> Option<PictureWindow> {
        PictureWindow::deserialize(value)
            .ok()
            .filter(|w| w.width > 0 && w.height > 0)
    }
}

/// The client area the window opens at: where it was (`kept`), else on the screen named `here`, in
/// view on one of `screens` (the primary first) with the frame `margins` around it.
pub fn place(
    kept: Option<&PictureWindow>,
    here: &str,
    screens: &[Screen],
    margins: Margins,
) -> Rect {
    if let Some(w) = kept {
        let client = Rect {
            x: w.x,
            y: w.y,
            w: w.width,
            h: w.height,
        };
        return clamp_client_to(client, margins, &w.screen, screens, MIN_CLIENT);
    }
    let free = screens
        .iter()
        .find(|s| s.name == here)
        .or_else(|| screens.first())
        .map_or(
            Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            |s| s.available,
        );
    let (w, h) = (free.w / 4 * 3, free.h / 4 * 3);
    let client = Rect {
        x: free.x + (free.w - w) / 2 + margins.left,
        y: free.y + (free.h - h) / 2 + margins.top,
        w: w - margins.left - margins.right,
        h: h - margins.top - margins.bottom,
    };
    clamp_client_to(client, margins, here, screens, MIN_CLIENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FRAME: Margins = Margins {
        left: 8,
        top: 31,
        right: 8,
        bottom: 8,
    };

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    /// A laptop's screen at 150 %, and a larger one at 100 % to its right.
    fn two() -> Vec<Screen> {
        vec![
            Screen {
                name: "laptop".into(),
                available: rect(0, 0, 1280, 760),
                scale: 1.5,
            },
            Screen {
                name: "desk".into(),
                available: rect(1920, 0, 2560, 1400),
                scale: 1.0,
            },
        ]
    }

    fn kept(x: i32, y: i32, width: i32, height: i32, screen: &str) -> PictureWindow {
        PictureWindow {
            x,
            y,
            width,
            height,
            screen: screen.into(),
            maximized: false,
        }
    }

    #[test] // spec: APP-112
    fn with_none_kept_it_opens_in_the_middle_of_the_panels_screen() {
        let r = place(None, "desk", &two(), FRAME);
        // The frame: 1920 x 1050, in the middle of 2560 x 1400 from 1920 on.
        assert_eq!(
            r,
            rect(1920 + 320 + 8, 175 + 31, 1920 - 16, 1050 - 39),
            "the screen that the panel is on"
        );
        let r = place(None, "gone", &two(), Margins::default());
        assert_eq!(r, rect(160, 95, 960, 570), "else the primary one");
    }

    #[test] // spec: APP-112, APP-003
    fn it_opens_where_it_was_moved_into_view() {
        let was = kept(2100, 100, 1500, 1000, "desk");
        assert_eq!(
            place(Some(&was), "laptop", &two(), FRAME),
            rect(2100, 100, 1500, 1000),
            "as it was, whatever screen the panel is on"
        );
        // Its screen is gone: in the middle of the one left, shrunk to it, the title bar too.
        let r = place(Some(&was), "laptop", &two()[..1], FRAME);
        assert_eq!(r, rect(8, 31, 1280 - 16, 760 - 39));
        // The screen is there and smaller now: moved only as far as needed.
        let off = kept(4300, 1300, 600, 400, "desk");
        assert_eq!(
            place(Some(&off), "desk", &two(), FRAME),
            rect(4480 - 600 - 8, 1400 - 400 - 8, 600, 400)
        );
    }

    /// Its own smallest size, not the main window's.
    #[test] // spec: APP-112
    fn a_small_window_stays_small() {
        let small = kept(100, 100, 330, 250, "laptop");
        assert_eq!(
            place(Some(&small), "", &two(), FRAME),
            rect(100, 100, 330, 250)
        );
        let tiny = kept(100, 100, 1, 1, "laptop");
        let r = place(Some(&tiny), "", &two(), FRAME);
        assert_eq!((r.w, r.h), MIN_CLIENT);
    }

    #[test] // spec: APP-112
    fn what_isnt_a_place_counts_as_none() {
        let good = json!({"x": -5, "y": 0, "width": 800, "height": 600, "screen": "desk", "maximized": true});
        let read = PictureWindow::read(&good).unwrap();
        assert_eq!(
            (read.x, read.width, read.maximized),
            (-5, 800, true),
            "{read:?}"
        );
        assert_eq!(serde_json::to_value(&read).unwrap(), good);
        for (key, bad) in [
            ("width", json!(0)),
            ("height", json!(-600)),
            ("x", json!("5")),
            ("y", json!(5_000_000_000_i64)),
            ("screen", json!(null)),
            ("maximized", json!("yes")),
        ] {
            let mut value = good.clone();
            value[key] = bad;
            assert_eq!(PictureWindow::read(&value), None, "{key}");
        }
        assert_eq!(PictureWindow::read(&json!([1, 2])), None);
    }
}
