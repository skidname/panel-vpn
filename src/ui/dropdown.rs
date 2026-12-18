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

// Tighten the curve in transit and let the edges relax at the new target.
pub(super) fn reach(travel: f32) -> f32 {
    1. - 0.65 * (std::f32::consts::PI * travel.clamp(0., 1.)).sin()
}

impl Frame {
    pub(super) fn at(time: f32, opening: bool, start: [f32; 4]) -> Self {
        if opening {
            // Widen first, then reveal each row as the bottom edge passes it.
            let t = ((time - 0.018) / 0.205).clamp(0., 1.) - 1.;
            let height = tween(start[1], 1., 1. + 1.62 * t * t * t + 0.62 * t * t);
            Self {
                width: tween(start[0], 1., out(time / 0.06)),
                height,
                turn: tween(start[2], 1., smooth(time / 0.16)),
                content: (start[3] + time - if start[3] > 0. { 0. } else { 0.07 }).clamp(0., 0.14),
            }
        } else {
            // Hide only the content that has actually appeared before collapsing.
            let delay = if start[3] > 0. { 0.065 } else { 0. };
            Self {
                width: start[0] * (1. - smooth((time - delay - 0.035) / 0.105)),
                height: start[1] * (1. - out((time - delay) / 0.135)),
                turn: start[2] * (1. - smooth(time / 0.15)),
                content: start[3] * (1. - smooth(time / 0.065)),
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
        c.menu_shadow(r, radius, self.height);
        if let Some(band) = band {
            c.menu_band(r, radius, band);
            return;
        }
        c.rounded(r.shrink(-1.), radius + 1., mix(c.card, c.line, self.width));
        c.rounded(r, radius, c.card);
    }

    pub fn reveal(self, index: usize) -> f32 {
        smooth((self.content - index as f32 * 0.008) / 0.073)
    }

    pub fn row(self, index: usize, bottom: f32, edge: f32) -> f32 {
        if self.width < 1. {
            return 0.;
        }
        self.reveal(index) * smooth((edge - bottom + 4.) / 8.)
    }
}

struct Highlight {
    from: f32,
    to: f32,
    at: Instant,
    shown: bool,
    alpha: f32,
    from_height: f32,
    height: f32,
}

impl Highlight {
    fn current(&self) -> (f32, f32, f32) {
        let t = self.at.elapsed().as_secs_f32();
        let progress = smooth(t / 0.115);
        (
            tween(self.from, self.to, progress),
            tween(
                self.alpha,
                if self.shown { 1. } else { 0. },
                smooth(t / 0.11),
            ),
            tween(self.from_height, self.height, progress),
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
        time < 0.235 + extra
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
            .filter(|p| p.kind == kind && (p.opening || p.elapsed() < 0.205))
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
                    Act::Choose(_)
                        | Act::Star(_)
                        | Act::SetMode(_)
                        | Act::AlwaysAdmin
                        | Act::Search
                        | Act::Clear
                )
            })
            .map(|a| if a == Act::Clear { Act::Search } else { a })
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
        let Some((from, alpha, from_height)) = p
            .highlight
            .as_ref()
            .map(Highlight::current)
            .or_else(|| target.map(|y| (y, 0., height)))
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
            from_height: if alpha < 0.01 { height } else { from_height },
            height,
        });
    }

    pub(super) fn menu_band(
        &self,
        frame: Option<Frame>,
        panel: Rect,
    ) -> Option<crate::paint::MenuBand> {
        let frame = frame?;
        if !self.experimental
            || !self.animate_menus()
            || frame.height < 1.
            || frame.reveal(0) < 0.95
        {
            return None;
        }
        let h = self.popup.as_ref()?.highlight.as_ref()?;
        let (mid, alpha, height) = h.current();
        if alpha <= 0.001 || mid - height / 2. < panel.1 || mid + height / 2. > panel.1 + panel.3 {
            return None;
        }
        let travel = if (h.from - h.to).abs() > 1. {
            h.at.elapsed().as_secs_f32() / 0.115
        } else {
            0.
        };
        // The native EDIT has a solid background. Bend the search row's
        // outline and tint the magnifier without painting a box behind the text.
        let tint = if self.picker {
            smooth((mid - height * 0.5 - panel.1 - 31.) / 13.)
        } else {
            1.
        };
        Some(crate::paint::MenuBand {
            mid,
            height,
            reach: 9. * alpha * reach(travel),
            alpha: alpha * tint,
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
                .unwrap_or(if opening { [0.; 4] } else { [1., 1., 1., 0.14] });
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
    fn highlight_reaches_both_edges_without_extending_the_entire_menu() {
        let mut a = App::new();
        a.motion = true;
        a.experimental = true;
        a.action(Act::Mode);
        let panel = Rect(40., 100., 280., 172.);
        let frame = Some(Frame::at(1., true, [0.; 4]));
        for (act, y, height) in [
            (Act::SetMode(Mode::Proxy), 104., 40.),
            (Act::AlwaysAdmin, 228., 44.),
        ] {
            a.hits.push((Rect(45., y, 270., height), act));
            a.change_hover(Some(act));
            let h = a.popup.as_mut().unwrap().highlight.as_mut().unwrap();
            h.at = Instant::now() - Duration::from_secs(1);
            let b = a.menu_band(frame, panel).unwrap();
            assert_eq!(b.mid, y + height * 0.5);
            assert_eq!(b.height, height);
            assert!((b.reach - 9.).abs() < 0.01);
            assert_eq!(frame.unwrap().shape(Rect(45., 100., 90., 0.), panel), panel);
        }
        a.experimental = false;
        assert!(a.menu_band(frame, panel).is_none());
    }

    #[test]
    fn reveal_each_row_as_soon_as_its_background_is_ready() {
        let f = Frame::at(0.018, true, [0.; 4]);
        assert!(f.width > 0.65 && f.height.abs() < 0.001);
        let f = Frame::at(0.1, false, [1., 1., 1., 0.14]);
        assert!(f.height < 0.45 && f.width == 1.);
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
                Frame::at(time, false, [1., 1., 1., 0.14]),
            ] {
                let edge = frame.height * 172. - 1.;
                for (i, bottom) in [44., 84., 124., 167.].into_iter().enumerate() {
                    if edge <= bottom - 4. || frame.width < 1. {
                        assert_eq!(frame.row(i, bottom, edge), 0., "uncovered row at {ms} ms");
                    }
                }
            }
        }
        let fade = Frame::at(0.105, true, [0.; 4]);
        assert!(fade.row(0, 44., fade.height * 172. - 1.) > 0.4);
        let ready = Frame::at(0.18, true, [0.; 4]);
        assert_eq!(ready.row(3, 167., ready.height * 172. - 1.), 1.);
        let early = Frame::at(0.12, true, [0.; 4]);
        let closing = Frame::at(
            0.01,
            false,
            [early.width, early.height, early.turn, early.content],
        );
        assert!(closing.reveal(0) < early.reveal(0));
        assert!(closing.reveal(0) > 0.);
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
