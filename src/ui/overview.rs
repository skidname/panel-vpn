use super::*;

pub(super) const PICKER_ROWS: usize = 7;
const PICKER_ROW: f32 = 34.;
const GROUP_HEIGHT: f32 = 23.;
const SEARCH_HEIGHT: f32 = 44.;
fn picker_height(count: usize, favorites: usize) -> f32 {
    // Keep the viewport fixed as favorites scroll out of sight. Long lists
    // use the stars alone, so there is no phantom space for group headers.
    let groups = if count > PICKER_ROWS || favorites == 0 {
        0.
    } else if favorites == count {
        1.
    } else {
        2.
    };
    SEARCH_HEIGHT + GROUP_HEIGHT * groups + PICKER_ROW * count.clamp(1, PICKER_ROWS) as f32 + 8.
}
const PICKER_HEIGHT: f32 = SEARCH_HEIGHT + PICKER_ROW * PICKER_ROWS as f32 + 8.;
const PICKER_WIDTH: f32 = 268.;
const MENU_WIDTH: f32 = 280.;
const MODE_ROW: f32 = 40.;
const MODE_HEIGHT: f32 = 8. + MODE_ROW * MODES.len() as f32 + 44.;
const SMALL_MODE_HEIGHT: f32 = 41. + 33. * MODES.len() as f32;
const GAP: f32 = 16.;
const CONTROL_WIDTH: f32 = 232.;

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub status: f32,
    pub timer: f32,
    pub server: f32,
    pub shortcuts: f32,
    pub connect: f32,
    pub options: f32,
    pub metrics: f32,
}

impl Layout {
    // All coordinates are logical pixels. Measure the digits by cap height rather
    // than line height, so padding above and below the timer is symmetrical.
    pub fn new(small: bool) -> Self {
        let status = if small { 92. } else { 144. };
        let digits = if small { 40. } else { 48. };
        let timer = status + 28. + GAP;
        let server = if small { timer + digits + GAP } else { 88. };
        let shortcuts = if small {
            server + 40. + GAP
        } else {
            timer + digits + GAP
        };
        let connect = shortcuts + 40. + GAP;
        Self {
            status,
            timer: timer + digits / 2.,
            server,
            shortcuts,
            connect,
            options: connect + 48. + GAP,
            metrics: if small { 480. } else { 514. },
        }
    }

    pub fn at(t: f32) -> Self {
        let a = Self::new(true);
        let b = Self::new(false);
        let draw = |x: f32, y: f32| x + (y - x) * t;
        Self {
            status: draw(a.status, b.status),
            timer: draw(a.timer, b.timer),
            server: draw(a.server, b.server),
            shortcuts: draw(a.shortcuts, b.shortcuts),
            connect: draw(a.connect, b.connect),
            options: draw(a.options, b.options),
            metrics: draw(a.metrics, b.metrics),
        }
    }

    pub(super) fn button(mid: f32, top: f32) -> Rect {
        Rect(mid - CONTROL_WIDTH / 2., top, CONTROL_WIDTH, 48.)
    }

    fn mode_rect(self, mid: f32) -> Rect {
        Rect(
            mid - MENU_WIDTH / 2.,
            self.options + 32.,
            MENU_WIDTH,
            if mid < 300. {
                SMALL_MODE_HEIGHT
            } else {
                MODE_HEIGHT
            },
        )
    }
}
const MODES: [(Mode, &str); if cfg!(feature = "arch-desktop") { 2 } else { 3 }] = [
    #[cfg(not(feature = "arch-desktop"))]
    (Mode::Proxy, "Программы с прокси Windows"),
    (Mode::Tun, "Весь компьютер"),
    (Mode::Local, "Ручная настройка в приложениях"),
];

impl App {
    pub(super) fn selection_animating(&self, extra: f32) -> bool {
        if !self.motion || self.page > 1 {
            return false;
        }
        if self
            .selection
            .is_some_and(|(_, t)| t.elapsed().as_secs_f32() < 0.92 + extra)
        {
            return true;
        }
        let target = match self.hover {
            Some(Act::ShowServers) => self.selected,
            Some(Act::Choose(i)) => i,
            _ => return false,
        };
        self.countries.get(target).is_some() && self.hover_at.elapsed().as_secs_f32() < 0.92 + extra
    }

