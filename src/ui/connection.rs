use super::*;

#[derive(Clone, Copy)]
pub(super) struct Progress {
    started: Instant,
}
impl Progress {
    pub(super) fn new() -> Self {
        Self {
            started: Instant::now(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Idle,
    Connecting,
    Connected,
    Failed,
    Busy,
}

fn levels(state: Status, age: f32, animate: bool) -> [f32; 6] {
    let rest = match state {
        Status::Connected => [5., 10., 15., 7., 12., 6.],
        Status::Failed => [4., 9., 5., 4., 4., 4.],
        Status::Connecting | Status::Busy => [4., 7., 12., 14., 8., 5.],
        Status::Idle => [3., 5., 8., 5., 3., 3.],
    };
    if !animate {
        return rest;
    }
    if matches!(state, Status::Connecting | Status::Busy) {
        return std::array::from_fn(|i| {
            let wave = (age * 8.6 - i as f32 * 0.88).sin();
            4. + 11. * (wave * 0.5 + 0.5).powi(2)
        });
    }
    // A short pulse settles back to the same shape. Between pulses no frames are scheduled.
    let phase = age % if state == Status::Connected { 3. } else { 6. };
    std::array::from_fn(|i| {
        let pulse = ((phase - i as f32 * 0.066) / 0.42).clamp(0., 1.);
        let energy = (std::f32::consts::PI * pulse).sin().powi(2);
        let rise = if state == Status::Idle {
            if age < 1. {
                5.
            } else {
                2.
            }
        } else {
            4.
        };
        (rest[i] + energy * rise).min(17.)
    })
}

impl App {
    pub(super) fn sync_progress(&mut self) {
        // The worker and latency probe can complete in either order.
        if self.progress.is_some()
            && (self.test_failed
                || (!self.active() && !self.busy)
                || (self.active() && self.delay.is_some()))
        {
            self.progress = None;
            self.status_at = Instant::now();
        }
    }

    pub(super) fn connecting(&self) -> bool {
        self.progress.is_some()
    }
    pub(super) fn progress_animating(&self) -> bool {
        self.page == 0 && self.connecting()
    }

    pub(super) fn status_animating(&self, extra: f32) -> bool {
        self.page == 0
            && !self.busy
            && !self.connecting()
            && self.status_at.elapsed().as_secs_f32()
                % if self.active() && self.delay.is_some() {
                    3.
                } else {
                    6.
                }
                < 0.78 + extra
    }

    pub fn progress_region(&self) -> Option<Rect> {
        if self.page != 0
            || self.in_transition()
            || self.choosing
            || self.menu_animating(0.06)
            || !(self.connecting() || self.status_animating(0.06))
            || self.hover_at.elapsed().as_millis() < 160
            || self.tab_from.2 > 0. && self.tab_at.elapsed().as_secs_f32() < TAB_TIME + 0.02
            || (self.active() && !self.small && self.at.elapsed().as_secs_f32() < 1.25)
        {
            return None;
        }
        let y = overview::Layout::new(self.small).status;
        Some(Rect(self.size().0 * 0.5 - 136., y - 2., 272., 32.))
    }

    pub fn status_only(&self, c: &Canvas) {
        let layout = overview::Layout::at(self.expansion());
        let mid = self.size().0 / 2.;
        let now = Instant::now();
        let age = now
            .duration_since(self.progress.map_or(self.status_at, |p| p.started))
            .as_secs_f32();
        let state = if self.connecting() {
            Status::Connecting
        } else if self.busy {
            Status::Busy
        } else if !self.active() {
            Status::Idle
        } else if self.test_failed {
            Status::Failed
        } else if self.delay.is_none() {
            Status::Connecting
        } else {
            Status::Connected
        };
        self.status_badge(c, state, age, mid, layout.status);
    }
    pub fn connection_header(&self, c: &Canvas) {
        self.status_only(c);
        let layout = overview::Layout::at(self.expansion());
        let mid = self.size().0 / 2.;
        let t = if self.active() && !self.connecting() {
            self.at.elapsed().as_secs()
        } else {
            0
        };
        let timer = format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60);
        c.center(
            &timer,
            Rect(mid - 200., layout.timer - 36., 400., 72.),
            52. + 12. * self.expansion(),
            false,
            c.ink,
        );
    }

    fn status_badge(&self, c: &Canvas, state: Status, age: f32, mid: f32, top: f32) {
        let title = match state {
            Status::Connecting => "Подключение",
            Status::Busy => "Подождите…",
            Status::Failed => "Проверка не прошла",
            Status::Connected => "Подключено",
            Status::Idle => "Отключено",
        };
        let w = c.width(title, 14., true).ceil();
        let x = mid - (w + 54.) / 2.;
        let (bg, fg) = match (state, self.dark) {
            (Status::Failed, true) => (0xff361e1e, 0xffff8981),
            (Status::Failed, false) => (0xffffeeee, 0xffb6202d),
            (Status::Connected, true) => (0xff122a22, 0xff65e3ae),
            (Status::Connected, false) => (0xffe2f8ed, 0xff08754a),
            (Status::Connecting, true) => (0xff172732, 0xff91cff9),
            (Status::Connecting, false) => (0xffe7f3ff, 0xff185a90),
            _ => (c.card, mix(c.muted, c.ink, 0.42)),
        };
        c.rounded(Rect(x, top, w + 54., 28.), 14., bg);
        for (i, h) in levels(state, age, self.motion).into_iter().enumerate() {
            c.rounded(
                Rect(x + 13. + i as f32 * 3.5, top + 14. - h / 2., 2., h),
                1.,
                fg,
            );
        }
        c.center(title, Rect(x + 39., top, w + 2., 28.), 14., true, fg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_signal_for_all_connection_states() {
        for state in [Status::Idle, Status::Connected, Status::Connecting] {
            assert_ne!(levels(state, 0., true), levels(state, 0.2, true));
            assert_eq!(levels(state, 0., false), levels(state, 0.2, false));
            if state != Status::Connecting {
                assert_eq!(levels(state, 0.9, true), levels(state, 1.9, true));
            }
        }
    }

    #[test]
    fn only_a_visible_connection_needs_extra_frames() {
        let mut a = App::new();
        a.motion = true;
        a.busy = true;
        assert!(!a.animating());
        a.progress = Some(Progress::new());
        assert!(a.animating());
        assert!(!a.header_only());
        assert!(a.progress_region().is_some());
        a.motion = false;
        assert!(!a.animating());
        a.motion = true;
        a.page = 1;
        assert!(!a.animating());
        assert!(a.progress_region().is_none());
        a.page = 0;
        a.reset();
        assert!(!a.animating());
    }

    #[test]
    fn errors_end_progress_and_old_probes_do_not() {
        let mut a = App::new();
        a.data = json!({"profiles":[{"label":"Test"}]});
        a.selected = 0;
        a.busy = true;
        a.progress = Some(Progress::new());
        a.samples
            .0
            .send(Sample::Latency(a.serial + 1, None))
            .unwrap();
        a.poll();
        assert!(a.progress.is_some());
        a.samples.0.send(Sample::Latency(a.serial, None)).unwrap();
        a.poll();
        assert!(a.test_failed);
        assert!(a.progress.is_none());
        a.reset();
        a.progress = Some(Progress::new());
        a.events
            .0
            .send(Event::Started(Err("Не удалось подключиться")))
            .unwrap();
        a.poll();
        assert!(a.progress.is_none());
        assert!(!a.busy);
        assert_eq!(a.message(), "Не удалось подключиться");
    }
}
