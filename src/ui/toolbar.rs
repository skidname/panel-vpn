use super::*;
use crate::chrome::{self, Icon};
use std::mem::{size_of, zeroed};
use windows_sys::core::PCWSTR;

const ITEMS: [(Act, PCWSTR); 6] = [
    (Act::Compact, w!("Изменить размер окна")),
    (Act::Console, w!("Консоль  Ctrl+L")),
    (Act::Theme, w!("Сменить тему")),
    (Act::Settings, w!("Настройки  Ctrl+,")),
    (Act::Min, w!("Свернуть")),
    (Act::Close, w!("Закрыть окно")),
];

const CAPTION: f32 = 27.;
const TAB_TOP: f32 = CAPTION + 1. + 8.;
const SEPARATE: f32 = 0.55;

impl App {
    // First open space for the system buttons, then bring the rows together.
    fn merged(&self) -> f32 {
        ((self.expansion() - SEPARATE) / (1. - SEPARATE)).clamp(0., 1.)
    }
    pub(super) fn tab_row(&self) -> (f32, f32) {
        let t = self.merged();
        let top = TAB_TOP + (11. - TAB_TOP) * t;
        let bottom = 69. - 14. * t;
        (top, bottom - top)
    }
    pub(super) fn tool_rect(&self, i: usize) -> Rect {
        let w = self.size().0;
        if i >= 4 {
            let mut r = chrome::caption_rect(w, i == 5);
            r.3 = CAPTION + (55. - CAPTION) * self.merged();
            return r;
        }
        let t = (self.expansion() / SEPARATE).min(1.);
        let width = 33. + 7. * t;
        let (y, h) = self.tab_row();
        Rect(w - 144. - 114. * t + width * i as f32, y, width, h)
    }

    // Keep the system buttons clickable up to the window edge while their
    // glyphs settle on the same axis as the four application controls.
    fn icon_center_y(&self, i: usize) -> f32 {
        let (top, height) = self.tab_row();
        let row = top + height * 0.5;
        if i < 4 {
            return row;
        }
        let caption = self.tool_rect(i).3 * 0.5;
        caption + (row - caption) * self.merged()
    }

