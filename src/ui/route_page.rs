use super::*;
use crate::{
    chrome::{self, Icon},
    routes::{Rules, CATALOG, CUSTOM, GROUPS, PRESETS, SELECTED},
};
use RouteAction::*;

pub const ROUTES: usize = 5;
const ICONS: [Icon; 6] = [
    Icon::Globe,
    Icon::Chat,
    Icon::Motion,
    Icon::Apps,
    Icon::Folder,
    Icon::Selected,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RouteAction {
    Only(bool),
    Group(usize),
    Templates,
    Categories,
    Preset(usize),
    Toggle(usize),
    All,
    Add,
    Browse,
    ConfirmAdd,
    Remove(usize),
    Save,
    Back,
}

#[derive(Default)]
pub(super) struct Editor {
    draft: Rules,
    group: usize,
    popup: Option<(RouteAction, Instant)>,
    adding: bool,
    pub(super) logos: Option<Flags>,
    pulse: Option<(usize, Instant)>,
    slide: Option<(f32, Instant)>,
}

impl Editor {
    fn mode_position(&self) -> f32 {
        let end = if self.draft.only { 0. } else { 1. };
        self.slide.map_or(end, |(from, time)| {
            let t = (time.elapsed().as_secs_f32() / 0.19).min(1.);
            from + (end - from) * t * t * (3. - 2. * t)
        })
    }

    fn items(&self, query: &str) -> Vec<usize> {
        self.draft.list(self.group, query)
    }

    fn count(&self, group: usize) -> usize {
        if group == SELECTED {
            return self.draft.selected.len();
        }
        self.draft
            .list(group, "")
            .into_iter()
            .filter(|&id| self.draft.checked(id))
            .count()
    }
}

impl App {
    pub(super) fn open_routes(&mut self) {
        if self.page == ROUTES {
            return;
        }
        self.editor = Editor {
            draft: self.rules.clone(),
            group: if self.rules.selected.is_empty() {
                0
            } else {
                SELECTED
            },
            logos: self.editor.logos.take(),
            ..Editor::default()
        };
        self.notice.clear();
        self.goto(ROUTES);
    }

    pub fn adding_route(&self) -> bool {
        self.page == ROUTES && self.editor.adding
    }
    pub(super) fn route_popup(&self) -> bool {
        self.editor.popup.is_some()
    }
    pub(super) fn close_route_popup(&mut self) {
        self.editor.popup = None;
    }

    fn route_columns(&self) -> usize {
        if self.size().0 >= 820. {
            2
        } else {
            1
        }
    }
    fn route_capacity(&self) -> usize {
        if self.route_columns() == 2 {
            12
        } else {
            5
        }
    }
    fn last_route_page(&self) -> usize {
        let cap = self.route_capacity();
        self.editor.items(&self.query).len().saturating_sub(1) / cap * cap
    }
    pub(super) fn scroll_routes(&mut self, d: i32) {
        if self.route_popup() || self.adding_route() {
            return;
        }
        self.offset = self
            .offset
            .saturating_add_signed(d as isize * self.route_capacity() as isize)
            .min(self.last_route_page());
    }

    fn show_route_list(&mut self, group: usize, adding: bool) {
        crate::transition::page(self, 0.16);
        self.editor.group = group;
        self.editor.adding = adding;
        self.editor.popup = None;
        self.editor.pulse = None;
        self.offset = 0;
        self.query.clear();
        self.hover = None;
        self.previous = None;
        unsafe {
            self.update_edit();
            if adding && !self.edit.is_null() {
                self.focus_search();
            }
        }
    }

    pub fn add_route(&mut self, raw: &str) {
        if !self.adding_route() {
            return;
        }
        match self.editor.draft.add(raw) {
            Ok(id) => {
                self.notice.clear();
                self.show_route_list(CUSTOM, false);
                self.offset = (id - CATALOG.len()) / self.route_capacity() * self.route_capacity();
                self.editor.pulse = Some((id, Instant::now()));
            }
            Err(msg) => self.notify(msg),
        }
    }

    fn routes_reconnect(&self) -> bool {
        self.active()
            && self.mode == Mode::Tun
            && (self.rules.selected != self.editor.draft.selected
                || self.rules.only != self.editor.draft.only)
    }

    pub(super) fn route_action(&mut self, action: RouteAction) {
        if self.page != ROUTES {
            return;
        }
        self.notice.clear();
        match action {
            Back if self.route_popup() => {
                self.editor.popup = None;
                unsafe {
                    self.update_edit();
                }
            }
            Back if self.adding_route() => self.show_route_list(self.editor.group, false),
            Back => self.goto(0),
            Templates | Categories => {
                self.editor.popup = Some((action, Instant::now()));
                unsafe {
                    self.update_edit();
                }
            }
            Only(value) => {
                let from = self.editor.mode_position();
                self.editor.slide = self.motion.then(|| (from, Instant::now()));
                self.editor.draft.only = value;
            }
            Preset(i) => {
                self.editor.slide = None;
                self.editor.draft.preset(i);
                self.show_route_list(
                    if self.editor.draft.selected.is_empty() {
                        0
                    } else {
                        SELECTED
                    },
                    false,
                );
            }
            Group(i) => self.show_route_list(i, false),
            Toggle(id) if id < self.editor.draft.len() => {
                let value = !self.editor.draft.checked(id);
                self.editor.draft.set(id, value);
                self.editor.pulse = Some((id, Instant::now()));
                self.offset = self.offset.min(self.last_route_page());
            }
            Toggle(_) => (),
            All => {
                let items = self.editor.items(&self.query);
                let check = items.iter().any(|&id| !self.editor.draft.checked(id));
                for id in items {
                    self.editor.draft.set(id, check);
                }
                self.offset = self.offset.min(self.last_route_page());
            }
            Remove(id) => {
                self.editor.draft.remove(id);
                self.editor.pulse = None;
                self.offset = self.offset.min(self.last_route_page());
            }
            Add => self.show_route_list(self.editor.group, true),
            Browse => unsafe {
                PostMessageW(self.hwnd, crate::WM_BROWSE_ROUTE, 0, 0);
            },
            ConfirmAdd => self.add_route(&self.query.clone()),
            Save => {
                if self.editor.draft.only && self.editor.draft.selected.is_empty() {
                    self.notify("Выберите хотя бы одно приложение или сервис");
                    return;
                }
                let reconnect = self.routes_reconnect();
                let previous = std::mem::replace(&mut self.rules, self.editor.draft.clone());
                if !self.remember() {
                    self.rules = previous;
                    return;
                }
                self.goto(0);
                if reconnect {
                    self.connect();
                } else if self.mode != Mode::Tun {
                    self.notify("Маршруты сохранены для режима VPN (TUN)");
                }
            }
        }
    }

    fn wave_age(&self, id: usize) -> f32 {
        if !self.motion {
            return 2.;
        }
        let mut age = if self.hover == Some(Act::Route(Toggle(id))) {
            self.hover_at.elapsed().as_secs_f32()
        } else {
            2.
        };
        if let Some((i, time)) = self.editor.pulse {
            if id == i {
                age = age.min(time.elapsed().as_secs_f32());
            }
        }
        age
    }

    pub(super) fn route_animating(&self, extra: f32) -> bool {
        self.page == ROUTES
            && self.motion
            && (self
                .editor
                .popup
                .is_some_and(|(_, time)| time.elapsed().as_secs_f32() < 0.24 + extra)
                || self
                    .editor
                    .slide
                    .is_some_and(|(_, time)| time.elapsed().as_secs_f32() < 0.19 + extra)
                || self
                    .editor
                    .pulse
                    .is_some_and(|(_, time)| time.elapsed().as_secs_f32() < 0.92 + extra)
                || matches!(self.hover, Some(Act::Route(Toggle(_))))
                    && self.hover_at.elapsed().as_secs_f32() < 0.92 + extra)
    }

    fn route_pad(&self) -> f32 {
        self.responsive(16., 28.)
    }
    pub(super) fn route_field(&self) -> Rect {
        let w = self.size().0;
        if self.adding_route() {
            let width = (w - 2. * self.route_pad()).min(490.);
            return Rect((w - width) * 0.5, self.responsive(201., 224.), width, 44.);
        }
        let x = if self.route_columns() == 2 {
            254.
        } else {
            self.route_pad() + 193.
        };
        Rect(
            x,
            if self.route_columns() == 2 {
                195.
            } else {
                207.
            },
            w - x - self.route_pad() - if self.route_columns() == 2 { 206. } else { 0. },
            38.,
        )
    }

    fn route_toolbar(&mut self, c: &Canvas) {
        let (w, _) = self.size();
        let pad = self.route_pad();
        let y = self.responsive(86., 78.);
        let right = w - pad;
        c.text(
            "Маршруты",
            Rect(pad, y, right - pad - 233., 35.),
            self.responsive(22., 27.),
            true,
            c.ink,
            0,
        );
        for (kind, label, x) in [
            (Templates, "Шаблоны", right - 228.),
            (Add, "Добавить", right - 110.),
        ] {
            let a = Act::Route(kind);
            let r = Rect(x, y + 1., 110., 33.);
            let hot = self.heat(a);
            let open = self.editor.popup.is_some_and(|(k, _)| k == kind);
            c.elastic(
                r,
                16.5,
                mix(c.hi, c.ink, if open { 0.12 } else { hot * 0.06 }),
                self.flex(a) * 2.,
            );
            let cy = r.1 + r.3 * 0.5;
            if kind == Templates {
                chevron(c, x + 90., cy, open, c.muted);
            } else {
                c.stroke(&[(x + 14., cy), (x + 24., cy)], 1.6, c.ink);
                c.stroke(&[(x + 19., cy - 5.), (x + 19., cy + 5.)], 1.6, c.ink);
            }
            c.center(
                label,
                Rect(x + if kind == Add { 13. } else { -10. }, r.1, 110., r.3),
                13.,
                true,
                c.ink,
            );
            self.hits.push((r, a));
        }
        let row = Rect(
            pad,
            131.,
            if self.route_columns() == 2 {
                420.
            } else {
                right - pad
            },
            40.,
        );
        c.rounded(row, 14., c.card);
        let width = (row.2 - 8.) * 0.5;
        let cells = [true, false].map(|only| {
            (
                Act::Route(Only(only)),
                Rect(pad + 4. + if only { 0. } else { width }, 135., width, 32.),
            )
        });
        self.sweep(c, &cells, Act::Route(Only(self.editor.draft.only)));
        let pos = self.editor.mode_position();
        let slider = Rect(pad + 4. + pos * width, 135., width, 32.);
        c.rounded(slider, 10., c.ink);
        for (&(act, r), label) in cells.iter().zip(["Только выбранные", "Кроме выбранных"])
        {
            if r.0 != slider.0 {
                c.center(label, r, 13., true, mix(c.muted, c.ink, self.heat(act)));
            }
            if (r.0 - slider.0).abs() < width {
                c.clipped(slider, || c.center(label, r, 13., true, c.bg));
            }
            self.hits.push((r, act));
        }
        let helper = if !self.message().is_empty() {
            self.message()
        } else if self.editor.draft.zap.enabled && self.mode == Mode::Tun {
            if cfg!(feature = "arch-desktop") {
                "Сначала применяются настройки вкладки «Доступ»."
            } else {
                "Сначала применяются настройки вкладки «Запрет»."
            }
        } else if self.editor.draft.only && self.editor.draft.selected.is_empty() {
            "Выберите, что пойдёт через VPN. Остальное напрямую."
        } else if self.mode != Mode::Tun && self.editor.draft.only {
            "Только в TUN. Выбранные через VPN, остальные напрямую."
        } else if self.mode != Mode::Tun {
            "Только в TUN. Выбранные напрямую, остальные через VPN."
        } else if self.editor.draft.only {
            "Только выбранные через VPN. Остальные напрямую."
        } else if self.editor.draft.selected.is_empty() {
            "Всё через VPN. Выберите, что пустить напрямую."
        } else {
            "Выбранные напрямую. Остальные через VPN."
        };
        let full = self.route_columns() == 2;
        let r = if full {
            Rect(pad + 442., 131., right - pad - 442., 40.)
        } else {
            Rect(pad, 174., right - pad, 24.)
        };
        c.text(
            helper,
            r,
            self.responsive(12., 13.),
            false,
            if self.message().is_empty() {
                c.muted
            } else {
                0xffef6966
            },
            0,
        );
    }

    fn route_group(&mut self, c: &Canvas, group: usize, r: Rect, dropdown: bool) {
        let a = Act::Route(Group(group));
        let current = group == self.editor.group && self.query.trim().is_empty();
        let hot = self.heat(a);
        let bg = if dropdown { c.card } else { c.bg };
        let fg = if current {
            c.ink
        } else {
            mix(c.muted, c.ink, hot)
        };
        if !(dropdown && self.flex(a) > 0. && self.hover == Some(a)) {
            c.elastic(
                r,
                11.,
                mix(
                    if current { c.hi } else { bg },
                    if current { c.ink } else { c.hi },
                    if current { hot * 0.05 } else { hot },
                ),
                self.flex(a) * 2.,
            );
        }
        let mid = r.1 + r.3 * 0.5;
        chrome::icon(c, ICONS[group], r.0 + 21., mid, fg);
        c.text(
            GROUPS[group],
            Rect(r.0 + 39., r.1, r.2 - 78., r.3),
            13.5,
            true,
            fg,
            0,
        );
        let n = self.editor.count(group);
        if n > 0 {
            c.text(
                &n.to_string(),
                Rect(r.0 + r.2 - 43., r.1, 29., r.3),
                12.,
                true,
                fg,
                2,
            );
        }
        self.hits.push((r, a));
    }

    fn route_filters(&mut self, c: &Canvas, ids: &[usize]) {
        let pad = self.route_pad();
        let right = self.size().0 - pad;
        let full = self.route_columns() == 2;
        if full {
            for group in 0..GROUPS.len() {
                let extra = if group == SELECTED { 20. } else { 0. };
                self.route_group(
                    c,
                    group,
                    Rect(pad, 195. + group as f32 * 46. + extra, 197., 42.),
                    false,
                );
            }
            c.rounded(Rect(pad + 9., 432., 179., 1.), 0., c.line);
        } else {
            let r = Rect(pad, 207., 183., 38.);
            let a = Act::Route(Categories);
            let g = self.editor.group;
            c.elastic(r, 13., mix(c.card, c.hi, self.heat(a)), self.flex(a) * 2.);
            let searching = !self.query.trim().is_empty();
            chrome::icon(
                c,
                if searching { Icon::Apps } else { ICONS[g] },
                pad + 20.,
                226.,
                c.muted,
            );
            c.text(
                if searching {
                    "Все разделы"
                } else {
                    GROUPS[g]
                },
                Rect(pad + 37., 207., 119., 38.),
                13.,
                true,
                c.ink,
                0,
            );
            chevron(
                c,
                pad + 164.,
                226.,
                matches!(self.editor.popup, Some((Categories, _))),
                c.muted,
            );
            self.hits.push((r, a));
        }
        self.field(c);
        if ids.is_empty() {
            return;
        }
        let y = if full { 195. } else { 247. };
        let h = if full { 38. } else { 36. };
        let pages = ids.len().div_ceil(self.route_capacity());
        let index = self.offset / self.route_capacity();
        let left = if full {
            right - if pages > 1 { 196. } else { 120. }
        } else {
            pad + 2.
        };
        let all = ids.iter().all(|&id| self.editor.draft.checked(id));
        let a = Act::Route(All);
        let r = Rect(left, y, if full && pages > 1 { 99. } else { 120. }, h);
        let mut bulk = if all {
            "Снять все".to_string()
        } else {
            "Выбрать все".to_string()
        };
        if !full || pages == 1 {
            bulk.push_str(&format!(" ({})", ids.len()));
        }
        c.text(
            &bulk,
            r,
            12.5,
            true,
            mix(c.muted, c.ink, self.heat(a)),
            if full && pages == 1 { 2 } else { 0 },
        );
        self.hits.push((r, a));
        if pages > 1 {
            c.center(
                &format!("{} / {}", index + 1, pages),
                Rect(right - 70., y, 44., h),
                12.,
                false,
                c.muted,
            );
            for (prev, enabled) in [(true, index > 0), (false, index + 1 < pages)] {
                let act = if prev { Act::Prev } else { Act::Next };
                let x = right - if prev { 82. } else { 12. };
                let cy = y + h / 2.;
                let d = if prev { -2. } else { 2. };
                let color = if enabled {
                    mix(c.muted, c.ink, self.heat(act))
                } else {
                    mix(c.bg, c.muted, 0.28)
                };
                c.stroke(
                    &[(x - d, cy - 4.), (x + d, cy), (x - d, cy + 4.)],
                    1.5,
                    color,
                );
                if enabled {
                    self.hits.push((Rect(x - 13., y, 26., h), act));
                }
            }
        }
    }

    fn route_row(&mut self, c: &Canvas, id: usize, r: Rect) {
        let a = Act::Route(Toggle(id));
        let chosen = self.editor.draft.checked(id);
        let hot = self.heat(a);
        let mid = r.1 + r.3 * 0.5;
        let right = r.0 + r.2;
        let base = if chosen { c.hi } else { c.card };
        c.elastic(r, 13., mix(base, c.ink, hot * 0.065), self.flex(a) * 2.8);
        self.hits.push((r, a));
        let age = self.wave_age(id);
        let cx = r.0 + 25.;
        let (title, details, check_x) = if let Some(item) = CATALOG.get(id) {
            if let Some(logos) = &self.editor.logos {
                if age < 0.92 {
                    logos.wave(c, id, None, (cx, mid), 12., age);
                } else {
                    logos.draw(c, id, cx, mid, 12.);
                }
            }
            let detail = match item.id {
                "opera" => "opera.exe · Opera",
                "opera-gx" => "opera.exe · Opera GX",
                "yandex" => "browser.exe · YandexBrowser",
                "zenbrowser" => "zen.exe · zen-browser.exe",
                _ => item.domains.split_whitespace().next().unwrap_or(item.names),
            };
            let detail = if cfg!(feature = "arch-desktop") {
                item.domains
                    .split_whitespace()
                    .next()
                    .unwrap_or("Приложение Linux")
            } else {
                detail
            };
            (item.title, detail, right - 24.)
        } else {
            let key = self.editor.draft.key(id);
            let path = key.contains('\\') || key.starts_with('/');
            chrome::icon(
                c,
                if path { Icon::Folder } else { Icon::Globe },
                cx,
                mid,
                c.muted,
            );
            let remove = Act::Route(Remove(id));
            let x = right - 19.;
            chrome::icon(
                c,
                Icon::Close,
                x,
                mid,
                mix(c.muted, c.ink, self.heat(remove)),
            );
            self.hits.push((Rect(right - 35., r.1, 35., r.3), remove));
            if path {
                (key.rsplit('\\').next().unwrap_or(key), key, right - 52.)
            } else {
                (key, "Домен и поддомены", right - 52.)
            }
        };
        let tx = r.0 + 49.;
        let width = check_x - tx - 20.;
        c.text(title, Rect(tx, mid - 17., width, 18.), 13.5, true, c.ink, 0);
        c.text(
            details,
            Rect(tx, mid + 1., width, 16.),
            11.5,
            false,
            c.muted,
            0,
        );
        if chosen {
            let t = self
                .editor
                .pulse
                .filter(|(i, _)| id == *i && self.motion)
                .map_or(1., |(_, at)| (at.elapsed().as_secs_f32() / 0.26).min(1.));
            c.check(
                check_x,
                mid,
                9. + (std::f32::consts::PI * t).sin() * 1.7,
                c.ink,
                c.bg,
            );
        } else {
            c.arc(
                check_x,
                mid,
                8.35,
                0.,
                360.,
                1.4,
                mix(c.card, c.muted, 0.43 + hot * 0.48),
            );
        }
    }

    fn route_menu(&mut self, c: &Canvas, kind: RouteAction, at: Instant) {
        let (w, h) = self.size();
        let pad = self.route_pad();
        let templates = kind == Templates;
        let (x, y, width, row, rows) = if templates {
            (
                w - pad - 346.,
                self.responsive(128., 120.),
                346.,
                52.,
                PRESETS.len(),
            )
        } else {
            (pad, 252., 232., 42., GROUPS.len())
        };
        let time = if self.motion {
            at.elapsed().as_secs_f32() * if self.experimental { 1. } else { 1.5 }
        } else {
            1.
        };
        let frame = dropdown::Frame::at(time, true, [0.; 4]);
        let panel = Rect(x, y, width, 12. + row * rows as f32);
        let shape = frame.shape(
            Rect(
                x + if templates { 118. } else { 0. },
                y,
                if templates { 110. } else { 183. },
                0.,
            ),
            panel,
        );
        self.hits
            .push((Rect(0., 71., w, h - 71.), Act::Route(Back)));
        if shape.3 < 2. {
            return;
        }
        let band = (0..rows).find_map(|i| {
            let action = Act::Route(if templates { Preset(i) } else { Group(i) });
            let heat = self.flex(action);
            (heat > 0. && self.hover == Some(action) && time > 0.21).then_some(
                crate::paint::MenuBand {
                    mid: y + 6. + (i as f32 + 0.5) * row,
                    height: row - 2.,
                    reach: 7. * heat,
                    alpha: heat,
                },
            )
        });
        frame.shell(c, shape, band);
        for i in 0..rows {
            let r = Rect(x + 6., y + 6. + i as f32 * row, width - 12., row - 2.);
            let opacity = frame.row(i, r.1 + r.3, shape.1 + shape.3);
            if opacity <= 0. || r.1 + r.3 > shape.1 + shape.3 {
                continue;
            }
            if templates {
                let a = Act::Route(Preset(i));
                let hot = self.heat(a);
                if band.is_none() {
                    c.rounded(r, 10., mix(c.card, c.hi, hot));
                }
                c.text(
                    PRESETS[i].0,
                    Rect(r.0 + 12., r.1 + 5., r.2 - 24., 21.),
                    14.,
                    true,
                    c.ink,
                    0,
                );
                c.text(
                    PRESETS[i].1,
                    Rect(r.0 + 12., r.1 + 25., r.2 - 24., 20.),
                    12.,
                    false,
                    c.muted,
                    0,
                );
                self.hits.push((r, a));
            } else {
                self.route_group(c, i, r, true);
            }
            if opacity < 1. {
                c.rounded(
                    r,
                    10.,
                    crate::paint::fade(c.card, ((1. - opacity) * 255.) as u32),
                );
            }
        }
    }

    fn route_footer(&mut self, c: &Canvas) {
        let (w, h) = self.size();
        let pad = self.route_pad();
        let y = h - 54.;
        let reconnect = self.routes_reconnect();
        let sw = if reconnect { 155. } else { 120. };
        let right = w - pad;
        c.rounded(Rect(pad, y - 13., w - 2. * pad, 1.), 0., c.line);
        let a = Act::Route(Group(SELECTED));
        let r = Rect(pad, y, w - 2. * pad - sw - 112., 36.);
        let n = self.editor.draft.selected.len();
        let text = if n == 0 && !self.editor.draft.only {
            if self.editor.draft.zap.enabled {
                if cfg!(feature = "arch-desktop") {
                    "С учётом доступа"
                } else {
                    "С учётом «Запрета»"
                }
            } else {
                "Всё через VPN"
            }
            .to_string()
        } else {
            format!("Выбрано  {n}")
        };
        let shade = mix(c.muted, c.ink, self.heat(a));
        if n > 0 {
            chrome::icon(c, Icon::Selected, pad + 9., y + 18., shade);
            c.text(
                &text,
                Rect(pad + 24., y, r.2 - 16., 36.),
                13.,
                true,
                shade,
                0,
            );
            self.hits.push((r, a));
        } else {
            c.text(&text, r, 13., true, shade, 0);
        }
        self.button(
            c,
            Rect(right - sw - 100., y, 90., 36.),
            Act::Route(Back),
            "Отмена",
            true,
            false,
            13.,
        );
        let rect = Rect(right - sw, y, sw, 36.);
        if self.editor.draft.only && n == 0 {
            c.rounded(rect, 18., c.card);
            c.center("Сохранить", rect, 13., true, c.muted);
        } else {
            self.button(
                c,
                rect,
                Act::Route(Save),
                if reconnect {
                    "Переподключить"
                } else {
                    "Сохранить"
                },
                true,
                true,
                13.,
            );
        }
    }

    fn route_add_page(&mut self, c: &Canvas) {
        let r = self.route_field();
        let (x, y, width) = (r.0, r.1, r.2);
        c.text(
            "Добавить правило",
            Rect(x, y - 86., width, 35.),
            self.responsive(22., 27.),
            true,
            c.ink,
            0,
        );
        c.text(
            if self.editor.draft.only {
                "Выбранное будет идти через VPN"
            } else {
                "Выбранное будет идти напрямую"
            },
            Rect(x, y - 47., width, 26.),
            14.,
            false,
            c.muted,
            0,
        );
        self.field(c);
        c.text(
            self.message(),
            Rect(x, y + 47., width, 26.),
            12.,
            false,
            0xffef6966,
            0,
        );
        for (i, (icon, title, sub)) in [
            (
                Icon::Folder,
                "Программа",
                if cfg!(feature = "arch-desktop") {
                    "Укажите путь Linux, например /usr/bin/firefox."
                } else {
                    "Выберите файл EXE или вставьте полный путь к нему."
                },
            ),
            (
                Icon::Terminal,
                "PID процесса",
                if cfg!(feature = "arch-desktop") {
                    "Введите PID Linux. Panel сохранит путь из /proc."
                } else {
                    "Введите PID из диспетчера задач. Panel запомнит EXE."
                },
            ),
            (
                Icon::Globe,
                "Сайт",
                "Например, example.com. Поддомены тоже включены.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let top = y + 85. + i as f32 * 59.;
            chrome::icon(c, icon, x + 11., top + 20., c.muted);
            c.text(
                title,
                Rect(x + 36., top, width - 36., 19.),
                14.,
                true,
                c.ink,
                0,
            );
            c.text(
                sub,
                Rect(x + 36., top + 20., width - 36., 20.),
                12.,
                false,
                c.muted,
                0,
            );
        }
        let bottom = y + 291.;
        self.button(
            c,
            Rect(x, bottom, 144., 36.),
            Act::Route(Browse),
            if cfg!(feature = "arch-desktop") {
                "Выбрать файл"
            } else {
                "Выбрать EXE"
            },
            true,
            false,
            13.,
        );
        self.button(
            c,
            Rect(x + width - 213., bottom, 92., 36.),
            Act::Route(Back),
            "Отмена",
            true,
            false,
            13.,
        );
        self.button(
            c,
            Rect(x + width - 111., bottom, 111., 36.),
            Act::Route(ConfirmAdd),
            "Добавить",
            true,
            true,
            13.,
        );
    }

    pub(super) fn routes_page(&mut self, c: &Canvas) {
        if self.adding_route() {
            self.route_add_page(c);
            return;
        }
        if self.editor.logos.is_none() {
            self.editor.logos = Flags::logos();
        }
        self.route_toolbar(c);
        let ids = self.editor.items(&self.query);
        self.route_filters(c, &ids);
        let (w, h) = self.size();
        let cols = self.route_columns();
        let pad = self.route_pad();
        let left = if cols == 2 { 254. } else { pad };
        let top = if cols == 2 { 248. } else { 283. };
        let rows = if cols == 2 && (ids.len() > 10 || self.editor.group == SELECTED) {
            6.
        } else {
            5.
        };
        let step = (h - 74. - top) / rows;
        let width = (w - pad - left + 10.) / cols as f32;
        let offset = self
            .offset
            .min(ids.len().saturating_sub(1) / self.route_capacity() * self.route_capacity());
        for (i, &id) in ids
            .iter()
            .skip(offset)
            .take(self.route_capacity())
            .enumerate()
        {
            let r = Rect(
                left + (i % cols) as f32 * width,
                top + (i / cols) as f32 * step,
                width - 10.,
                step - 5.,
            );
            self.route_row(c, id, r);
        }
        if ids.is_empty() {
            let (title, action, label) = if !self.query.trim().is_empty() {
                ("Ничего не найдено", Act::Clear, "Очистить поиск")
            } else if self.editor.group == CUSTOM {
                (
                    "Свои приложения и сайты",
                    Act::Route(Add),
                    "Добавить правило",
                )
            } else {
                (
                    "Пока ничего не выбрано",
                    Act::Route(Categories),
                    "Выбрать раздел",
                )
            };
            let mid = (top + h - 74.) * 0.5;
            c.center(
                title,
                Rect(left, mid - 39., w - pad - left, 25.),
                15.,
                true,
                c.ink,
            );
            self.button(
                c,
                Rect((left + w - pad) * 0.5 - 85., mid + 4., 170., 35.),
                action,
                label,
                true,
                false,
                13.,
            );
        }
        self.route_footer(c);
        if let Some((kind, at)) = self.editor.popup {
            self.route_menu(c, kind, at);
        }
    }
}

fn chevron(c: &Canvas, x: f32, y: f32, open: bool, color: u32) {
    let d = if open { -2. } else { 2. };
    c.stroke(&[(x - 4., y - d), (x, y + d), (x + 4., y - d)], 1.5, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drafts_cancel_save_and_reopen() {
        let mut a = App::new();
        a.mode = Mode::Tun;
        a.action(Act::Routes);
        assert!(a.searching());
        a.action(Act::Route(Templates));
        assert!(!a.searching());
        a.action(Act::Cancel);
        assert!(a.searching());
        a.action(Act::Route(Preset(0)));
        assert_eq!(a.editor.group, SELECTED);
        assert_eq!(a.editor.draft.selected.len(), 11);
        assert!(a.rules.selected.is_empty());
        a.action(Act::Cancel);
        assert_eq!(a.page, 0);
        a.action(Act::Routes);
        assert_eq!(a.editor.draft, Rules::default());
        a.action(Act::Route(Only(true)));
        a.action(Act::Route(Save));
        assert_eq!(a.page, ROUTES);
        a.action(Act::Route(Add));
        a.query = "test.example".into();
        a.action(Act::Route(ConfirmAdd));
        assert!(!a.adding_route());
        assert_eq!(a.editor.group, CUSTOM);
        assert!(a.query.is_empty());
        a.action(Act::Route(Save));
        assert_eq!(a.page, 0);
        let mut b = App::new();
        b.action(Act::Routes);
        assert!(b.editor.draft.only);
        assert!(b.editor.draft.selected.contains("test.example"));
        b.action(Act::Route(Remove(CATALOG.len())));
        assert!(b.editor.draft.custom.is_empty());
        b.action(Act::Cancel);
        assert_eq!(b.rules, a.rules);
    }
    #[test]
    fn categories_search_and_bulk_selection_work_across_pages() {
        let mut a = App::new();
        a.small = true;
        a.action(Act::Routes);
        a.action(Act::Next);
        assert_eq!(a.offset, 5);
        a.action(Act::Route(All));
        assert_eq!(a.editor.draft.selected.len(), 10);
        a.action(Act::Route(Group(SELECTED)));
        a.action(Act::Next);
        a.action(Act::Route(All));
        assert_eq!(a.offset, 0);
        assert!(a.editor.draft.selected.is_empty());
        a.query = "youtube".into();
        a.action(Act::Route(All));
        assert_eq!(a.editor.draft.selected.len(), 1);
        assert!(a.editor.draft.selected.contains("youtube"));
        a.action(Act::Route(Only(true)));
        assert!(a.editor.draft.selected.contains("youtube"));
        a.action(Act::Route(Group(0)));
        assert_eq!(a.editor.items(&a.query).len(), 10);
        a.action(Act::Tab(1));
        assert!(a.rules.selected.is_empty());
    }
}