    pub(super) fn flag_motion(&self, index: usize, primary: bool) -> Option<(Option<usize>, f32)> {
        if !self.motion || self.page > 1 {
            return None;
        }
        if self.selected == index {
            if let Some((previous, start)) = self.selection {
                let age = start.elapsed().as_secs_f32();
                if age < 0.92 {
                    let old = if primary {
                        self.countries.get(previous).map(|p| p.tile)
                    } else {
                        None
                    };
                    return Some((old, age));
                }
            }
        }
        let target = if primary {
            Act::ShowServers
        } else {
            Act::Choose(index)
        };
        let age = self.hover_at.elapsed().as_secs_f32();
        (self.hover == Some(target) && age < 0.92).then_some((None, age))
    }

    fn server_rect(&self, label_width: f32) -> Rect {
        let w = self.size().0;
        let width = (label_width.ceil() + 76.).min(if self.small { 324. } else { PICKER_WIDTH });
        let x = if self.small {
            (w - width) / 2.
        } else {
            w - 28. - width
        };
        Rect(x, Layout::new(self.small).server, width, 40.)
    }

    pub(super) fn server_button(
        &mut self,
        c: &Canvas,
        popup: Option<(Rect, dropdown::Frame)>,
    ) -> Rect {
        let is_empty = self.count() == 0;
        let title = if is_empty {
            "Выбрать сервер".to_string()
        } else {
            self.title(self.selected)
        };
        // Leave ten pixels on each side of the name, between the badge and chevron.
        let anchor = self.server_rect(c.width(&title, 15., true));
        let act = Act::ShowServers;
        let mut rect = anchor;
        if let Some((shape, _)) = popup {
            rect.0 = shape.0;
            rect.2 = shape.2;
        } else {
            c.elastic(
                rect,
                20.,
                if self.picker {
                    c.hi
                } else {
                    mix(c.card, c.hi, self.heat(act))
                },
                4. * self.flex(act),
            );
        }
        let Rect(_, sy, tw, _) = rect;
        let check = self.confirmation(Menu::Servers);
        if check > 0. && self.countries.get(self.selected).is_none() {
            c.check(rect.0 + 21., sy + 20., 8. + 2. * check, c.ink, c.card);
        } else if is_empty {
            c.dot(rect.0 + 21., sy + 20., 13., c.bg);
            c.center("—", Rect(rect.0 + 7., sy + 5., 28., 28.), 18., true, c.ink);
        } else {
            self.badge(c, self.selected, (rect.0 + 21., sy + 20.), 13., c.bg, c.ink);
        }
        c.center(
            &title,
            Rect(rect.0 + 44., sy, tw - 76., 40.),
            15.,
            true,
            c.ink,
        );
        let end = rect.0 + tw - 18.;
        let dy = popup.map_or(if self.picker { -2. } else { 2. }, |(_, f)| {
            2. - 4. * f.turn
        });
        c.stroke(
            &[
                (end - 4., sy + 20. - dy),
                (end, sy + 20. + dy),
                (end + 4., sy + 20. - dy),
            ],
            1.3,
            c.muted,
        );
        self.hits.push((rect, act));
        rect
    }

