use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Servers,
    Mode,
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub width: f32,
    pub height: f32,
    pub turn: f32,
    content: f32,
}

fn smooth(t: f32) -> f32 {
    let v = t.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
fn out(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}
fn tween(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Frame {
    fn at(time: f32, opening: bool, start: [f32; 4]) -> Self {
        if opening {
            // The lip passes its final height at ~229 ms, then settles with a small spring.
            let t = ((time - 0.055) / 0.31).clamp(0., 1.) - 1.;
            let height = tween(start[1], 1., 1. + 1.78 * t * t * t + 0.78 * t * t);
            Self {
                width: tween(start[0], 1., out(time / 0.165)),
                height,
                turn: tween(start[2], 1., smooth(time / 0.23)),
                content: if height >= 1. {
                    (time - 0.24).clamp(0., 0.19)
                } else {
                    0.
                },
            }
        } else {
            // Hide only the content that has actually appeared before collapsing.
            let delay = if start[3] > 0. { 0.095 } else { 0. };
            Self {
                width: start[0] * (1. - smooth((time - 0.15) / 0.155)),
                height: start[1] * (1. - out((time - delay) / 0.19)),
                turn: start[2] * (1. - smooth(time / 0.19)),
                content: start[3] * (1. - smooth(time / 0.095)),
            }
        }
    }

    pub fn shape(self, button: Rect, panel: Rect) -> Rect {
        Rect(
            tween(button.0, panel.0, self.width),
            button.1,
            tween(button.2, panel.2, self.width),
            tween(button.3, panel.1 + panel.3 - button.1, self.height),
        )
    }

    pub fn shell(self, c: &Canvas, r: Rect, band: Option<crate::paint::MenuBand>) {
        let radius = tween(19., 16., self.width);
        if let Some(band) = band {
            c.menu_band(r, radius, band);
            return;
        }
        c.rounded(r.shrink(-1.), radius + 1., mix(c.card, c.line, self.width));
        c.rounded(r, radius, c.card);
    }

    pub fn reveal(self, index: usize) -> f32 {
        smooth((self.content - index as f32 * 0.012) / 0.092)
    }
}

struct Highlight {
    from: f32,
    to: f32,
    at: Instant,
    shown: bool,
    alpha: f32,
    height: f32,
}

impl Highlight {
    fn current(&self) -> (f32, f32) {
        let t = self.at.elapsed().as_secs_f32();
        (
            tween(self.from, self.to, smooth(t / 0.115)),
            tween(
                self.alpha,
                if self.shown { 1. } else { 0. },
                smooth(t / 0.11),
            ),
        )
    }
}

pub(super) struct Motion {
    kind: Menu,
    pub(super) since: Instant,
    pace: f32,
    opening: bool,
    accepted: bool,
    start: [f32; 4],
    highlight: Option<Highlight>,
    pub(super) snapshot: Option<(Vec<usize>, usize, String)>,
}

impl Motion {
    fn frame(&self) -> Frame {
        Frame::at(self.elapsed(), self.opening, self.start)
    }

    fn elapsed(&self) -> f32 {
        self.since.elapsed().as_secs_f32() * self.pace
    }

    fn animating(&self, extra: f32) -> bool {
        let time = self.elapsed();
        time < (if self.opening { 0.47 } else { 0.32 }) + extra
            || self.accepted && time < 1.24 + extra
            || self
                .highlight
                .as_ref()
                .is_some_and(|h| h.at.elapsed().as_secs_f32() < 0.18 + extra)
    }
}

impl App {
    fn open_menu(&self) -> Option<Menu> {
        if self.picker {
            Some(Menu::Servers)
        } else if self.choosing {
            Some(Menu::Mode)
        } else {
            None
        }
    }

    pub(super) fn animate_menus(&self) -> bool {
        self.page == 0 && self.motion
    }

    pub(super) fn menu_animating(&self, extra: f32) -> bool {
        self.animate_menus() && self.popup.as_ref().is_some_and(|p| p.animating(extra))
    }

    pub(super) fn menu_frame(&self, kind: Menu) -> Option<Frame> {
        if !self.animate_menus() {
            return None;
        }
        self.popup
            .as_ref()
            .filter(|p| p.kind == kind && (p.opening || p.elapsed() < 0.305))
            .map(Motion::frame)
    }

    pub(super) fn confirmation(&self, kind: Menu) -> f32 {
        if !self.animate_menus() {
            return 0.;
        }
        self.popup
            .as_ref()
            .filter(|p| p.kind == kind && p.accepted)
            .map_or(0., |p| {
                let t = p.since.elapsed().as_secs_f32();
                smooth((t - 0.265) / 0.13) * (1. - smooth((t - 1.08) / 0.15))
            })
    }

    pub(super) fn hover_menu(&mut self, action: Option<Act>) {
        if !self.experimental || !self.animate_menus() || self.open_menu().is_none() {
            return;
        }
        let Some(p) = self.popup.as_mut() else {
            return;
        };
        let target = action
            .filter(|a| {
                matches!(
                    a,
                    Act::Choose(_) | Act::Star(_) | Act::SetMode(_) | Act::AlwaysAdmin
                )
            })
            .and_then(|a| self.hits.iter().rev().find(|(_, id)| *id == a))
            .map(|(r, _)| *r);
        if target.is_some_and(|r| {
            p.highlight
                .as_ref()
                .is_some_and(|h| h.shown && (h.to - r.1 - r.3 * 0.5).abs() < 0.5)
        }) {
            return;
        }
        let height = target.map_or_else(|| p.highlight.as_ref().map_or(0., |h| h.height), |r| r.3);
        let target = target.map(|r| r.1 + r.3 * 0.5);
        let Some((from, alpha)) = p
            .highlight
            .as_ref()
            .map(Highlight::current)
            .or_else(|| target.map(|y| (y, 0.)))
        else {
            return;
        };
        p.highlight = Some(Highlight {
            from: if alpha < 0.01 {
                target.unwrap_or(from)
            } else {
                from
            },
            to: target.unwrap_or(from),
            at: Instant::now(),
            shown: target.is_some(),
            alpha,
            height,
        });
    }

    pub(super) fn menu_band(
        &self,
        frame: Option<Frame>,
        panel: Rect,
    ) -> Option<crate::paint::MenuBand> {
        if !self.experimental || !self.animate_menus() || frame?.reveal(0) < 0.95 {
            return None;
        }
        let h = self.popup.as_ref()?.highlight.as_ref()?;
        let (mid, alpha) = h.current();
        if alpha <= 0.001
            || mid - h.height / 2. < panel.1
            || mid + h.height / 2. > panel.1 + panel.3
        {
            return None;
        }
        // Pull the sides in between adjacent items and ease them back out at rest.
        let travel = if (h.from - h.to).abs() > 1. {
            (std::f32::consts::PI * (h.at.elapsed().as_secs_f32() / 0.115).min(1.)).sin()
        } else {
            0.
        };
        Some(crate::paint::MenuBand {
            mid,
            height: h.height,
            reach: 9. * alpha * (1. - 0.65 * travel),
            alpha,
        })
    }

    pub(super) fn retire_menu(&mut self) {
        if self
            .popup
            .as_ref()
            .is_some_and(|p| !p.opening && !p.animating(0.06))
        {
            self.popup = None;
        }
    }

    pub(super) fn clip_search(&mut self, hide: bool) {
        if self.edit.is_null() || self.edit_clipped == hide {
            return;
        }
        // Native search and import fields are clipped during a page transition.
        unsafe {
            let region = if hide {
                CreateRectRgn(0, 0, 0, 0)
            } else {
                null_mut()
            };
            if SetWindowRgn(self.edit, region, 1) != 0 {
                self.edit_clipped = hide && !region.is_null();
            } else if !region.is_null() {
                DeleteObject(region);
            }
        }
    }

    pub(super) fn picker_edit_shown(&self) -> bool {
        !self.edit.is_null()
            && unsafe { GetWindowLongW(self.edit, GWL_STYLE) as u32 & WS_VISIBLE != 0 }
    }

    pub unsafe fn focus_search(&mut self) {
        if self.edit.is_null() {
            return;
        }
        if self.picker && !self.picker_edit_shown() {
            self.picker_focus = true;
            InvalidateRect(self.hwnd, null(), 0);
        } else {
            SetFocus(self.edit);
        }
    }

    pub fn reveal_edit(&mut self) {
        if self.in_transition() {
            return;
        }
        if self.picker {
            // Use the state of the frame just copied to the screen, never a later clock sample.
            if self.picker_ready && self.picker_focus && !self.edit.is_null() {
                self.picker_focus = false;
                unsafe {
                    ShowWindow(self.edit, SW_SHOW);
                    SetFocus(self.edit);
                    InvalidateRect(self.edit, null(), 0);
                }
            }
        } else if self.edit_clipped {
            self.clip_search(false);
        }
    }

    pub fn action(&mut self, a: Act) {
        let before = self.open_menu();
        let prior = self
            .popup
            .as_ref()
            .and_then(|p| self.menu_frame(p.kind).map(|f| (p.kind, f)));
        let snapshot = if self.animate_menus()
            && self.picker
            && matches!(
                a,
                Act::Choose(_) | Act::Dismiss | Act::ShowServers | Act::MoreServers
            ) {
            Some((self.picker_items(), self.offset, self.query.clone()))
        } else {
            None
        };
        self.dispatch(a);
        let after = self.open_menu();
        if !self.animate_menus() || matches!(a, Act::Compact) {
            self.popup = None;
            if !self.in_transition() {
                self.clip_search(false);
            }
        } else if before != after {
            let kind = after.or(before).unwrap();
            let opening = after.is_some();
            let start = prior
                .filter(|(k, _)| *k == kind)
                .map(|(_, f)| [f.width, f.height, f.turn, f.content])
                .unwrap_or(if opening { [0.; 4] } else { [1., 1., 1., 0.19] });
            self.popup = Some(Motion {
                kind,
                since: Instant::now(),
                pace: if self.experimental { 1. } else { 1.75 },
                opening,
                accepted: self.experimental
                    && !opening
                    && matches!(a, Act::Choose(_) | Act::SetMode(_)),
                start,
                highlight: None,
                snapshot,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn width_leads_opening_and_height_leads_closing() {
        let f = Frame::at(0.055, true, [0.; 4]);
        assert!(f.width > 0.65 && f.height.abs() < 0.001);
        let f = Frame::at(0.15, false, [1., 1., 1., 0.19]);
        assert!(f.height < 0.4 && f.width == 1.);
        let button = Rect(55., 20., 90., 40.);
        let panel = Rect(0., 69., 200., 200.);
        let f = Frame::at(0.5, true, [0.; 4]);
        assert_eq!(f.shape(button, panel), Rect(0., 20., 200., 249.));
        assert_eq!(f.shape(Rect(55., 69., 90., 0.), panel), panel);
        assert_eq!(f.reveal(8), 1.);
        for ms in 0..500 {
            let time = ms as f32 / 1000.;
            for frame in [
                Frame::at(time, true, [0.; 4]),
                Frame::at(time, false, [1., 1., 1., 0.19]),
            ] {
                if frame.width < 1. || frame.height < 1. {
                    assert_eq!(
                        frame.reveal(0),
                        0.,
                        "visible text before shell settled at {ms} ms"
                    );
                }
            }
        }
        let early = Frame::at(0.12, true, [0.; 4]);
        let closing = Frame::at(
            0.01,
            false,
            [early.width, early.height, early.turn, early.content],
        );
        assert_eq!(closing.reveal(0), 0.);
    }

    #[test]
    fn native_picker_stays_hidden_until_the_search_frame_and_a_focus_request() {
        unsafe {
            let mut a = App::new();
            a.motion = true;
            a.data = json!({"profiles":[{"label":"socket","out":{"type":"vless"}}]});
            a.hwnd = CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1000,
                648,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            a.edit = CreateWindowExW(
                0,
                w!("EDIT"),
                w!(""),
                WS_CHILD | ES_AUTOHSCROLL as u32,
                0,
                0,
                32,
                20,
                a.hwnd,
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!a.edit.is_null());
            a.action(Act::ShowServers);
            assert!(a.picker && !a.picker_edit_shown());
            a.focus_search();
            SendMessageW(a.edit, WM_CHAR, b's' as usize, 0);
            a.changed();
            assert_eq!(a.query, "s");
            a.reveal_edit();
            assert!(!a.picker_edit_shown());
            a.picker_ready = true;
            a.reveal_edit();
            assert!(a.picker_edit_shown());
            a.action(Act::Dismiss);
            a.action(Act::ShowServers);
            a.picker_ready = true;
            a.reveal_edit();
            assert!(!a.picker_edit_shown());
            a.action(Act::Search);
            a.reveal_edit();
            assert!(a.picker_edit_shown());
            DestroyWindow(a.hwnd);
            a.cleanup();
        }
    }

    #[test]
    fn menus_respect_both_motion_preferences() {
        let mut a = App::new();
        for (test, motion) in [(false, true), (true, false), (true, true)] {
            a.experimental = test;
            a.motion = motion;
            a.action(Act::Mode);
            assert_eq!(a.menu_animating(0.), motion);
            if let Some(popup) = &a.popup {
                assert_eq!(popup.pace == 1., test);
            }
            a.action(Act::Dismiss);
            assert_eq!(a.menu_animating(0.), motion);
            a.action(Act::Tab(1));
            assert!(!a.menu_animating(0.));
            a.action(Act::Tab(0));
        }
    }
}
