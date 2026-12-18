//! The main window and console share the same caption and toolbar geometry.
use crate::paint::{mix, Canvas, Rect};

pub const TOOL_Y: f32 = 48.;
const CAPTION_HEIGHT: f32 = 26.;
pub const COLUMN: f32 = 40.;
const MIN_PX: usize = 6;
const MAX_PX: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Close,
    Minimize,
    Expand,
    Shrink,
    Terminal,
    Moon,
    Sun,
    Settings,
    Routes,
    Pause,
    Resume,
    Clear,
    Ping,
    Refresh,
    Import,
    Tray,
    Admin,
    Updates,
    Motion,
    Version,
    History,
    Globe,
    Chat,
    Apps,
    Folder,
    Selected,
}

pub fn caption_rect(width: f32, close: bool) -> Rect {
    Rect(
        width - COLUMN * if close { 1. } else { 2. },
        0.,
        COLUMN,
        CAPTION_HEIGHT,
    )
}

pub fn caption_divider(c: &Canvas, width: f32) {
    // Center one hairline in the gap between the two rows. GDI+ samples at pixel centers.
    let scale = c.scale();
    let edge = |dp: f32| ((dp * scale).round() - 0.5) / scale;
    let top = edge((CAPTION_HEIGHT + TOOL_Y - 17.) / 2.);
    c.rounded(
        Rect(-1., top, width + 2., 1. / scale),
        0.,
        crate::paint::fade(c.line, 112),
    );
}

pub fn caption_button(c: &Canvas, r: Rect, center_y: f32, close: bool, hot: f32) {
    if hot > 0. {
        c.rounded(r, 0., mix(c.bg, c.hi, hot));
    }
    icon(
        c,
        if close { Icon::Close } else { Icon::Minimize },
        r.0 + r.2 * 0.5,
        center_y,
        mix(c.muted, c.ink, hot),
    );
}

// Store the caption and toolbar masks at native pixel sizes so
// fractional monitor scaling never stretches a pre-colored toolbar bitmap.
const fn pixels_before(size: usize) -> usize {
    (size - 1) * size * (2 * size - 1) / 6
}
const STRIDE: usize = pixels_before(MAX_PX + 1) - pixels_before(MIN_PX);
const MASKS: &[u8; STRIDE * (Icon::Selected as usize + 1)] =
    include_bytes!("../assets/controls.bin");

fn mask(kind: Icon, scale: f32) -> (usize, &'static [u8]) {
    let dp = if matches!(kind, Icon::Close | Icon::Minimize) {
        12.
    } else {
        16.
    };
    let side = (dp * scale).round().clamp(MIN_PX as f32, MAX_PX as f32) as usize;
    let start = (kind as usize) * STRIDE + pixels_before(side) - pixels_before(MIN_PX);
    (side, &MASKS[start..start + side * side])
}
pub fn icon(c: &Canvas, kind: Icon, x: f32, y: f32, color: u32) {
    let (side, alpha) = mask(kind, c.scale());
    let origin = |pos: f32| (pos * c.scale() - side as f32 * 0.5).round() as i32;
    c.mask(alpha, side as i32, side as i32, origin(x), origin(y), color);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caption_and_toolbar_glyphs_keep_their_visual_width() {
        use Icon::*;
        for kind in [
            Close, Minimize, Expand, Shrink, Terminal, Moon, Sun, Settings, Routes, Pause, Resume,
            Clear, Ping, Refresh, Import, Tray, Admin, Updates, Motion, Version, History,
        ] {
            let width = if matches!(kind, Close | Minimize) {
                8.
            } else {
                13.
            };
            for scale in [1., 1.25, 1.5, 2.] {
                let (side, pixels) = mask(kind, scale);
                let xs = pixels
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| **a >= 80)
                    .map(|(i, _)| i % side);
                let actual = xs.clone().max().unwrap() - xs.min().unwrap() + 1;
                assert!(
                    (actual as f32 - width * scale).abs() <= 1.5,
                    "{kind:?} at {scale}x is {actual}px"
                );
            }
        }
    }
}