    pub(super) fn server_controls(&mut self, c: &Canvas, qy: f32, ay: f32) -> Option<String> {
        let w = self.size().0;
        let mid = w / 2.;
        let is_empty = self.count() == 0;
        let mut tip = None;
        if is_empty {
            c.center(
                "Добавьте подписку или ссылку на сервер",
                Rect(12., qy - 16., w - 24., 32.),
                15.,
                false,
                c.muted,
            );
        } else {
            let ids = self.shortcuts();
            let track = self.quick_width() - 8.;
            let mut pieces: Vec<_> = ids
                .iter()
                .map(|&i| {
                    let name = self.title(i);
                    let flag = self.flags.is_some() && self.countries.get(i).is_some();
                    let width = (c.width(&name, 13., true).ceil()
                        + 24.
                        + if flag { 25. } else { 0. }
                        + if self.selected == i { 19. } else { 0. })
                    .max(72.);
                    (i, name, flag, width)
                })
                .collect();
            if pieces.len() == 3
                && pieces.iter().map(|p| p.3).sum::<f32>()
                    > track - if self.count() > 3 { 39. } else { 0. }
            {
                let last = pieces.iter().rposition(|p| p.0 != self.selected).unwrap();
                pieces.remove(last);
            }
            let more = self.count() > pieces.len();
            let available = track - if more { 39. } else { 0. };
            // Cap long labels first, keeping the natural width of short names.
            let mut widths: Vec<_> = pieces.iter().map(|p| p.3).collect();
            widths.sort_by(f32::total_cmp);
            let mut cap = available;
            for (j, width) in widths.into_iter().enumerate() {
                let limit = cap / (pieces.len() - j) as f32;
                if width >= limit {
                    cap = limit;
                    break;
                }
                if j + 1 < pieces.len() {
                    cap -= width;
                }
            }
            let total = pieces
                .iter_mut()
                .map(|p| {
                    p.3 = p.3.min(cap);
                    p.3
                })
                .sum::<f32>()
                + if more { 39. } else { 0. };
            let extra = (CONTROL_WIDTH - 8. - total).max(0.);
            let total = total + extra;
            let share = extra / pieces.len() as f32;
            let mut left = (mid - total / 2.).round();
            c.rounded(Rect(left - 4., qy - 20., total + 8., 40.), 15., c.card);
            for (i, name, flag, width) in pieces {
                let width = width + share;
                let active = i == self.selected;
                let action = if self.count() == 1 {
                    Act::ShowServers
                } else {
                    Act::Choose(i)
                };
                let heat = if self.picker { 0. } else { self.heat(action) };
                let r = Rect(left, qy - 16., width, 32.);
                let fg = if active {
                    c.bg
                } else {
                    mix(c.muted, c.ink, heat)
                };
                c.segment(
                    r,
                    11.,
                    if active {
                        c.ink
                    } else {
                        mix(c.card, c.hi, heat)
                    },
                    if self.picker { 0. } else { self.flex(action) },
                );
                let mut x = left + 12.;
                if flag {
                    self.badge(c, i, (x + 9., qy), 9., c.card, c.ink);
                    x += 25.;
                }
                let space = left + width - x - 12. - if active { 19. } else { 0. };
                c.center(&name, Rect(x, qy - 16., space, 32.), 13., true, fg);
                if active {
                    let end = left + width - 18.;
                    let t = self
                        .selection
                        .map_or(1., |(_, at)| at.elapsed().as_secs_f32() / 0.32)
                        .min(1.);
                    let spring = 1. - (1. - t).powi(3) * (t * 7.).cos();
                    if spring > 0.06 {
                        c.check(end, qy, 7. * spring, fg, c.ink);
                    }
                }
                if !self.picker && self.hover == Some(action) && c.width(&name, 13., true) > space {
                    tip = Some(name);
                }
                self.hits.push((r, action));
                left += width;
            }
            if more {
                let r = Rect(left + 3., qy - 16., 36., 32.);
                let heat = self.heat(Act::MoreServers);
                c.segment(r, 11., mix(c.card, c.hi, heat), self.flex(Act::MoreServers));
                for dx in [-5., 0., 5.] {
                    c.dot(left + 21. + dx, qy, 1.35, mix(c.muted, c.ink, heat));
                }
                self.hits.push((r, Act::MoreServers));
            }
        }
        let bounds = Layout::button(mid, ay);
        self.draw_action(c, bounds);
        self.hits.push((bounds, Act::Main));
        tip
    }

    fn shortcuts(&self) -> Vec<usize> {
        let mut ids = vec![self.selected];
        for i in (0..self.count())
            .filter(|n| self.favs.contains(n))
            .chain(0..self.count())
        {
            if !ids.contains(&i) {
                ids.push(i);
            }
            if ids.len() == 3 {
                break;
            }
        }
        ids.sort_unstable();
        ids
    }

    fn quick_width(&self) -> f32 {
        if self.viewport.is_some() {
            396. - 36. * self.expansion()
        } else if self.small {
            self.size().0 - 36.
        } else {
            (self.picker_rect().0 - self.size().0 / 2. - 24.) * 2.
        }
    }

    pub(super) fn picker_rect(&self) -> Rect {
        let w = self.size().0;
        let y = Layout::new(self.small).server + 48.;
        if self.small {
            Rect((w - 324.) / 2., y, 324., PICKER_HEIGHT)
        } else {
            Rect(w - 28. - PICKER_WIDTH, y, PICKER_WIDTH, PICKER_HEIGHT)
        }
    }

