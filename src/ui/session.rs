//! Connection control and its transition from a globe to a verified check.
use super::*;
use crate::paint::fade;
use std::f32::consts::{PI, TAU};

const FINISH: f32 = 0.96;

#[derive(Clone, Copy)]
pub(super) struct Verified {
    pub at: Instant,
    pub spin: f32,
}

pub(super) fn ease(t: f32) -> f32 {
    let v = t.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

pub(super) fn accent(dark: bool) -> u32 {
    if dark {
        0xff65e3ae
    } else {
        0xff08754a
    }
}

// Sample a stadium by distance, starting at the midpoint of the top straight.
// The runner travels at the same speed on straight sections and through turns.
fn lap(x: f32, y: f32, half: f32, r: f32, phase: f32) -> (f32, f32) {
    let side = half * 2. + PI * r;
    let d = (phase * 2.).rem_euclid(2.);
    let sign = if d < 1. { 1. } else { -1. };
    let s = d.fract() * side;
    let (dx, dy) = if s < half {
        (s, -r)
    } else if s < half + PI * r {
        let (sin, cos) = ((s - half) / r).sin_cos();
        (half + r * sin, -r * cos)
    } else {
        (side - s, r)
    };
    (x + dx * sign, y + dy * sign)
}

pub(super) fn track(c: &Canvas, bounds: Rect, runner: Option<(f32, u32)>) {
    let Rect(x, y, w, h) = bounds;
    let (cx, cy) = (x + w * 0.5, y + h * 0.5);
    let half = (w - h) * 0.5;
    let point = |phase| lap(cx, cy, half, h * 0.5 - 3.5, phase);
    c.rounded(bounds, h * 0.5, mix(c.bg, c.ink, 0.07));
    c.rounded(bounds.shrink(7.), h * 0.5, c.bg);
    let minor = mix(c.bg, c.ink, 0.18);
    let major = mix(c.bg, c.ink, 0.43);
    for i in 0..120 {
        let (px, py) = point(i as f32 / 120.);
        if i % 10 == 0 {
            c.dot(px, py, 1.12, major);
        } else {
            c.dot(px, py, 0.62, minor);
        }
    }
    if let Some((phase, color)) = runner {
        for i in 0..24 {
            let t = i as f32 / 24.;
            let p = phase - (1. - t) * 0.09;
            c.stroke(
                &[point(p), point(p + 0.004)],
                2.3,
                fade(color, (t * t * 190.) as u32),
            );
        }
        let (x, y) = point(phase);
        c.dot(x, y, 7., fade(color, 32));
        c.dot(x, y, 4.35, c.bg);
        c.dot(x, y, 3.15, color);
    }
}

fn globe_point(i: usize, spin: f32) -> (f32, f32, f32) {
    // Eight tilted meridians, projected with depth-dependent size and opacity.
    let (sy, cy) = ((i % 9) as f32 * 0.29 - 1.16).sin_cos();
    let (sx, cx) = ((i / 9) as f32 * TAU / 8. + spin + sy * 0.44).sin_cos();
    let (x, y, z) = (sx * cy, sy, cx * cy);
    let (u, v) = (0.28 + 0.22 * (spin * 0.8).sin()).sin_cos();
    let (y, z) = (y * v - z * u, z * v + y * u);
    (x * 0.96 - y * 0.28, y * 0.96 + x * 0.28, z)
}

// Three rows of points form a single continuous check, short stroke first.
fn check_point(i: usize) -> (f32, f32) {
    let t = (i / 3) as f32 / 23.;
    let across = (i % 3) as f32 - 1.;
    let x = -18. + t * 36.;
    (x, 10. - (x + 6.).abs() + across * 3.)
}

fn particles(c: &Canvas, center: (f32, f32), r: f32, spin: f32, ink: u32, success: Option<f32>) {
    for i in 0..72 {
        let (x, y, z) = globe_point(i, spin);
        let mut dx = x * r;
        let mut dy = y * r;
        let mut alpha = 0.25 + (z + 1.) * 0.36;
        let mut radius = (0.76 + z * 0.24) * (r / 13.).sqrt();
        let mut color = ink;
        if let Some(t) = success {
            let pos = (i / 3) as f32 / 23.;
            let k = ease((t - pos * 0.17) / 0.28) * (1. - ease((t - 0.67) / 0.14));
            let (tx, ty) = check_point(i);
            dx += (tx - dx) * k;
            dy += (ty - dy) * k;
            alpha += (1. - alpha) * k;
            radius += (1.2 - radius) * k;
            if k > 0.42 {
                color = accent(c.bg < c.ink);
            }
            if (t - 0.44 - pos * 0.22).abs() < 0.04 {
                color = c.ink;
            }
        }
        let a = alpha * (ink >> 24) as f32;
        c.dot(center.0 + dx, center.1 + dy, radius, fade(color, a as u32));
    }
}

fn wave(c: &Canvas, x: f32, y: f32, age: f32, amount: f32) {
    for i in 0..15 {
        let u = i as f32 / 15.;
        let envelope = (1. - u).powi(2) * amount;
        let h = 1. + envelope * (2. + (age * 4.4 - i as f32 * 0.27).sin().powi(2) * 7.);
        for dir in [-1., 1.] {
            let xx = x + dir * (32. + i as f32 * 5.);
            c.rounded(
                Rect(xx - 1., y - h, 2., 2. * h),
                1.,
                fade(c.ink, (amount * (0.1 + 0.5 * envelope) * 255.) as u32),
            );
        }
    }
}

impl App {
    pub(super) fn finishing(&self, extra: f32) -> bool {
        self.page == 0
            && self.motion
            && self.active()
            && !self.test_failed
            && self.delay.is_some()
            && self
                .verified
                .is_some_and(|v| v.at.elapsed().as_secs_f32() < FINISH + extra)
    }

    pub(super) fn draw_action(&self, c: &Canvas, bounds: Rect) {
        let Rect(x, y, w, h) = bounds;
        let (mx, my) = (x + w * 0.5, y + h * 0.5);
        let hot = self.heat(Act::Main);
        let success = self.verified.filter(|_| self.finishing(0.));
        let done = success.map(|v| v.at.elapsed().as_secs_f32());
        let loading = self.progress.map(|p| p.elapsed());
        let cancel = self.starting_tun() && (!self.motion || loading.is_some_and(|age| age >= 1.5));
        let pressed = self.press == Some(Act::Main) && (!self.busy || cancel);
        let stop = self.active() && loading.is_none();
        let empty = self.count() == 0;
        let title = if empty {
            "Вставить ссылку"
        } else if cancel {
            if self.cancel_start.load(Ordering::Acquire) {
                "Отмена…"
            } else {
                "Отменить"
            }
        } else if stop {
            "Отключить"
        } else if self.busy && !self.connecting() {
            "Подождите…"
        } else {
            "Подключить"
        };
        let label = c.width(title, 16., true).ceil();
        let shrink = if let Some(t) = done {
            1. - ease((t - 0.69) / 0.27)
        } else if let Some(age) = loading {
            let t = if cancel { age - 1.5 } else { age };
            let amount = if self.motion { ease(t / 0.24) } else { 1. };
            if cancel {
                1. - amount
            } else {
                amount
            }
        } else {
            0.
        };
        let appear = 1. - shrink;
        let fill = if stop {
            mix(c.card, c.ink, 0.04 + hot * 0.05)
        } else {
            mix(c.ink, c.muted, hot * 0.17)
        };
        let text = if stop { c.ink } else { c.bg };
        let squeeze = if pressed { 2. } else { 0. };
        let width = w - (w - h) * shrink;
        let bg = fade(fill, (255. * appear.powi(2)) as u32);
        c.elastic(
            Rect(mx - width * 0.5, y, width, h).shrink(squeeze),
            h * 0.5,
            bg,
            self.flex(Act::Main) * 7. * appear,
        );
        // The text and the globe take turns crossing the middle of the button.
        // Keep the globe at its final position while any lettering is visible.
        if appear > 0.79 {
            let opacity = ease((appear - 0.79) / 0.21);
            c.center(
                title,
                Rect(mx + 18. - label * 0.5, y, label, h),
                16.,
                true,
                fade(text, (opacity * 255.) as u32),
            );
        }
        let ix = mx - (label * 0.5 + 5.) * ease((appear - 0.16) / 0.62);
        if empty {
            c.stroke(&[(ix - 6., my), (ix + 6., my)], 2., text);
            c.stroke(&[(ix, my - 6.), (ix, my + 6.)], 2., text);
            return;
        }
        let spin = if !self.motion {
            0.45
        } else if let Some(age) = loading {
            0.45 + age * 3.2 + hot * 0.92
        } else if let Some(v) = success.filter(|v| v.at.elapsed().as_secs_f32() < 0.62) {
            v.spin
        } else {
            0.45 + hot * 0.92
        };
        if let Some(age) = loading {
            wave(
                c,
                mx,
                my,
                if self.motion { age } else { 0. },
                ease((shrink - 0.8) / 0.2),
            );
        } else if let Some(v) = success {
            let t = v.at.elapsed().as_secs_f32();
            if t < 0.16 {
                wave(c, mx, my, (v.spin - 0.45) / 3.2 + t, 1. - ease(t / 0.16));
            }
        }
        let ink = if stop {
            if self.test_failed || self.delay.is_none() {
                c.muted
            } else {
                accent(self.dark)
            }
        } else {
            mix(c.bg, c.ink, ease((shrink - 0.19) / 0.16))
        };
        let r = 13. + shrink * 6. + hot * appear - squeeze;
        let start = done.is_some_and(|t| t < 0.6);
        particles(c, (ix, my), r, spin, if start { c.ink } else { ink }, done);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn track_has_no_jump_at_minute_boundary() {
        let point = |p| lap(0., 0., 94., 39., p);
        assert_eq!(point(0.), point(1.));
        for n in 0..1000 {
            let (x, y) = point(n as f32 / 1000.);
            let (xx, yy) = point((n + 1) as f32 / 1000.);
            assert!(((x - xx).hypot(y - yy) - 0.621).abs() < 0.002);
        }
    }
}
