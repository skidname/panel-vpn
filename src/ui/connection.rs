use super::*;

#[derive(Clone, Copy)]
pub(super) struct Progress {
    started: Instant,
}
impl Progress {
    pub(super) fn elapsed(self) -> f32 {
        self.started.elapsed().as_secs_f32()
    }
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

const ROLL: f32 = 0.21;
use super::session::{accent, track, Verified};

#[derive(Default)]
pub(super) struct Clock {
    seconds: u64,
    roll: Option<Instant>,
}

impl Clock {
    // Start on the first visible frame of a new second. A restored window
    // jumps straight to the current reading instead of replaying missed ticks.
    fn sample(&mut self, seconds: u64, now: Instant, motion: bool) -> f32 {
        if self.seconds != seconds {
            self.roll = (motion && seconds == self.seconds + 1).then_some(now);
            self.seconds = seconds;
        }
        if !motion {
            self.roll = None;
        }
        let Some(start) = self.roll else { return 1. };
        let t = (now.duration_since(start).as_secs_f32() / ROLL).min(1.);
        t * t * (3. - 2. * t)
    }
}

fn digits(c: &Canvas, mid: f32, y: f32, seconds: u64, roll: f32, size: f32) {
    let time = |t: u64| format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60);
    let s = time(seconds);
    let prev = time(seconds.saturating_sub(1));
    let size = size.min(245. / (0.61 * (s.len() - 2) as f32 + 0.54));
    let pitch = 0.61 * size;
    let gap = size * 0.27;
    let mut x = mid - ((s.len() - 2) as f32 * pitch + 2. * gap) * 0.5;
    for (i, b) in s.bytes().enumerate() {
        if b == b':' {
            for dy in [-0.16, 0.16] {
                c.dot(x + gap * 0.5, y + size * dy, size * 0.058, c.muted);
            }
            x += gap;
            continue;
        }
        let draw = |digit: &str, dy: f32, alpha: f32| {
            c.center(
                digit,
                Rect(x + (pitch - size) * 0.5, y + dy - size * 0.5, size, size),
                size,
                true,
                crate::paint::fade(c.ink, (255. * alpha) as u32),
            )
        };
        if roll < 1. && prev.len() == s.len() && prev.as_bytes()[i] != b {
            c.clipped(
                Rect(x - 1., y - size * 0.44, pitch + 2., size * 0.88),
                || {
                    draw(&prev[i..i + 1], -roll * size * 0.82, 1. - roll);
                    draw(&s[i..i + 1], (1. - roll) * size * 0.82, roll);
                },
            );
        } else {
            draw(&s[i..i + 1], 0., 1.);
        }
        x += pitch;
    }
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
        let Some(progress) = self.progress else {
            return;
        };
        if self.test_failed
            || (!self.active() && !self.busy)
            || (self.active() && self.delay.is_some())
        {
            self.status_at = Instant::now();
            self.progress = None;
            if self.active() && !self.test_failed && self.delay.is_some() && self.motion {
                self.verified = Some(Verified {
                    at: self.status_at,
                    spin: 0.45 + progress.elapsed() * 3.2 + self.heat(Act::Main) * 0.92,
                });
            }
        }
    }

    pub(super) fn connecting(&self) -> bool {
        self.progress.is_some()
    }
    pub(super) fn progress_animating(&self) -> bool {
        self.page == 0 && (self.connecting() || self.finishing(0.))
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

    // Reuse the engine poll. A separate one-second UI timer would drift
    // relative to the connection start and could skip ticks during a hover.
    pub fn clock_due(&self) -> bool {
        self.page == 0
            && self.active()
            && !self.connecting()
            && self.clock.seconds != self.at.elapsed().as_secs()
    }

    pub(super) fn clock_animating(&self, extra: f32) -> bool {
        self.page == 0
            && self.motion
            && self
                .clock
                .roll
                .is_some_and(|t| t.elapsed().as_secs_f32() < ROLL + extra)
    }

    pub fn progress_region(&self) -> Option<Rect> {
        if self.page != 0
            || self.in_transition()
            || self.choosing
            || (self.picker && self.small)
            || self.menu_animating(0.06)
            || self.selection_animating(0.06)
            || self.traffic_animating(0.06)
            || !(self.connecting()
                || self.finishing(0.06)
                || self.status_animating(0.06)
                || self.clock_animating(0.06))
            || self.hover_at.elapsed().as_millis() < 160
            || self.tab_from.2 > 0. && self.tab_at.elapsed().as_secs_f32() < TAB_TIME + 0.02
            || (self.active() && !self.small && self.at.elapsed().as_secs_f32() < 1.25)
        {
            return None;
        }
        let grid = overview::Layout::new(self.small);
        let bottom = if self.connecting() || self.finishing(0.06) {
            grid.connect + 52.
        } else {
            grid.timer + 30.
        };
        Some(Rect(
            self.size().0 * 0.5 - 171.,
            grid.status - 4.,
            342.,
            bottom - grid.status + 4.,
        ))
    }

    pub fn draw_progress(&mut self, c: &Canvas, region: Rect) {
        let grid = overview::Layout::new(self.small);
        let mid = self.size().0 * 0.5;
        // The server shortcuts between the two areas stay in the back buffer.
        c.rounded(
            Rect(region.0, region.1, region.2, grid.timer + 30. - region.1),
            0.,
            c.bg,
        );
        self.connection_header(c);
        if region.1 + region.3 > grid.connect {
            let action = overview::Layout::button(mid, grid.connect);
            c.rounded(
                Rect(action.0 - 9., action.1 - 3., action.2 + 18., action.3 + 6.),
                0.,
                c.bg,
            );
            self.draw_action(c, action);
        }
    }

    pub fn connection_header(&mut self, c: &Canvas) {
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
        let seconds = if self.active() && !self.connecting() {
            self.at.elapsed().as_secs()
        } else {
            0
        };
        let roll = self.clock.sample(seconds, now, self.motion);
        let height = self.responsive(84., 92.);
        let width = self.responsive(278., 320.);
        let cy = layout.status + height * 0.5;
        let (title, color) = match state {
            Status::Connecting => (
                "Подключение",
                if self.dark { 0xff91cff9 } else { 0xff185a90 },
            ),
            Status::Connected => ("Подключено", accent(self.dark)),
            Status::Idle => ("Отключено", c.muted),
            Status::Failed => (
                "Проверка не прошла",
                if self.dark { 0xffff8981 } else { 0xffb6202d },
            ),
            Status::Busy => ("Подождите…", c.muted),
        };
        let runner = match state {
            Status::Connected => Some(((seconds % 60) as f32 / 60. - (1. - roll) / 60., color)),
            Status::Connecting => Some((if self.motion { age * 0.56 } else { 0. }, color)),
            _ => None,
        };
        track(
            c,
            Rect(mid - width * 0.5, layout.status, width, height),
            runner,
        );
        digits(c, mid, cy - 10., seconds, roll, self.responsive(28., 32.));
        let label = c.width(title, 13., true).ceil();
        let x = mid - (label + 25.) * 0.5;
        let y = cy + self.responsive(17., 19.);
        for (i, h) in levels(state, age, self.motion).into_iter().enumerate() {
            let h = h * 0.8;
            c.rounded(Rect(x + i as f32 * 3., y - h * 0.5, 1.7, h), 0.85, color);
        }
        c.center(title, Rect(x + 25., y - 10., label, 20.), 13., true, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_rolls_once_at_minute_boundary_and_skips_missed_ticks() {
        let mut clock = Clock::default();
        let now = Instant::now();
        assert_eq!(clock.sample(59, now, true), 1.);
        assert_eq!(clock.sample(60, now, true), 0.);
        let half = now + Duration::from_millis(105);
        assert!((clock.sample(60, half, true) - 0.5).abs() < 0.001);
        let end = now + Duration::from_millis(210);
        assert_eq!(clock.sample(60, end, true), 1.);
        assert_eq!(clock.sample(360_000, end, true), 1.);
        assert_eq!(clock.sample(360_001, end, false), 1.);
        assert!(clock.roll.is_none());
        assert_eq!(clock.sample(0, end, true), 1.);
    }

    #[test]
    fn ticking_repaints_the_clock_without_overlapping_the_picker() {
        let mut a = App::new();
        a.motion = true;
        for small in [true, false] {
            a.small = small;
            a.clock = Clock::default();
            a.clock.sample(1, Instant::now(), true);
            assert!(a.animating());
            assert!(!a.header_only());
            let r = a.progress_region().unwrap();
            let grid = overview::Layout::new(small);
            assert!(r.1 + r.3 >= grid.timer + 26.);
            assert!(r.1 + r.3 < if small { grid.server } else { grid.shortcuts });
            a.reset();
            assert!(!a.animating());
        }
    }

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
        a.motion = true;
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
        assert!(a.verified.is_none());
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
        assert!(a.verified.is_none());
        assert_eq!(a.message(), "Не удалось подключиться");
    }
}