    pub(super) fn picker_items(&self) -> Vec<usize> {
        let mut items = self.visible();
        items.sort_by_key(|i| !self.favs.contains(i));
        items
    }

    pub(super) fn open_picker(&mut self) {
        self.sources.clear();
        self.picker = true;
        self.popup = None;
        self.query.clear();
        self.filter = false;
        let items = self.picker_items();
        let pos = items.iter().position(|&i| i == self.selected).unwrap_or(0);
        self.offset = if pos < PICKER_ROWS {
            0
        } else {
            pos.saturating_sub(PICKER_ROWS / 2)
                .min(items.len().saturating_sub(PICKER_ROWS))
        };
        unsafe { self.update_edit() }
    }

    pub fn picker_enter(&self) -> Act {
        self.picker_items()
            .get(self.offset)
            .copied()
            .map_or(Act::Search, Act::Choose)
    }

    fn scroll_geometry(&self, count: usize) -> (f32, f32, f32) {
        let r = self.picker_rect();
        let track = r.3 - SEARCH_HEIGHT - 18.;
        let thumb = (track * PICKER_ROWS as f32 / count.max(1) as f32).clamp(24., track);
        (r.1 + SEARCH_HEIGHT + 8., track - thumb, thumb)
    }

    pub fn begin_picker_drag(&mut self, y: f32) {
        let count = self.visible().len();
        let (top, span, thumb) = self.scroll_geometry(count);
        let max = count.saturating_sub(PICKER_ROWS).max(1);
        let center = top + span * self.offset as f32 / max as f32 + thumb * 0.5;
        self.picker_drag_offset = if (y - center).abs() <= thumb * 0.5 {
            y - center
        } else {
            0.
        };
        self.drag_picker(y);
    }

    pub fn drag_picker(&mut self, y: f32) {
        if self.picker {
            let count = self.visible().len();
            let (top, span, thumb) = self.scroll_geometry(count);
            if span > 0. {
                let t = ((y - self.picker_drag_offset - top - thumb / 2.) / span).clamp(0., 1.);
                self.offset = (t * (count - PICKER_ROWS) as f32).round() as usize;
            }
        }
    }