    pub unsafe fn update_tooltips(&mut self) {
        let init = self.tips.is_null();
        if init {
            self.tips = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                TOOLTIPS_CLASSW,
                null(),
                WS_POPUP | TTS_NOPREFIX,
                0,
                0,
                0,
                0,
                self.hwnd,
                null_mut(),
                null_mut(),
                null(),
            );
            if self.tips.is_null() {
                return;
            }
        }
        let px = |v: f32| (v * self.scale).round() as i32;
        for (i, (_, hint)) in ITEMS.into_iter().enumerate() {
            let Rect(x, y, w, h) = self.tool_rect(i);
            let info = TTTOOLINFOW {
                cbSize: size_of::<TTTOOLINFOW>() as u32,
                hwnd: self.hwnd,
                uId: i + 1,
                uFlags: TTF_SUBCLASS,
                rect: RECT {
                    left: px(x),
                    top: px(y),
                    right: px(x + w),
                    bottom: px(y + h),
                },
                lpszText: hint.cast_mut(),
                ..zeroed()
            };
            SendMessageW(
                self.tips,
                if init { TTM_ADDTOOLW } else { TTM_NEWTOOLRECTW },
                0,
                &info as *const _ as isize,
            );
        }
    }

    pub fn header(&mut self, c: &Canvas, register: bool) {
        self.tabs(c, register);
        let line = (1. - self.expansion() / SEPARATE).max(0.);
        if line > 0. {
            let scale = c.scale();
            let top = ((CAPTION * scale).round() - 0.5) / scale;
            c.rounded(
                Rect(-1., top, self.size().0 + 2., 1. / scale),
                0.,
                crate::paint::fade(c.line, (line * 112.) as u32),
            );
        }
        let merged = self.merged();
        if merged > 0. {
            let settings = self.tool_rect(3);
            let center = (settings.0 + settings.2 + self.tool_rect(4).0) * 0.5;
            let scale = c.scale();
            let width = (2. * scale).round();
            let height = (12. * scale).round();
            let start = |mid: f32, size: f32| ((mid * scale - size * 0.5).round() - 0.5) / scale;
            c.rounded(
                Rect(
                    start(center, width),
                    start(self.icon_center_y(3), height),
                    width / scale,
                    height / scale,
                ),
                width * 0.5 / scale,
                crate::paint::fade(c.line, (merged * 180.) as u32),
            );
        }
        for (i, (a, _)) in ITEMS.into_iter().enumerate() {
            let r = self.tool_rect(i);
            let cy = self.icon_center_y(i);
            let hot = if a == Act::Settings && matches!(self.page, 4 | TRANSFER)
                || self.press == Some(a)
            {
                1.
            } else {
                self.heat(a)
            };
            match a {
                Act::Min | Act::Close => chrome::caption_button(c, r, cy, a == Act::Close, hot),
                _ => {
                    let icon = match a {
                        Act::Compact if self.small => Icon::Expand,
                        Act::Compact => Icon::Shrink,
                        Act::Theme if self.dark => Icon::Sun,
                        Act::Theme => Icon::Moon,
                        Act::Console => Icon::Terminal,
                        Act::Settings => Icon::Settings,
                        _ => unreachable!(),
                    };
                    chrome::icon(c, icon, r.0 + r.2 * 0.5, cy, mix(c.muted, c.ink, hot));
                }
            }
            if register {
                self.hits.push((r, a));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_and_cards_keep_clearance_during_resize() {
        let mut a = App::new();
        for w in 432..=1000 {
            let t = (w - 432) as f32 / 568.;
            a.viewport = Some((w as f32, 602. + 46. * t));
            let tabs = a.tab_rect(ZAPRET);
            let first = a.tool_rect(0);
            let last = a.tool_rect(3);
            let minimize = a.tool_rect(4);
            assert!(tabs.0 + tabs.2 + 8. <= first.0);
            assert!(last.0 + last.2 <= minimize.0 || last.1 >= minimize.1 + minimize.3);
            if w == 432 {
                assert!(tabs.1 - (minimize.1 + minimize.3) >= 8.);
            }
            for i in 0..12 {
                let b = a.server_card(i);
                assert!(b.0 >= 0. && b.0 + b.2 <= w as f32);
                for j in 0..i {
                    let p = a.server_card(j);
                    assert!(
                        p.0 + p.2 <= b.0 || b.0 + b.2 <= p.0 || p.1 + p.3 <= b.1,
                        "cards {i} and {j} at {w}"
                    );
                }
            }
        }
    }

    #[test]
    fn tabs_and_tools_do_not_overlap_at_either_window_size() {
        let mut a = App::new();
        for mini in [false, true] {
            a.small = mini;
            a.hits.clear();
            for id in [0, 1, 2, ZAPRET] {
                a.hits.push((a.tab_rect(id), Act::Tab(id)));
            }
            for (i, (act, _)) in ITEMS.into_iter().enumerate() {
                let r = a.tool_rect(i);
                assert!(r.0 >= 0. && r.0 + r.2 <= a.size().0);
                for (other, _) in &a.hits {
                    assert!(
                        r.0 >= other.0 + other.2
                            || r.0 + r.2 <= other.0
                            || r.1 >= other.1 + other.3
                            || r.1 + r.3 <= other.1
                    );
                }
                a.hits.push((r, act));
            }
            for (r, act) in &a.hits {
                assert_eq!(a.hit(r.0 + r.2 / 2., r.1 + r.3 / 2.), Some(*act));
            }
            let w = a.size().0;
            assert_eq!(a.hit(w - 1., 1.), Some(Act::Close));
            assert_eq!(a.hit(w - 41., 1.), Some(Act::Min));
            assert_eq!(a.hit(w / 2., 9.), None);
            assert_eq!(a.tool_rect(3).1, a.tab_rect(0).1);
            if mini {
                assert!(a.icon_center_y(4) < a.icon_center_y(3));
            } else {
                assert!((1..6).all(|i| a.icon_center_y(i) == a.icon_center_y(0)));
            }
        }
    }
}
