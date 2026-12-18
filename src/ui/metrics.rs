//! The overview and statistics share the same live readouts.
use super::*;
use std::f32::consts::TAU;

pub(super) const COLUMNS: usize = 20;
const ARRIVAL: f32 = 0.21;

// Normalize the old and new windows separately, so a peak entering or
// leaving the plot never rescales the other columns in a single frame.
fn heights(recent: &[Option<f32>; COLUMNS + 1], t: f32) -> [f32; COLUMNS] {
    let peak = |window: &[Option<f32>]| window.iter().flatten().copied().fold(0.001_f32, f32::max);
    let before = peak(&recent[1..]);
    let after = peak(&recent[..COLUMNS]);
    std::array::from_fn(|i| {
        let a = recent[i + 1].unwrap_or(0.) / before;
        let b = recent[i].unwrap_or(0.) / after;
        (a + (b - a) * t).clamp(0., 1.)
    })
}

fn reading(
    index: usize,
    value: Option<f32>,
    waiting: bool,
    failed: bool,
) -> (String, &'static str) {
    match (index, value) {
        (2, Some(ms)) => (format!("{ms:.0}"), "мс"),
        (2, None) if failed => ("Нет ответа".into(), ""),
        (_, None) if waiting => ("Замер…".into(), ""),
        (2, None) => ("Нет замера".into(), ""),
        (_, Some(v)) if v > 0. && v < 0.1 => (
            if v < 0.001 {
                "<1".into()
            } else {
                format!("{:.0}", v * 1000.)
            },
            "Кбит/с",
        ),
        (_, v) => (speed(v.unwrap_or(0.)), "Мбит/с"),
    }
}

fn symbol(c: &Canvas, i: usize, x: f32, y: f32, ink: u32) {
    if i == 2 {
        c.stroke(
            &[
                (x - 7., y),
                (x - 4., y),
                (x - 2., y - 5.5),
                (x + 1.5, y + 5.5),
                (x + 4., y),
                (x + 7., y),
            ],
            1.55,
            ink,
        );
    } else {
        let d = if i == 0 { 1. } else { -1. };
        c.stroke(&[(x, y - 5.5 * d), (x, y + 5.5 * d)], 1.7, ink);
        c.stroke(
            &[(x - 4.5, y + d), (x, y + 5.5 * d), (x + 4.5, y + d)],
            1.7,
            ink,
        );
    }
}

// Latency is an individual probe, not a series of traffic samples. Show its
// two endpoints, with a broken path until there has been a successful reply.
fn route(c: &Canvas, r: Rect, ink: u32, online: bool, hot: f32, bg: u32) {
    let radius = r.3 * 0.40;
    let a = (r.0 + radius, r.1 + r.3 * 0.6);
    let b = (r.0 + r.2 - radius, r.1 + r.3 * 0.4);
    let color = if online { ink } else { c.muted };
    let path = |t: f32| {
        let s = session::ease(t);
        (
            a.0 + (b.0 - a.0) * t,
            a.1 + (b.1 - a.1) * s + (t * TAU).sin() * r.3 * 0.17,
        )
    };
    for (n, (x, y)) in [a, b].into_iter().enumerate() {
        let count = if radius < 16. { 3 } else { 6 };
        for ring in 0..count {
            let t = (ring + 1) as f32 / count as f32;
            let size = 2. + (radius - 2.) * t;
            let points: [_; 37] = std::array::from_fn(|j| {
                let v = TAU * j as f32 / 36.;
                let phase = n as f32 * 2.1 + t * 1.4 + hot * 0.45;
                let wave = 1. + 0.1 * (3. * v + phase).sin() + 0.075 * (5. * v - phase).cos();
                (x + v.cos() * size * wave, y + v.sin() * size * wave * 0.88)
            });
            c.stroke(&points, 0.9, mix(bg, color, 0.37 - 0.24 * t));
        }
    }
    let points: [_; 41] = std::array::from_fn(|j| path(j as f32 / 40.));
    if hot > 0. {
        let rays = if radius < 16. { 18 } else { 30 };
        for i in 0..rays {
            let angle = i as f32 * TAU / rays as f32;
            let at = |d: f32| (b.0 + angle.cos() * d, b.1 + angle.sin() * d);
            let len = if i % 3 == 0 { 0.28 } else { 0.15 };
            c.stroke(
                &[at(radius * 0.9), at(radius * (0.9 + len * hot))],
                1.,
                mix(bg, color, 0.7 * hot),
            );
        }
    }
    if online {
        c.stroke(&points, 1.45, c.ink);
    } else {
        for p in points.chunks_exact(4) {
            c.stroke(&p[..3], 1.15, mix(bg, c.muted, 0.72));
        }
    }
    for (x, y) in [a, b] {
        c.dot(x, y, 4.5, bg);
        c.dot(x, y, 2.7 + hot * 0.5, color);
    }
}

impl App {
    pub(super) fn traffic_animating(&self, extra: f32) -> bool {
        matches!(self.page, 0 | 2)
            && self.motion
            && self
                .traffic_at
                .is_some_and(|at| at.elapsed().as_secs_f32() < ARRIVAL + extra)
    }