    pub(super) fn server_picker(&mut self, c: &Canvas, frame: Option<dropdown::Frame>) {
        let (w, h) = self.size();
        let base = self.hits.len();
        self.hits.push((Rect(0., 71., w, h - 71.), Act::Dismiss));
        let (list, offset, query) = self
            .popup
            .as_ref()
            .and_then(|p| p.snapshot.clone())
            .unwrap_or_else(|| (self.picker_items(), self.offset, String::new()));
        let count = list.len();
        let favorites = list.iter().take_while(|i| self.favs.contains(i)).count();
        let Rect(x, y, width, _) = self.picker_rect();
        let scroll = count > PICKER_ROWS;
        let height = picker_height(count, favorites);
        let panel = Rect(x, y, width, height);
        let band = self.menu_band(frame, panel);
        let clip = if let Some(f) = frame {
            let anchor = self.server_rect(c.width(&self.title(self.selected), 15., true));
            let shape = f.shape(anchor, panel);
            f.shell(c, shape, band);
            self.server_button(c, Some((shape, f)));
            let top = y - 5.;
            Rect(
                shape.0,
                top,
                shape.2,
                (shape.1 + shape.3 - top - 1.).max(0.),
            )
        } else {
            c.menu_shadow(panel, 13., 1.);
            c.rounded(panel.shrink(-1.), 14., c.line);
            c.rounded(panel, 13., c.card);
            panel
        };
        let edge = clip.1 + clip.3;
        let search = frame.map_or(1., |f| f.row(0, y + SEARCH_HEIGHT, edge));
        self.picker_ready = self.picker && search >= 1. && clip.3 >= SEARCH_HEIGHT;
        if clip.3 <= 1. || search <= 0. {
            if !self.picker {
                self.hits.truncate(base + 1);
            }
            return;
        }
        c.clipped(clip, || {
            if self.picker {
                self.field(c);
            } else {
                c.arc(x + 20., y + 19., 5.8, 0., 360., 1.6, c.muted);
                c.stroke(&[(x + 24., y + 23.), (x + 28., y + 27.)], 1.6, c.muted);
                c.text(
                    if query.is_empty() {
                        "Поиск"
                    } else {
                        &query
                    },
                    Rect(x + 41., y, width - 78., 40.),
                    14.,
                    false,
                    c.muted,
                    0,
                );
            }
            c.rounded(Rect(x, y + SEARCH_HEIGHT - 3., width, 1.), 0., c.line);
            if search < 1. {
                c.rounded(
                    Rect(x, y, width, SEARCH_HEIGHT),
                    0.,
                    crate::paint::fade(c.card, ((1. - search) * 255.) as u32),
                );
            }
            let mut top = y + SEARCH_HEIGHT;
            if count == 0 && frame.is_none_or(|f| f.row(1, top + PICKER_ROW, edge) > 0.99) {
                c.center(
                    "Ничего не найдено",
                    Rect(x, top, width, PICKER_ROW),
                    13.,
                    false,
                    c.muted,
                );
            }
            let mut last = None;
            for (index, i) in list.into_iter().skip(offset).take(PICKER_ROWS).enumerate() {
                let starred = self.favs.contains(&i);
                let group = !scroll && favorites > 0 && last != Some(starred);
                let row_bottom = top + PICKER_ROW + if group { GROUP_HEIGHT } else { 0. };
                let reveal = frame.map_or(1., |f| f.row(index + 1, row_bottom, edge));
                if reveal <= 0. {
                    break;
                }
                let start = top;
                if group {
                    let label = if starred {
                        "Избранное"
                    } else {
                        "Другие серверы"
                    };
                    c.text(
                        label,
                        Rect(x + 14., top, width - 28., GROUP_HEIGHT),
                        12.,
                        false,
                        c.muted,
                        0,
                    );
                    top += GROUP_HEIGHT;
                    last = Some(starred);
                }
                let mid = top + PICKER_ROW / 2.;
                let right = x + width - if scroll { 12. } else { 6. };
                let row = Rect(x + 6., top, right - x - 6., PICKER_ROW);
                let chosen = self.selected == i;
                if chosen && band.is_none() {
                    c.rounded(row, 7., c.hi);
                }
                self.badge(
                    c,
                    i,
                    (x + 24., mid),
                    10.,
                    if chosen { c.ink } else { c.bg },
                    if chosen { c.bg } else { c.muted },
                );
                let room = right - x - if chosen { 105. } else { 82. };
                let source = self.sources.label(&self.items()[i]);
                if source.is_empty() {
                    c.text(
                        &self.title(i),
                        Rect(x + 43., top, room, PICKER_ROW),
                        14.,
                        false,
                        c.ink,
                        0,
                    );
                } else {
                    c.text(
                        &self.title(i),
                        Rect(x + 43., top, room, 18.),
                        13.,
                        true,
                        c.ink,
                        0,
                    );
                    c.text(
                        &source,
                        Rect(x + 43., top + 17., room, 16.),
                        11.,
                        false,
                        c.muted,
                        0,
                    );
                }
                if chosen {
                    let cx = right - 48.;
                    c.stroke(
                        &[(cx - 4., mid), (cx - 1., mid + 3.), (cx + 5., mid - 3.)],
                        1.6,
                        c.ink,
                    );
                }
                if reveal > 0.65 {
                    let spread = band
                        .filter(|b| (b.mid - mid).abs() <= PICKER_ROW / 2.)
                        .map_or(0., |b| b.reach + 6.);
                    self.hits.push((
                        Rect(row.0 - spread, row.1, row.2 + 2. * spread, row.3),
                        Act::Choose(i),
                    ));
                    self.hits.push((
                        Rect(right - 34., top, 34. + spread, PICKER_ROW),
                        Act::Star(i),
                    ));
                }
                c.star(right - 17., mid, 7., starred, c.muted);
                top += PICKER_ROW;
                if reveal < 1. {
                    c.rounded(
                        Rect(x + 1., start, width - 2., top - start),
                        0.,
                        crate::paint::fade(c.card, ((1. - reveal) * 255.) as u32),
                    );
                }
            }
            if scroll && frame.is_none_or(|f| f.reveal(2) > 0.7) {
                let (start, span, thumb) = self.scroll_geometry(count);
                let dy = span * offset as f32 / (count - PICKER_ROWS) as f32;
                c.rounded(
                    Rect(x + width - 7., start + dy, 3., thumb),
                    1.5,
                    mix(c.card, c.muted, 0.5),
                );
                self.hits.push((
                    Rect(x + width - 12., start, 12., span + thumb),
                    Act::ScrollPicker,
                ));
            }
        });
        if !self.picker {
            self.hits.truncate(base + 1);
        }
    }
    pub(super) fn mode_controls(
        &mut self,
        c: &Canvas,
        layout: Layout,
        frame: Option<dropdown::Frame>,
    ) {
        let mid = self.size().0 / 2.;
        let label = if let Some(core) = self.core.as_ref().filter(|_| self.mode == Mode::Local) {
            format!("127.0.0.1:{}", core.port)
        } else {
            self.mode.name().into()
        };
        let text = c.width(&label, 14., false).ceil();
        let idle = !self.active();
        let half = (text + if idle { 38. } else { 18. }).max(CONTROL_WIDTH / 2.);
        let y = layout.options + 8.;
        let mode = Rect(mid - half, y - 16., half - 4., 32.);
        let x = mid - 17. - text - if idle { 19. } else { 0. };
        let color = if self.choosing { c.ink } else { c.muted };
        c.text(
            &label,
            Rect(x, y - 12., text + 2., 24.),
            14.,
            false,
            color,
            0,
        );
        if idle {
            let arrow = x + text + 13.;
            let dir = frame.map_or(if self.choosing { -2. } else { 2. }, |f| 2. - 4. * f.turn);
            let check = self.confirmation(Menu::Mode);
            c.stroke(
                &[
                    (arrow - 4., y - dir * (1. - check)),
                    (arrow - check, y + dir + check * (3. - dir)),
                    (arrow + 4., y - dir + check * (dir - 3.)),
                ],
                1.4,
                color,
            );
        }
        c.rounded(Rect(mid - 0.5, y - 7., 1., 14.), 0., c.line);
        let muted = mix(c.muted, c.ink, self.heat(Act::Routes));
        let px = mid + 18.;
        crate::chrome::icon(c, crate::chrome::Icon::Routes, px + 5., y, muted);
        let count = self.rules.selected.len();
        let routes = if count > 0 && self.mode == Mode::Tun {
            format!("Маршруты · {count}")
        } else {
            "Маршруты".to_owned()
        };
        let width = c.width(&routes, 14., false).ceil() + 2.;
        c.text(
            &routes,
            Rect(px + 19., y - 12., width, 24.),
            14.,
            false,
            muted,
            0,
        );
        self.hits
            .push((Rect(mid + 4., y - 16., width + 40., 32.), Act::Routes));

        if self.choosing || frame.is_some() {
            self.mode_menu(c, layout.mode_rect(mid), mode, frame);
        }
        if idle {
            self.hits.push((mode, Act::Mode));
        }
    }

    fn mode_menu(&mut self, c: &Canvas, menu: Rect, button: Rect, frame: Option<dropdown::Frame>) {
        let (w, h) = self.size();
        let base = self.hits.len();
        self.hits.push((Rect(0., 71., w, h - 71.), Act::Dismiss));
        let Rect(x, y, _, height) = menu;
        let bottom = y + height;
        let compact = height == SMALL_MODE_HEIGHT;
        let step = if compact { 33. } else { MODE_ROW };
        let admin = height - 8. - MODES.len() as f32 * step;
        let band = self.menu_band(frame, menu);
        let clip = if let Some(f) = frame {
            let shape = f.shape(Rect(button.0, y, button.2, 0.), menu);
            if shape.3 < 1. {
                return;
            }
            f.shell(c, shape, band);
            Rect(shape.0, y + 1., shape.2, (shape.3 - 2.).max(0.))
        } else {
            c.menu_shadow(menu, 15., 1.);
            c.rounded(menu.shrink(-1.), 16., c.line);
            c.rounded(menu, 15., c.card);
            menu
        };
        let edge = clip.1 + clip.3;
        c.clipped(clip, || {
            for (i, (mode, detail)) in MODES.into_iter().enumerate() {
                let top = y + 4. + i as f32 * step;
                let reveal = frame.map_or(1., |f| f.row(i, top + step, edge));
                if reveal <= 0. {
                    continue;
                }
                let row = Rect(x + 5., top, MENU_WIDTH - 10., step);
                let tone = |color| mix(c.card, color, reveal);
                if self.mode == mode {
                    if band.is_none() {
                        c.rounded(row, 10., tone(c.hi));
                    }
                    c.check(
                        x + MENU_WIDTH - 24.,
                        top + step * 0.5,
                        8.,
                        tone(c.ink),
                        tone(c.bg),
                    );
                }
                c.text(
                    mode.name(),
                    Rect(
                        x + 16.,
                        top + if compact { 0. } else { 2. },
                        MENU_WIDTH - 56.,
                        17.,
                    ),
                    if compact { 13. } else { 14. },
                    true,
                    tone(c.ink),
                    0,
                );
                c.text(
                    detail,
                    Rect(x + 16., top + step - 17., MENU_WIDTH - 56., 14.),
                    if compact { 11.5 } else { 12. },
                    false,
                    tone(c.muted),
                    0,
                );
                if reveal > 0.65 {
                    let spread = band
                        .filter(|b| (b.mid - (top + step / 2.)).abs() <= step / 2.)
                        .map_or(0., |b| b.reach + 5.);
                    self.hits.push((
                        Rect(row.0 - spread, row.1, row.2 + spread * 2., row.3),
                        Act::SetMode(mode),
                    ));
                }
            }

            let reveal = frame.map_or(1., |f| f.row(MODES.len(), bottom - 5., edge));
            if reveal <= 0. {
                return;
            }
            let line = bottom - admin;
            let center = line + admin / 2.;
            let tone = |color| mix(c.card, color, reveal);
            c.rounded(Rect(x + 15., line, MENU_WIDTH - 30., 1.), 0., tone(c.line));
            let box_rect = Rect(x + 15., center - 8., 16., 16.);
            c.rounded(
                box_rect,
                4.,
                tone(if self.always_admin { c.ink } else { c.muted }),
            );
            if self.always_admin {
                c.stroke(
                    &[
                        (x + 19., center),
                        (x + 22., center + 3.),
                        (x + 27., center - 3.),
                    ],
                    1.7,
                    tone(c.bg),
                );
            } else {
                c.rounded(box_rect.shrink(1.5), 3., c.card);
            }
            c.text(
                if cfg!(feature = "arch-desktop") {
                    "Запрос прав через polkit"
                } else {
                    "Всегда от имени администратора"
                },
                Rect(x + 40., center - 16., MENU_WIDTH - 52., 17.),
                13.,
                true,
                tone(c.ink),
                0,
            );
            c.text(
                if cfg!(feature = "arch-desktop") {
                    "Для VPN и прямого доступа"
                } else {
                    "Со следующего запуска"
                },
                Rect(x + 40., center, MENU_WIDTH - 52., 14.),
                if compact { 11. } else { 12. },
                false,
                tone(c.muted),
                0,
            );
            if reveal > 0.65 {
                let spread = band.filter(|b| b.mid >= line).map_or(0., |b| b.reach + 5.);
                self.hits.push((
                    Rect(x + 5. - spread, line, MENU_WIDTH - 10. + 2. * spread, admin),
                    Act::AlwaysAdmin,
                ));
            }
        });
        if !self.choosing {
            self.hits.truncate(base + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flag_motion_stays_on_target_and_respects_reduced_motion() {
        let mut a = App::new();
        a.data = json!({"profiles":[{"country":"US"},{"country":"DE"}]});
        a.countries = Countries::new(&a.data);
        a.selected = 1;
        a.selection = Some((0, Instant::now()));
        a.motion = true;
        let previous = a.countries.get(0).unwrap().tile;
        assert_eq!(a.flag_motion(1, true).unwrap().0, Some(previous));
        assert!(a.flag_motion(0, true).is_none());
        assert!(a.selection_animating(0.));
        a.motion = false;
        assert!(a.flag_motion(1, true).is_none());
        assert!(!a.selection_animating(0.));
        a.motion = true;
        a.selection = Some((0, Instant::now() - Duration::from_secs(2)));
        assert!(!a.selection_animating(0.));
    }

    #[test]
    fn picker_filters_pages_and_closes_without_leaving_overview() {
        let mut a = App::new();
        a.data = json!({"profiles": (0..12).map(|i|json!({"label":format!("Node {i}")})).collect::<Vec<_>>()});
        a.countries = Countries::new(&a.data);
        a.selected = 8;
        a.favs = HashSet::from([3, 8]);
        a.action(Act::ShowServers);
        assert!(a.picker && a.searching());
        assert_eq!(a.page, 0);
        assert_eq!(a.picker_enter(), Act::Choose(3));
        assert_eq!(a.picker_items()[..2], [3, 8]);
        a.action(Act::Next);
        assert_eq!(a.offset, 5);
        let (top, span, thumb) = a.scroll_geometry(a.count());
        a.begin_picker_drag(top + span + thumb - 3.);
        assert_eq!(a.offset, 5);
        a.drag_picker(0.);
        assert_eq!(a.offset, 0);
        a.scroll(1);
        assert_eq!(a.picker_enter(), Act::Choose(8));
        a.action(Act::Prev);
        a.query = "node 8".into();
        assert_eq!(a.picker_enter(), Act::Choose(8));
        a.query = "missing".into();
        assert_eq!(a.picker_enter(), Act::Search);
        a.action(Act::Dismiss);
        assert!(!a.searching() && !a.filter && a.query.is_empty());
        assert_eq!(a.page, 0);
        a.action(Act::MoreServers);
        assert!(a.picker);
        a.action(Act::Settings);
        assert!(!a.searching());
        assert_eq!(a.page, 4);
    }

    #[test]
    fn plain_text_and_mode_choices_do_not_start_hover_animation() {
        let mut a = App::new();
        a.motion = true;
        for action in [
            Act::Exit,
            Act::AlwaysAdmin,
            Act::Mode,
            Act::SetMode(Mode::Tun),
            Act::AutoUpdates,
        ] {
            a.change_hover(Some(action));
            assert!(!a.animating());
            a.change_hover(None);
            assert!(!a.animating());
        }
    }

    #[test]
    fn overview_spacing_and_downward_menu_fit_both_windows() {
        let mut a = App::new();
        for small in [true, false] {
            a.small = small;
            let grid = Layout::new(small);
            let half = if small { 20. } else { 24. };
            assert_eq!(grid.timer - half - (grid.status + 28.), GAP);
            if small {
                assert_eq!(grid.server - (grid.timer + half), GAP);
                assert_eq!(grid.shortcuts - (grid.server + 40.), GAP);
            } else {
                assert_eq!(grid.shortcuts - (grid.timer + half), GAP);
            }
            assert_eq!(grid.connect - (grid.shortcuts + 40.), GAP);
            assert_eq!(grid.options - (grid.connect + 48.), GAP);
            let (w, h) = a.size();
            let menu = grid.mode_rect(w / 2.);
            assert!(menu.1 >= grid.options + 24.);
            assert!(menu.1 + menu.3 <= h - GAP);
            assert!(menu.1 < grid.metrics && menu.1 + menu.3 > grid.metrics);
            assert!(grid.metrics + 106. <= h - GAP);
        }
    }

    #[test]
    fn scrolled_list_has_no_extra_group_headers() {
        for n in [0, 1, 7, 23] {
            assert_eq!(picker_height(23, n), SEARCH_HEIGHT + 7. * PICKER_ROW + 8.);
        }
        assert_eq!(
            picker_height(1, 1),
            SEARCH_HEIGHT + GROUP_HEIGHT + PICKER_ROW + 8.
        );
    }
    #[test]
    fn server_picker_grows_with_the_name_and_stays_aligned() {
        let mut a = App::new();
        for mini in [false, true] {
            a.small = mini;
            let socket = a.server_rect(47.);
            let longer = a.server_rect(105.);
            let capped = a.server_rect(999.);
            assert_eq!(longer.2 - socket.2, 58.);
            assert_eq!(capped.2, if mini { 324. } else { PICKER_WIDTH });
            for r in [socket, longer, capped] {
                if mini {
                    assert_eq!(r.0 + r.2 / 2., a.size().0 / 2.);
                } else {
                    assert_eq!(r.0 + r.2, a.size().0 - 28.);
                }
                assert!(r.1 + r.3 < a.picker_rect().1);
            }
            assert!(a.picker_rect().1 + a.picker_rect().3 <= a.size().1 - 12.);
            assert!(a.quick_width() + 32. <= a.size().0);
            if !mini {
                assert!((a.size().0 + a.quick_width()) / 2. <= a.picker_rect().0 - 24.);
            }
        }
    }
}