    fn columns(&self, c: &Canvas, r: Rect, index: usize, bg: u32, ink: u32) {
        let mut recent = [None; COLUMNS + 1];
        for (dst, sample) in recent.iter_mut().zip(self.history.iter().rev()) {
            *dst = sample[index];
        }
        let t = if self.motion {
            self.traffic_at
                .map_or(1., |at| session::ease(at.elapsed().as_secs_f32() / ARRIVAL))
        } else {
            1.
        };
        let step = r.2 / COLUMNS as f32;
        let width = (step * 0.55).clamp(2., 4.);
        for (i, level) in heights(&recent, t).into_iter().enumerate() {
            let x = r.0 + r.2 - step * (i as f32 + 0.5);
            let height = width + (r.3 - width) * level;
            let color = if recent[i].is_none() {
                mix(bg, c.muted, 0.28)
            } else if i == 0 {
                ink
            } else {
                mix(bg, c.ink, 0.36 + 0.52 * (1. - i as f32 / COLUMNS as f32))
            };
            c.rounded(
                Rect(x - width * 0.5, r.1 + r.3 - height, width, height),
                width * 0.5,
                color,
            );
        }
    }

    pub(super) fn metrics(&mut self, c: &Canvas, y: f32) {
        let pad = self.responsive(16., 28.);
        let gap = self.responsive(8., 16.);
        let cw = (self.size().0 - 2. * pad - 2. * gap) / 3.;
        // Move the plot to the right before lifting it past the text.
        let slide = session::ease((cw - 128.) / 108.);
        let wide = session::ease((cw - 225.) / 78.);
        let lerp = |a: f32, b: f32| a + (b - a) * wide;
        let inset = lerp(14., 20.);
        let accent = session::accent(self.dark);
        for (n, title) in ["Загрузка", "Отдача", "Задержка"].into_iter().enumerate()
        {
            let x = pad + n as f32 * (cw + gap);
            let r = Rect(x, y, cw, 106.);
            let act = Act::Metric(n);
            let hot = self.heat(act);
            let selected = self.page == 2 && self.metric == n;
            let bg = mix(c.card, c.hi, hot);
            let reach = 3. * self.flex(act);
            if selected {
                c.elastic(r, 18., c.ink, reach);
            }
            c.elastic(if selected { r.shrink(1.5) } else { r }, 17., bg, reach);
            let left = x + inset;
            let label_y = y + lerp(20., 32.);
            symbol(c, n, left + 6., label_y, mix(c.muted, c.ink, 0.6));
            c.text(
                title,
                Rect(left + 20., label_y - 10., cw - 2. * inset - 18., 20.),
                lerp(12.5, 14.),
                false,
                c.muted,
                0,
            );
            let (value, unit) = reading(
                n,
                self.rate[n],
                self.connecting() || self.active(),
                self.test_failed,
            );
            let unit_size = lerp(11., 13.);
            let mut size = if unit.is_empty() {
                lerp(15., 18.)
            } else {
                lerp(23., 28.)
            };
            let room = (cw - 2. * inset).min(134.);
            let unit_w = if unit.is_empty() {
                0.
            } else {
                c.width(unit, unit_size, false) + 6.
            };
            let limit = room - unit_w;
            let measured = c.width(&value, size, true);
            if measured > limit {
                size *= limit / measured;
            }
            let value_w = c.width(&value, size, true);
            let value_y = y + lerp(46., 68.);
            c.text(
                &value,
                Rect(left, value_y - 17., value_w + 2., 34.),
                size,
                true,
                c.ink,
                0,
            );
            if !unit.is_empty() {
                c.text(
                    unit,
                    Rect(
                        left + value_w + 5.,
                        value_y - 10. + (size - unit_size) * 0.36,
                        unit_w,
                        20.,
                    ),
                    unit_size,
                    false,
                    c.muted,
                    0,
                );
            }
            let graph_x = inset + (163. - inset) * slide;
            let chart = Rect(
                x + graph_x,
                y + lerp(65., 24.),
                cw - graph_x - inset,
                lerp(28., 58.),
            );
            if n == 2 {
                route(c, chart, accent, self.delay.is_some(), self.flex(act), bg);
            } else {
                self.columns(c, chart, n, bg, accent);
            }
            self.hits.push((r, act));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readouts_distinguish_zero_waiting_and_failed_probes() {
        assert_eq!(reading(0, None, false, false), ("0,0".into(), "Мбит/с"));
        assert_eq!(
            reading(1, Some(0.018), true, false),
            ("18".into(), "Кбит/с")
        );
        assert_eq!(reading(0, Some(0.1), true, false), ("0,1".into(), "Мбит/с"));
        assert_eq!(reading(2, None, false, false).0, "Нет замера");
        assert_eq!(reading(2, None, true, false).0, "Замер…");
        assert_eq!(reading(2, None, true, true).0, "Нет ответа");
        assert_eq!(reading(2, Some(164.), true, false), ("164".into(), "мс"));
    }

    #[test]
    fn plot_interpolates_real_samples_and_expires_old_peaks() {
        let mut recent = [None; COLUMNS + 1];
        assert_eq!(heights(&recent, 1.), [0.; COLUMNS]);
        recent[COLUMNS] = Some(8.);
        recent[0] = Some(2.);
        recent[1] = Some(4.);
        assert_eq!(heights(&recent, 0.)[COLUMNS - 1], 1.);
        assert_eq!(heights(&recent, 0.5)[COLUMNS - 1], 0.5);
        assert_eq!(heights(&recent, 1.)[COLUMNS - 1], 0.);
        assert_eq!(heights(&recent, 1.)[..2], [0.5, 1.]);
    }
}
