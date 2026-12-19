mod connection;
mod dropdown;
mod metrics;
mod session;
use dropdown::Menu;
mod overview;
mod ping;
mod route_page;
pub use route_page::{RouteAction, ROUTES};
mod settings;
mod transfer;
pub use transfer::{TransferAction, TRANSFER};
mod sources;
mod toolbar;
mod zapret_page;
pub const ZAPRET: usize = 6;
const TAB_TIME: f32 = 0.29;
use crate::{
    country::Countries,
    engine::{self, Core, Mode, Sample},
    journal::Journal,
    paint::{mix, Canvas, Flags, Rect},
    profiles::{self, R},
    tray::{self, Tray},
    updates::{self, Updates},
};
use serde_json::{json, Value};
use std::{
    collections::{HashSet, VecDeque},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Controls::*, Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
    },
};

pub enum Event {
    Started(R<Core>),
    Standalone(R<crate::zapret::Standalone>),
    Imported(R<Value>),
    Stopped(R<()>),
}
pub fn search_hint(small: bool) -> windows_sys::core::PCWSTR {
    if small {
        w!("Поиск")
    } else {
        w!("Поиск по названию или стране")
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Tab(usize),
    Source(Option<usize>),
    SourcePage(usize),
    ShowServers,
    MoreServers,
    ScrollPicker,
    Theme,
    Console,
    Settings,
    Transfer(TransferAction),
    Tray,
    AutoUpdates,
    Experimental,
    Debug,
    LogsFolder,
    CheckUpdates,
    Download,
    Changes,
    DismissUpdate,
    UpdateDetails,
    Exit,
    Compact,
    Min,
    Close,
    Choose(usize),
    Star(usize),
    Filter(bool),
    Main,
    Mode,
    Routes,
    Kernel(engine::Kernel),
    ZapManual,
    ZapSwitch,
    ZapChoice(usize, bool),
    ZapSave,
    Route(RouteAction),
    SetMode(Mode),
    AlwaysAdmin,
    Search,
    Dismiss,
    Import,
    Submit,
    Refresh,
    Ping,
    Clear,
    Remove,
    Range(usize),
    Metric(usize),
    Prev,
    Next,
    Cancel,
}
pub struct App {
    pub buffer: Option<crate::BackBuffer>,
    pub transition: Option<crate::transition::Transition>,
    pub resize: Option<crate::transition::Resize>,
    pub viewport: Option<(f32, f32)>,
    journal: Journal,
    debug_enabled: bool,
    debug_frame: bool,
    debug_heartbeat: Instant,
    pub hwnd: HWND,
    pub edit: HWND,
    tips: HWND,
    pub font: HFONT,
    experimental: bool,
    popup: Option<dropdown::Motion>,
    edit_clipped: bool,
    picker_ready: bool,
    picker_focus: bool,
    pub scale: f32,
    pub dark: bool,
    pub small: bool,
    pub page: usize,
    pub hover: Option<Act>,
    previous: Option<Act>,
    hover_at: Instant,
    hover_start: [f32; 2],
    tab_from: Rect,
    tab_at: Instant,
    pub motion: bool,
    pub press: Option<Act>,
    pub hits: Vec<(Rect, Act)>,
    sources: sources::Sources,
    data: Value,
    selected: usize,
    selection: Option<(usize, Instant)>,
    favs: HashSet<usize>,
    mode: Mode,
    pub always_admin: bool,
    pub close_to_tray: bool,
    pub tray: Tray,
    updates: Updates,
    notified_version: String,
    pub flags: Option<Flags>,
    rules: crate::routes::Rules,
    transfer: transfer::Transfer,
    editor: route_page::Editor,
    kernel: engine::Kernel,
    standalone: Option<crate::zapret::Standalone>,
    resume_standalone: bool,
    starting_standalone: bool,
    zap_draft: crate::zapret::Settings,
    zap_motion: Option<(usize, Instant)>,
    countries: Countries,
    filter: bool,
    query: String,
    offset: usize,
    pub choosing: bool,
    pub picker: bool,
    picker_drag_offset: f32,
    busy: bool,
    cancel_start: Arc<AtomicBool>,
    progress: Option<connection::Progress>,
    clock: connection::Clock,
    verified: Option<session::Verified>,
    notice: String,
    notice_since: Instant,
    confirm: Option<Act>,
    paste_lines: usize,
    at: Instant,
    status_at: Instant,
    core: Option<Core>,
    serial: u64,
    delay: Option<u64>,
    pings: ping::Pings,
    test_failed: bool,
    history: VecDeque<[Option<f32>; 3]>,
    traffic_at: Option<Instant>,
    rate: [Option<f32>; 3],
    metric: usize,
    range: usize,
    events: (Sender<Event>, Receiver<Event>),
    samples: (Sender<Sample>, Receiver<Sample>),
    guard: bool,
}
impl App {
    pub fn new() -> Self {
        let mut notice = String::new();
        let data = profiles::load("profiles.dat").unwrap_or_else(|e| {
            notice = e.into();
            Value::Null
        });
        let prefs = profiles::load("preferences.dat").unwrap_or_default();
        let len = data["profiles"].as_array().map_or(0, Vec::len);
        let favs = prefs["favorites"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_u64().map(|n| n as usize))
            .filter(|&i| i < len)
            .collect();
        let selected =
            (prefs["selected"].as_u64().unwrap_or_default() as usize).min(len.saturating_sub(1));
        let small = prefs["small"].as_bool().unwrap_or(false);
        let dark = prefs["dark"].as_bool().unwrap_or(true);
        let mode = match prefs["mode"].as_str() {
            Some("tun") => Mode::Tun,
            Some("local") => Mode::Local,
            _ if cfg!(feature = "arch-desktop") => Mode::Tun,
            _ => Mode::Proxy,
        };
        let mut app = Self {
            buffer: None,
            transition: None,
            resize: None,
            viewport: None,
            journal: Journal::default(),
            debug_enabled: false,
            debug_frame: false,
            debug_heartbeat: Instant::now(),
            hwnd: null_mut(),
            edit: null_mut(),
            tips: null_mut(),
            font: null_mut(),
            popup: None,
            edit_clipped: false,
            picker_ready: false,
            picker_focus: false,
            experimental: prefs["experimental_animations"].as_bool().unwrap_or(false),
            scale: 1.,
            small,
            dark,
            page: 0,
            hover: None,
            previous: None,
            hover_at: Instant::now() - Duration::from_secs(2),
            hover_start: [0.; 2],
            tab_from: Rect::default(),
            tab_at: Instant::now() - Duration::from_secs(2),
            motion: false,
            press: None,
            hits: vec![],
            countries: Countries::new(&data),
            flags: None,
            rules: crate::routes::Rules::from_json(&prefs["routes"]),
            transfer: Default::default(),
            editor: route_page::Editor::default(),
            kernel: if prefs["engine"] == "Xray" {
                engine::Kernel::Xray
            } else {
                engine::Kernel::SingBox
            },
            standalone: None,
            resume_standalone: false,
            starting_standalone: false,
            zap_draft: Default::default(),
            zap_motion: None,
            sources: sources::Sources::from_data(&data),
            data,
            selected,
            selection: None,
            favs,
            mode,
            always_admin: cfg!(feature = "arch-desktop")
                || prefs["always_admin"].as_bool().unwrap_or(false),
            close_to_tray: prefs["close_to_tray"].as_bool().unwrap_or(false),
            tray: Tray::default(),
            updates: Updates::new(&prefs),
            notified_version: String::new(),
            filter: false,
            query: String::new(),
            offset: 0,
            choosing: false,
            picker: false,
            picker_drag_offset: 0.,
            busy: false,
            cancel_start: Arc::default(),
            progress: None,
            clock: connection::Clock::default(),
            verified: None,
            notice,
            notice_since: Instant::now(),
            confirm: None,
            paste_lines: 0,
            at: Instant::now(),
            status_at: Instant::now() - Duration::from_secs(2),
            core: None,
            serial: 0,
            delay: None,
            pings: ping::Pings::default(),
            test_failed: false,
            history: VecDeque::with_capacity(901),
            traffic_at: None,
            rate: [None; 3],
            metric: 0,
            range: 0,
            events: channel(),
            samples: channel(),
            guard: false,
        };
        if prefs["debug_enabled"] == true {
            match app.journal.debug().start() {
                Ok(()) => {
                    app.debug_enabled = true;
                    app.debug_state("app.start");
                }
                Err(e) => app.notify(e),
            }
        }
        app
    }
    pub fn size(&self) -> (f32, f32) {
        if let Some(viewport) = self.viewport {
            viewport
        } else if self.small {
            (432., 602.)
        } else {
            (1000., 648.)
        }
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Act> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.inside(x, y))
            .map(|(_, a)| *a)
    }
    fn items(&self) -> &[Value] {
        self.data["profiles"].as_array().map_or(&[], Vec::as_slice)
    }
    fn count(&self) -> usize {
        self.items().len()
    }
    pub fn header_only(&self) -> bool {
        !self.in_transition()
            && !self.zap_animating()
            && !self.route_animating(0.06)
            && !self.menu_animating(0.06)
            && !self.status_animating(0.06)
            && !self.clock_animating(0.06)
            && !self.selection_animating(0.06)
            && !self.traffic_animating(0.06)
            && !self.progress_animating()
            && self.hover.iter().chain(self.previous.iter()).all(|a| {
                matches!(
                    a,
                    Act::Tab(_)
                        | Act::Min
                        | Act::Close
                        | Act::Theme
                        | Act::Compact
                        | Act::Console
                        | Act::Settings
                )
            })
            && !(self.active()
                && self.page == 0
                && !self.small
                && self.at.elapsed().as_millis() < 1250)
    }
    pub fn animating(&self) -> bool {
        self.motion
            && (self.in_transition()
                || self.zap_animating()
                || self.route_animating(0.)
                || self.menu_animating(0.)
                || self.status_animating(0.)
                || self.clock_animating(0.)
                || self.selection_animating(0.)
                || self.traffic_animating(0.)
                || self.progress_animating()
                || self.hover_at.elapsed().as_millis() < 140
                || self.tab_from.2 > 0. && self.tab_at.elapsed().as_secs_f32() < TAB_TIME
                || (self.active()
                    && self.page == 0
                    && !self.small
                    && self.at.elapsed().as_millis() < 1200))
    }
    pub fn change_hover(&mut self, next: Option<Act>) {
        if next == self.hover {
            return;
        }
        self.hover_menu(next);
        // Reverse from what is on screen when crossing a control quickly.
        self.hover_start = [
            next.map_or(0., |a| self.heat(a)),
            self.hover.map_or(0., |a| self.heat(a)),
        ];
        let plain = |a| match a {
            Some(Act::Mode | Act::Exit | Act::SetMode(_)) => true,
            Some(
                Act::AlwaysAdmin | Act::Tray | Act::AutoUpdates | Act::Experimental | Act::Debug,
            ) => self.page != 4 || !self.experimental,
            _ => false,
        };
        let list_item = matches!(
            next,
            Some(Act::Choose(_) | Act::Star(_) | Act::Dismiss | Act::ScrollPicker)
        );
        if self.choosing
            || self.picker && list_item
            || plain(next)
            || plain(self.hover) && next.is_none()
        {
            self.previous = self.hover;
            self.hover = next;
            self.hover_at = Instant::now() - Duration::from_secs(1);
            return;
        }
        self.previous = self.hover;
        self.hover = next;
        self.hover_at = Instant::now();
    }
    fn heat(&self, act: Act) -> f32 {
        let t = if self.motion {
            (self.hover_at.elapsed().as_secs_f32() / 0.14).min(1.)
        } else {
            1.
        };
        let t = t * t * (3. - 2. * t);
        if self.hover == Some(act) {
            self.hover_start[0] + (1. - self.hover_start[0]) * t
        } else if self.previous == Some(act) {
            self.hover_start[1] * (1. - t)
        } else {
            0.
        }
    }
    fn flex(&self, act: Act) -> f32 {
        if !self.motion || !self.experimental {
            return 0.;
        }
        let related = match act {
            Act::Choose(i) => self.heat(Act::Star(i)),
            Act::Search => self.heat(Act::Clear),
            _ => 0.,
        };
        (self.heat(act) + related).min(1.)
    }
    // Interpolate one highlight while the labels and hit areas stay put.
    fn sweep(&self, c: &Canvas, cells: &[(Act, Rect)], selected: Act) {
        let (mut weight, mut left, mut width, mut visible) = (0., 0., 0., 0.);
        for &(act, r) in cells {
            let t = self.flex(act);
            weight += t;
            left += t * r.0;
            width += t * r.2;
            if act != selected {
                visible += t;
            }
        }
        if visible <= 0.001 {
            return;
        }
        let cell = cells[0].1;
        let rect = Rect(left / weight, cell.1, width / weight, cell.3);
        let t = visible.min(1.);
        let bend = dropdown::reach(t / weight);
        c.elastic(
            rect.shrink(2. - t),
            10.,
            crate::paint::fade(c.hi, (210. * t) as u32),
            3. * t * bend,
        );
    }
    fn tab_rect(&self, id: usize) -> Rect {
        if matches!(id, 4 | TRANSFER) {
            return self.tool_rect(3);
        }
        let slot = if id == ZAPRET { 3 } else { id };
        let (sx, sw) = [(10., 54.), (66., 68.), (136., 84.), (222., 58.)][slot];
        let (x, w) = [(18., 96.), (116., 110.), (228., 134.), (364., 96.)][slot];
        let (y, h) = self.tab_row();
        Rect(self.responsive(sx, x), y, self.responsive(sw, w), h)
    }
    fn indicator(&self) -> Rect {
        let end = self.tab_rect(self.page);
        let start = self.tab_from;
        if !self.motion || start.2 == 0. {
            return end;
        }
        let t = (self.tab_at.elapsed().as_secs_f32() / TAB_TIME).min(1.);
        let t = (1. - (std::f32::consts::PI * t).cos()) * 0.5;
        Rect(
            start.0 + (end.0 - start.0) * t,
            end.1,
            start.2 + (end.2 - start.2) * t,
            end.3,
        )
    }
    fn tabs(&mut self, c: &Canvas, register: bool) {
        let first = self.tab_rect(0);
        let active = match self.page {
            0..=2 | 4 | ZAPRET | TRANSFER => Some(self.indicator()),
            _ => None,
        };
        c.tab_strip(self.size().0, first.1 + first.3, active);
        for (i, s) in [
            (0, "Обзор"),
            (1, "Серверы"),
            (2, "Статистика"),
            (
                ZAPRET,
                if cfg!(feature = "arch-desktop") {
                    "Доступ"
                } else {
                    "Запрет"
                },
            ),
        ] {
            let r = self.tab_rect(i);
            let col = if self.page == i {
                c.ink
            } else {
                mix(c.muted, c.ink, self.heat(Act::Tab(i)))
            };
            c.center(s, r, self.responsive(12., 15.), true, col);
            if register {
                let gap = 1.;
                self.hits
                    .push((Rect(r.0 - gap, r.1, r.2 + gap * 2., r.3), Act::Tab(i)));
            }
        }
    }
    fn active(&self) -> bool {
        self.core.is_some()
    }
    fn title(&self, i: usize) -> String {
        self.items().get(i).map(profiles::label).unwrap_or_default()
    }
    fn badge(&self, c: &Canvas, i: usize, (x, y): (f32, f32), r: f32, bg: u32, fg: u32) {
        let country = self.countries.get(i);
        if let (Some(flags), Some(country)) = (&self.flags, country) {
            if let Some((old, age)) = self.flag_motion(i, r > 10.) {
                flags.wave(c, country.tile, old, (x, y), r.min(10.), age);
                return;
            }
            flags.draw(c, country.tile, x, y, r.min(10.));
            return;
        }
        if cfg!(feature = "arch-desktop") && country.is_none() {
            crate::chrome::icon(c, crate::chrome::Icon::Globe, x, y, c.muted);
            return;
        }
        c.dot(x, y, r, bg);
        let label = country
            .map(|v| v.code.to_owned())
            .unwrap_or_else(|| format!("{:02}", i + 1));
        c.center(
            &label,
            Rect(x - r, y - r, 2. * r, 2. * r),
            (r * 0.8).min(12.).min(2. * r / (label.len() as f32 * 0.72)),
            true,
            fg,
        );
    }
    fn visible(&self) -> Vec<usize> {
        let q = self.query.trim().to_lowercase();
        (0..self.count())
            .filter(|&i| {
                self.sources.accepts(&self.items()[i])
                    && (!self.filter || self.favs.contains(&i))
                    && (q.is_empty()
                        || self
                            .sources
                            .label(&self.items()[i])
                            .to_lowercase()
                            .contains(&q)
                        || self.title(i).to_lowercase().contains(&q)
                        || self.countries.get(i).map_or_else(
                            || format!("{:02}", i + 1).contains(&q),
                            |c| c.matches(&q),
                        ))
            })
            .collect()
    }
    pub fn record_error(&self, message: &'static str) {
        self.journal.error(message)
    }
    pub fn debug_state(&self, reason: &'static str) {
        let log = self.journal.debug();
        if !log.enabled() {
            return;
        }
        let out = self
            .items()
            .get(self.selected)
            .map(|p| &p["out"])
            .unwrap_or(&Value::Null);
        let policy = if self.mode != Mode::Tun {
            "n/a"
        } else if self.rules.selected.is_empty() {
            "full"
        } else if self.rules.only {
            "only"
        } else {
            "except"
        };
        log.event(format_args!(
            "{reason} s={} mode={:?} connected={} busy={} profiles={} protocol={} tls={} insecure={} reality={} policy={policy} selected_rules={} failed_check={} latency_ms={:?}",
            self.serial, self.mode, self.active(), self.busy, self.count(),
            crate::diagnostics::protocol(out), out["tls"]["enabled"] == true,
            out["tls"]["insecure"] == true, out["tls"]["reality"]["enabled"] == true,
            self.rules.selected.len(), self.test_failed, self.delay
        ));
        log.event(format_args!(
            "ui.state page={} dpi={} compact={} animations={} experimental={} resizing={} transition={}",
            self.page, (self.scale*96.).round(), self.small, self.motion, self.experimental,
            self.resizing(), self.in_transition()
        ));
    }
    pub fn debug_painted(&mut self, ok: bool) {
        if self.debug_frame || !ok {
            self.journal
                .debug()
                .event(format_args!("ui.paint page={} ok={ok}", self.page));
            self.debug_frame = false;
        }
    }
    pub fn enable_debug(&mut self) {
        if self.debug_enabled {
            return;
        }
        if let Err(e) = self.journal.debug().start() {
            self.notify(e);
            return;
        }
        self.debug_enabled = true;
        self.debug_heartbeat = Instant::now();
        self.debug_frame = true;
        self.debug_state("debug.on");
        if self.remember() {
            self.notify("Запись включена · Panel-debug.log");
        } else {
            self.notify("Запись включена только до выхода из Panel");
        }
    }
    fn toggle_debug(&mut self) {
        if !self.debug_enabled {
            self.enable_debug();
            return;
        }
        self.debug_enabled = false;
        self.debug_state("debug.off");
        let result = self.journal.debug().stop();
        if self.remember() {
            self.notify(match result {
                Ok(()) => "Запись остановлена · лог сохранён",
                Err(e) => e,
            });
        } else {
            self.notify("Запись остановлена. Настройка не сохранена");
        }
    }
    pub fn notify(&mut self, s: &str) {
        self.notice = s.into();
        self.notice_since = Instant::now()
    }
    fn message(&self) -> &str {
        if self.notice_since.elapsed().as_secs() < 9 {
            &self.notice
        } else {
            ""
        }
    }
    fn remember(&mut self) -> bool {
        let result = profiles::save(
            "preferences.dat",
            &json!({
                "selected": self.selected, "favorites": self.favs,
                "small": self.small, "dark": self.dark,
                "always_admin": self.always_admin,
                "close_to_tray": self.close_to_tray,
                "auto_updates":self.updates.automatic,
                "experimental_animations": self.experimental,
                "debug_enabled":self.debug_enabled,"engine":self.kernel.name(),
                "routes": self.rules.json(),
                "dismissed_version":self.updates.dismissed,
                "mode": match self.mode {Mode::Tun=>"tun",Mode::Proxy=>"proxy",Mode::Local=>"local"}
            }),
        );
        if let Err(e) = result {
            self.notify(e);
        }
        result.is_ok()
    }
    pub fn searching(&self) -> bool {
        self.page == 1 || self.picker || self.page == ROUTES && !self.route_popup()
    }
    pub unsafe fn update_edit(&mut self) {
        if self.edit.is_null() {
            return;
        }
        self.guard = true;
        self.picker_ready = false;
        self.picker_focus = false;
        ShowWindow(self.edit, SW_HIDE);
        self.clip_search(false);
        let query = profiles::wide(&self.query);
        SetWindowTextW(
            self.edit,
            if self.searching() {
                query.as_ptr()
            } else {
                w!("")
            },
        );
        crate::style_edit(self);
        if self.searching() || self.page == 3 {
            SendMessageW(
                self.edit,
                EM_SETPASSWORDCHAR,
                if self.page == 3 { 0x25cf } else { 0 },
                0,
            );
            SendMessageW(
                self.edit,
                EM_SETLIMITTEXT,
                if self.page == 3 {
                    65536
                } else if self.adding_route() {
                    32768
                } else {
                    256
                },
                0,
            );
            let Rect(x, y, w, h) = self.edit_rect();
            let s = self.scale;
            let search = self.searching();
            // The picker paints its own hint until the user actually edits it.
            let left = if search { 37. } else { 15. };
            let font_size = if search { 14. } else { 16. };
            let height = (font_size * 1.25 * s).round() as i32;
            MoveWindow(
                self.edit,
                ((x + left) * s).round() as i32,
                ((y + h / 2.) * s).round() as i32 - height / 2,
                ((w - left - 37.) * s).round() as i32,
                height,
                0,
            );
            let new_font = CreateFontW(
                -(font_size * s).round() as i32,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                w!("Inter"),
            );
            SendMessageW(self.edit, WM_SETFONT, new_font as usize, 0);
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            self.font = new_font;
            if self.picker {
                // A zero-size window region alone does not prevent an independent EDIT paint.
                SetFocus(self.hwnd);
            } else {
                self.clip_search(self.in_transition());
                ShowWindow(self.edit, SW_SHOW);
                SetFocus(if search { self.hwnd } else { self.edit });
                InvalidateRect(self.edit, null(), 0);
            }
        } else {
            SetFocus(self.hwnd);
        }
        self.guard = false;
    }
    fn edit_rect(&self) -> Rect {
        let w = self.size().0;
        if self.picker {
            let r = self.picker_rect();
            Rect(r.0 + 2., r.1 + 2., r.2 - 4., 37.)
        } else if self.page == ROUTES {
            self.route_field()
        } else if self.page == 3 {
            let f = (w - 56.).min(590.);
            Rect((w - f) / 2., self.responsive(238., 247.), f, 54.)
        } else {
            let field = self.responsive(196., 332.);
            Rect(
                w - self.responsive(18., 28.) - field,
                self.responsive(140., 150.),
                field,
                self.responsive(38., 42.),
            )
        }
    }
    pub unsafe fn read_edit(&self) -> String {
        let mut buf = zeroize::Zeroizing::new(vec![
            0u16;
            GetWindowTextLengthW(self.edit).max(0) as usize
                + 1
        ]);
        let n = GetWindowTextW(self.edit, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
    pub unsafe fn changed(&mut self) {
        if !self.guard && self.page == 3 {
            let text = zeroize::Zeroizing::new(self.read_edit());
            self.paste_lines = text
                .split('\u{2028}')
                .filter(|s| !s.trim().is_empty() && !s.trim_start().starts_with('#'))
                .count();
            self.confirm = None;
            self.notice.clear()
        }
        if !self.guard && self.searching() {
            self.query = self.read_edit();
            if self.page == ROUTES {
                self.notice.clear();
            }
            self.offset = 0
        }
    }
    fn goto(&mut self, p: usize) {
        if self.debug_enabled {
            self.journal
                .debug()
                .event(format_args!("ui.navigate from={} to={p}", self.page));
            self.debug_frame = true;
        }
        self.choosing = false;
        self.picker = false;
        if self.page == 1 && p == 1 {
            if !self.edit.is_null() {
                unsafe {
                    SetFocus(self.edit);
                }
            }
            return;
        }
        let switched = self.page != p;
        self.popup = None;
        if switched {
            self.tab_from = if !matches!(self.page, 3 | ROUTES) && !matches!(p, 3 | ROUTES) {
                self.indicator()
            } else {
                Rect::default()
            };
        }
        if switched {
            crate::transition::page(self, if self.experimental { 0.33 } else { 0.27 });
        }
        if switched && self.page == TRANSFER {
            self.transfer = Default::default();
        }
        if switched && p == ZAPRET {
            self.zap_draft = self.rules.zap;
            self.zap_motion = None;
        }
        self.paste_lines = 0;
        self.sources.clear();
        self.page = p;
        self.confirm = None;
        self.filter = false;
        self.query.clear();
        self.offset = 0;
        self.previous = None;
        self.hover = None;
        self.press = None;
        unsafe { self.update_edit() }
        if switched {
            self.tab_at = Instant::now();
        }
    }
    fn reset(&mut self) {
        self.clock = connection::Clock::default();
        self.verified = None;
        self.serial = self.serial.wrapping_add(1);
        self.progress = None;
        self.history.clear();
        self.traffic_at = None;
        self.delay = None;
        self.test_failed = false;
        self.rate = [None; 3];
        self.notice.clear();
    }
    pub fn resume_tun(&mut self) {
        if self.mode == Mode::Tun && self.count() > 0 {
            self.connect();
        } else {
            self.notify("Не удалось восстановить профиль TUN");
        }
    }
    fn starting_tun(&self) -> bool {
        self.busy && self.connecting() && self.mode == Mode::Tun
    }
    pub fn connect(&mut self) {
        self.debug_state("connect.request");
        if self.busy {
            return;
        }
        if self.count() == 0 {
            self.goto(3);
            return;
        }
        if self.mode == Mode::Tun && !engine::admin() {
            self.journal
                .debug()
                .event(format_args!("connect.elevation requested"));
            if self.remember() {
                match crate::elevate(self.hwnd, w!("--resume-tun")) {
                    Ok(()) => unsafe {
                        self.tray.remove();
                        DestroyWindow(self.hwnd);
                    },
                    Err(msg) => {
                        self.record_error(msg);
                        if self.hidden() {
                            self.tray.notify("Panel", msg);
                        }
                        self.notify(msg)
                    }
                }
            }
            return;
        }
        if self.picker {
            self.goto(0);
        }
        let p = self.items()[self.selected].clone();
        let locate = self.countries.on_connect(self.selected);
        let kernel = self.kernel;
        let routes = self.rules.clone();
        self.busy = true;
        self.reset();
        self.progress = Some(connection::Progress::new());
        self.cancel_start = Arc::default();
        let cancel = self.cancel_start.clone();
        let old = self.core.take();
        // Suspend the direct-mode filter before a VPN can capture traffic.
        // TUN owns its own endpoint exclusions when paired mode is enabled.
        if self.standalone.take().is_some() {
            self.resume_standalone = true;
        }
        let mode = self.mode;
        let serial = self.serial;
        let journal = self.journal.clone();
        let samples = self.samples.0.clone();
        let events = self.events.0.clone();
        let hwnd = self.hwnd as usize;
        thread::spawn(move || {
            let result = old.map_or(Ok(()), Core::close).and_then(|_| {
                Core::start(
                    engine::core_path(),
                    &p,
                    mode,
                    kernel,
                    serial,
                    samples,
                    journal,
                    Some(hwnd),
                    locate,
                    &routes,
                    &cancel,
                )
            });
            let _ = events.send(Event::Started(result));
            crate::wake_window(hwnd);
        });
    }
    fn disconnect(&mut self) {
        self.debug_state("disconnect.request");
        if let Some(core) = self.core.take() {
            self.busy = true;
            self.reset();
            let tx = self.events.0.clone();
            let hwnd = self.hwnd as usize;
            thread::spawn(move || {
                let _ = tx.send(Event::Stopped(core.close()));
                crate::wake_window(hwnd);
            });
        }
    }
    fn import(&mut self, text: Option<String>) {
        if self.busy || self.active() {
            self.notify("Сначала отключитесь");
            return;
        }
        if text.as_ref().is_some_and(|s| s.trim().is_empty()) {
            self.notify("Вставьте ссылки в поле");
            return;
        }
        self.busy = true;
        self.notice.clear();
        let tx = self.events.0.clone();
        let hwnd = self.hwnd as usize;
        let existing = self.data.clone();
        thread::spawn(move || {
            let text = text.map(zeroize::Zeroizing::new);
            let _ = tx.send(Event::Imported(profiles::merge(
                &existing,
                text.as_ref().map(|s| s.as_str()),
            )));
            crate::wake_window(hwnd);
        });
    }
    fn install(&mut self, data: Value) {
        if let Err(e) = profiles::save("profiles.dat", &data) {
            self.record_error(e);
            self.notify(e);
            return;
        }
        let next = data["profiles"].as_array().map_or(&[][..], Vec::as_slice);
        let mapping = profiles::remap(self.items(), next);
        self.selected = mapping.get(self.selected).copied().flatten().unwrap_or(0);
        self.favs = self
            .favs
            .iter()
            .filter_map(|&i| mapping.get(i).copied().flatten())
            .collect();
        let skipped = data["skipped"].as_u64().unwrap_or(0);
        let failed = data["failed"].as_u64().unwrap_or(0);
        self.countries = Countries::new(&data);
        self.countries.persist();
        self.selection = None;
        let mut sources = sources::Sources::from_data(&data);
        sources.selected = self.sources.selected.filter(|&id| {
            next.iter().any(|p| {
                p["owners"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&json!(id)))
            })
        });
        self.sources = sources;
        self.data = data;
        self.remember();
        self.reset();
        self.pings = ping::Pings::default();
        if self.page == 1 {
            self.scroll(0);
        } else {
            self.goto(1);
        }
        if self.count() > 0 {
            self.notify(&if failed > 0 {
                format!("Серверов {} · Недоступно подписок {failed}", self.count())
            } else if skipped > 0 {
                format!("Серверов {} · Пропущено {skipped}", self.count())
            } else {
                format!("Список обновлён · Серверов {}", self.count())
            });
        }
    }
    pub fn poll(&mut self) -> bool {
        self.retire_menu();
        let mut change = self.countries.poll();
        if self.debug_enabled && !self.journal.debug().enabled() {
            self.debug_enabled = false;
            let _ = self.journal.debug().stop();
            self.remember();
            self.notify(crate::diagnostics::WRITE_ERROR);
            change = true;
        }
        if self.debug_enabled && self.debug_heartbeat.elapsed() >= Duration::from_secs(15) {
            self.debug_state("heartbeat");
            self.debug_heartbeat = Instant::now();
        }
        let active = self.active().then_some(self.selected);
        let last = self.delay;
        change |= self.pings.poll(self.serial, active, &mut self.delay) && self.page == 1;
        if self.delay != last {
            self.rate[2] = self.delay.map(|v| v as f32);
            self.test_failed = false;
            change = true;
        }
        if self.updates.poll(!self.busy) {
            change = true;
            if !self.updates.checking() && self.updates.error.is_none() && self.hidden() {
                if let Some(update) = self.updates.banner() {
                    if self.updates.automatic && self.notified_version != update.version {
                        self.tray.notify(
                            &format!("Доступна Panel {}", update.version),
                            "Откройте настройки, чтобы посмотреть изменения и скачать обновление.",
                        );
                        self.notified_version = update.version.clone();
                    }
                }
            }
        }
        while let Ok(ev) = self.events.1.try_recv() {
            self.busy = false;
            change = true;
            // A cancellation can race with a successful launch. Drop the
            // returned TUN core and invalidate any pending latency results.
            if matches!(ev, Event::Started(_)) && self.cancel_start.swap(false, Ordering::AcqRel) {
                drop(ev);
                self.reset();
                self.debug_state("connect.cancelled");
                self.notify("Подключение отменено");
                continue;
            }
            match ev {
                Event::Standalone(result) => {
                    self.starting_standalone = false;
                    match result {
                        Ok(runtime) => {
                            self.standalone = Some(runtime);
                        }
                        Err(e) => {
                            self.record_error(e);
                            self.notify(e);
                            if self.hidden() {
                                self.tray.notify("Panel", e);
                            }
                        }
                    }
                }
                Event::Started(Ok(core)) => {
                    self.core = Some(core);
                    self.debug_state("connect.ready");
                    self.at = Instant::now();
                    self.notice.clear()
                }
                Event::Stopped(Ok(())) => {
                    self.debug_state("disconnect.done");
                    self.status_at = Instant::now();
                    self.notice.clear();
                }
                Event::Imported(Ok(data)) => self.install(data),
                Event::Started(Err(e)) | Event::Stopped(Err(e)) | Event::Imported(Err(e)) => {
                    self.journal.error(e);
                    if self.hidden() {
                        self.tray.notify("Panel", e);
                    }
                    self.notify(e)
                }
            }
        }
        if self.core.as_mut().is_some_and(Core::zap_lost) {
            let reason = "«Запрет» остановился. VPN работает, исключения остались";
            self.journal.error(reason);
            self.notify(reason);
            if self.hidden() {
                self.tray.notify("Panel", reason);
            }
            change = true;
        }
        if self.core.as_mut().is_some_and(|c| !c.alive()) {
            drop(self.core.take());
            self.reset();
            self.journal.error("Ядро неожиданно остановилось");
            self.notify("Ядро остановилось");
            if self.hidden() {
                self.tray.notify(
                    "Panel",
                    "Соединение прервано. Откройте Panel для повторного подключения.",
                );
            }
            change = true
        }
        if self.standalone.as_mut().is_some_and(|s| !s.running()) {
            self.standalone.take();
            let reason = if cfg!(feature = "arch-desktop") {
                "Прямой доступ остановлен"
            } else {
                "«Запрет» неожиданно остановился"
            };
            self.record_error(reason);
            self.notify(reason);
            if self.hidden() {
                self.tray.notify("Panel", reason);
            }
            change = true;
        }
        if self.resume_standalone && !self.active() && !self.busy {
            self.resume_standalone = false;
            self.start_standalone();
            change = true;
        }
        while let Ok(sample) = self.samples.1.try_recv() {
            match sample {
                Sample::Traffic(n, down, up) if n == self.serial => {
                    self.rate = [
                        Some(down as f32 / 125000.),
                        Some(up as f32 / 125000.),
                        self.delay.map(|v| v as f32),
                    ];
                    if self.history.len() >= 900 {
                        self.history.pop_front();
                    }
                    self.history.push_back([self.rate[0], self.rate[1], None]);
                    let moving = self
                        .history
                        .iter()
                        .rev()
                        .take(metrics::COLUMNS + 1)
                        .any(|sample| sample[..2] != self.rate[..2]);
                    self.traffic_at = moving.then(Instant::now);
                    change |= self.page == 0 || self.page == 2;
                }
                Sample::Latency(n, delay) if n == self.serial => {
                    self.countries
                        .retry(self.selected, &self.items()[self.selected]);
                    self.status_at = Instant::now();
                    self.delay = delay;
                    if let Some(v) = self.pings.values.get_mut(self.selected) {
                        *v = delay.map_or(ping::ResultMs::NoReply, ping::ResultMs::Delay);
                    }
                    self.test_failed = delay.is_none();
                    if self.test_failed {
                        self.journal
                            .error("Проверка задержки через выбранный сервер не прошла");
                    }
                    self.rate[2] = delay.map(|v| v as f32);
                    change = true;
                }
                _ => {}
            }
        }
        self.sync_progress();
        if !self.notice.is_empty() && self.notice_since.elapsed() > Duration::from_secs(9) {
            self.notice.clear();
            self.confirm = None;
            change = true
        }
        if self.close_to_tray && !self.sync_tray(false) {
            change = true;
        }
        change
    }
    pub fn cleanup(&mut self) {
        self.standalone.take();
        self.tray.remove();
        if let Some(c) = self.core.take() {
            let _ = c.close();
        }
        self.journal.debug().event(format_args!("app.exit"));
        let _ = self.journal.debug().stop();
        unsafe {
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
    }
    fn dispatch(&mut self, a: Act) {
        if self.debug_enabled
            && matches!(
                a,
                Act::Tab(_) | Act::Settings | Act::Routes | Act::Console | Act::Compact | Act::Main
            )
        {
            self.journal.debug().event(format_args!(
                "ui.request action={a:?} busy={} resizing={}",
                self.busy,
                self.resizing()
            ));
        }
        if self.resizing() && !matches!(a, Act::Min | Act::Close | Act::Debug) {
            return;
        }
        let starting = self.starting_tun();
        if starting && a == Act::Main {
            self.cancel_start.store(true, Ordering::Release);
            self.journal
                .debug()
                .event(format_args!("connect.cancel_request s={}", self.serial));
            self.notify("Отменяем подключение…");
            return;
        }
        let navigate = self.connecting()
            && matches!(
                a,
                Act::Tab(_)
                    | Act::Settings
                    | Act::Cancel
                    | Act::Metric(_)
                    | Act::Range(_)
                    | Act::Filter(_)
                    | Act::Search
                    | Act::Clear
                    | Act::Next
                    | Act::Prev
            );
        if self.busy
            && !navigate
            && !matches!(
                a,
                Act::Min | Act::Theme | Act::Console | Act::Debug | Act::LogsFolder
            )
        {
            self.notify("Дождитесь завершения операции");
            return;
        }
        if !matches!(a, Act::Remove | Act::Submit) {
            self.confirm = None;
        }
        if !matches!(a, Act::Mode | Act::AlwaysAdmin) {
            self.choosing = false;
        }
        #[cfg(feature = "arch-desktop")]
        match a {
            Act::AlwaysAdmin => {
                self.notify("Panel запросит права через polkit только для TUN");
                return;
            }
            Act::AutoUpdates | Act::CheckUpdates => {
                if let Err(e) = self.updates.open(self.hwnd, false) {
                    self.notify(e);
                }
                return;
            }
            _ => (),
        }
        match a {
            Act::Debug => self.toggle_debug(),
            Act::LogsFolder => {
                if let Err(e) = crate::diagnostics::open_folder(self.hwnd) {
                    self.notify(e)
                }
            }
            Act::Transfer(a) => self.transfer_action(a),
            Act::Routes => self.open_routes(),
            Act::Route(action) => self.route_action(action),
            Act::Settings | Act::UpdateDetails => {
                self.notice.clear();
                self.goto(if self.page == 4 { 0 } else { 4 });
            }
            Act::Tray => {
                self.close_to_tray = !self.close_to_tray;
                if self.sync_tray(true) && !self.remember() {
                    self.close_to_tray = !self.close_to_tray;
                    self.sync_tray(true);
                }
            }
            Act::Experimental => {
                self.experimental = !self.experimental;
                if !self.remember() {
                    self.experimental = !self.experimental;
                }
            }
            Act::AutoUpdates => {
                self.updates.automatic = !self.updates.automatic;
                if !self.remember() {
                    self.updates.automatic = !self.updates.automatic;
                } else if self.updates.automatic {
                    self.updates.check();
                }
            }
            Act::CheckUpdates => self.updates.check(),
            Act::DismissUpdate => {
                if let Some(r) = self.updates.available.as_ref() {
                    self.updates.dismissed = r.version.clone();
                    self.remember();
                }
            }
            Act::Changes | Act::Download => {
                if let Err(e) = self.updates.open(self.hwnd, a == Act::Download) {
                    self.notify(e);
                } else if a == Act::Download {
                    self.notify("Загрузка открыта в браузере");
                }
            }
            Act::Kernel(kernel) => {
                if self.kernel != kernel {
                    let old = self.kernel;
                    self.kernel = kernel;
                    if !self.remember() {
                        self.kernel = old;
                        return;
                    }
                    self.pings = ping::Pings::default();
                    if self.core.is_some() {
                        self.notify("Ядро сменится при следующем подключении");
                    }
                }
            }
            Act::ZapManual | Act::ZapSwitch | Act::ZapChoice(..) | Act::ZapSave => {
                self.zap_action(a)
            }
            Act::Exit => self.exit(),
            Act::Tab(t) => {
                self.notice.clear();
                self.goto(t)
            }
            Act::ShowServers | Act::MoreServers if self.count() == 0 => self.goto(3),
            Act::ShowServers | Act::MoreServers if self.picker => self.goto(0),
            Act::ShowServers | Act::MoreServers => self.open_picker(),
            Act::ScrollPicker => {}
            Act::Console => {
                if !crate::console::open(self.hwnd, self.journal.clone(), self.dark) {
                    self.notify("Не удалось открыть консоль");
                }
            }
            Act::Min => unsafe {
                ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Act::Close => unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            },
            Act::Theme => {
                crate::transition::page(self, 0.17);
                self.dark = !self.dark;
                crate::console::set_theme(self.dark);
                self.remember();
                unsafe {
                    if !self.edit.is_null() {
                        crate::style_edit(self);
                        InvalidateRect(self.edit, null(), 0);
                    }
                }
            }
            Act::Compact => {
                self.close_route_popup();
                if self.picker {
                    self.goto(0);
                }
                self.small = !self.small;
                self.tab_from = Rect::default();
                self.remember();
                if matches!(self.page, 1 | ROUTES) {
                    self.offset = 0;
                }
                unsafe {
                    crate::transition::resize(self);
                    self.update_edit();
                }
            }
            Act::Choose(i) => {
                if i < self.count() {
                    let switch = self.active() && i != self.selected;
                    if self.motion && self.selected != i {
                        self.selection = Some((self.selected, Instant::now()));
                    }
                    self.selected = i;
                    self.remember();
                    if self.picker {
                        self.goto(0);
                    }
                    if switch {
                        self.connect()
                    }
                }
            }
            Act::Star(i) => {
                if !self.favs.remove(&i) {
                    self.favs.insert(i);
                }
                self.remember();
                if self.filter {
                    self.scroll(0);
                }
            }
            Act::Source(..) | Act::SourcePage(..) => self.change_source(a),
            Act::Filter(f) => {
                self.filter = f;
                self.offset = 0
            }
            Act::Main => {
                if self.active() {
                    self.disconnect()
                } else {
                    self.connect()
                }
            }
            Act::Mode => {
                if !self.active() {
                    self.choosing = !self.choosing;
                    self.notice.clear()
                } else {
                    self.notify("Сначала отключитесь")
                }
            }
            Act::Dismiss if self.picker => self.goto(0),
            Act::Dismiss => {}
            Act::AlwaysAdmin => {
                self.always_admin = !self.always_admin;
                if !self.remember() {
                    self.always_admin = !self.always_admin;
                    self.choosing = false;
                }
            }
            Act::Search => unsafe {
                self.focus_search();
            },
            Act::SetMode(m) => {
                if !self.active() {
                    self.mode = m;
                    if self.remember() && m == Mode::Tun && !engine::admin() {
                        self.notify("При подключении Windows запросит разрешение")
                    }
                }
            }
            Act::Ping => {
                if !self.pings.checking() {
                    self.pings = ping::Pings::start(
                        self.items(),
                        self.kernel,
                        &self.countries,
                        self.serial,
                        self.core.as_ref().map(|c| (self.selected, c.controller())),
                    );
                }
            }
            Act::Refresh => {
                if profiles::has_subscriptions(&self.data) {
                    self.import(None)
                }
            }
            Act::Import => {
                if self.active() {
                    self.notify("Сначала отключитесь")
                } else {
                    self.notice.clear();
                    self.goto(3)
                }
            }
            Act::Submit => {
                let input = zeroize::Zeroizing::new(unsafe { self.read_edit() });
                self.import(Some(input.replace('\u{2028}', "\n")));
            }
            Act::Remove => {
                if self.confirm != Some(a) {
                    self.confirm = Some(a);
                    self.notify("Удалить все подписки и серверы? Нажмите ещё раз")
                } else if !self.active() {
                    self.install(Value::Null)
                }
            }
            Act::Clear => unsafe {
                self.confirm = None;
                SetWindowTextW(self.edit, w!(""));
                self.query.clear();
                self.offset = 0;
                SetFocus(self.edit);
            },
            Act::Cancel if self.page == TRANSFER => self.transfer_action(TransferAction::Back),
            Act::Cancel if self.page == ROUTES => self.route_action(RouteAction::Back),
            Act::Cancel => {
                self.notice.clear();
                self.goto(0)
            }
            Act::Metric(n) => {
                self.metric = n;
                if self.page != 2 {
                    self.goto(2)
                }
            }
            Act::Range(n) => self.range = n,
            Act::Prev | Act::Next => {
                let step = if self.picker {
                    overview::PICKER_ROWS as i32
                } else {
                    1
                };
                self.scroll(if a == Act::Prev { -step } else { step })
            }
        }
    }
    pub fn can_close(&self) -> bool {
        !self.busy
    }
    fn hidden(&self) -> bool {
        !self.hwnd.is_null() && unsafe { IsWindowVisible(self.hwnd) == 0 }
    }
    pub fn sync_tray(&mut self, verify: bool) -> bool {
        if !self.close_to_tray {
            self.tray.remove();
            return true;
        }
        let tip = if self.busy {
            "Panel — Подождите…"
        } else if self.active() {
            if self.test_failed {
                "Panel — Проверьте соединение"
            } else if self.delay.is_none() {
                "Panel — Проверка связи"
            } else {
                "Panel — Подключено"
            }
        } else if self.standalone.is_some() {
            if cfg!(feature = "arch-desktop") {
                "Panel — прямой доступ без VPN"
            } else {
                "Panel — «Запрет» без VPN"
            }
        } else {
            "Panel — Отключено"
        };
        if self.tray.show(tip, verify) {
            return true;
        }
        self.close_to_tray = false;
        if self.hidden() {
            crate::restore_window(self.hwnd);
        }
        self.notify("Не удалось добавить значок в трей");
        false
    }
    pub fn tray_menu(&self) -> Option<tray::Menu> {
        self.close_to_tray.then_some(tray::Menu {
            active: self.active(),
            busy: self.busy,
            configured: self.count() > 0,
        })
    }
    pub fn tray_command(&mut self, cmd: tray::Command) {
        use tray::Command::*;
        if !self.close_to_tray {
            return;
        }
        if cmd == Open || cmd == Settings || self.busy {
            crate::restore_window(self.hwnd);
            if cmd == Settings && !self.busy {
                self.goto(4);
            }
            return;
        }
        match cmd {
            Connect => self.connect(),
            Disconnect => self.disconnect(),
            Exit => self.exit(),
            Restart => {
                let arg = if self.active() {
                    "--restart-connected"
                } else {
                    "--restart"
                };
                match std::env::current_exe()
                    .and_then(|path| std::process::Command::new(path).arg(arg).spawn())
                {
                    Ok(_) => self.exit(),
                    Err(_) => {
                        crate::restore_window(self.hwnd);
                        self.notify("Не удалось перезапустить Panel");
                    }
                }
            }
            _ => {}
        }
    }
    pub fn exit(&mut self) {
        self.tray.remove();
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
    pub fn scroll(&mut self, d: i32) {
        if self.page == TRANSFER {
            self.transfer.page = self.transfer.page.saturating_add_signed(d as isize);
            return;
        }
        if self.page == ROUTES {
            self.scroll_routes(d);
            return;
        }
        if !self.searching() {
            return;
        }
        if self.picker {
            let limit = self.visible().len().saturating_sub(overview::PICKER_ROWS);
            self.offset = self.offset.saturating_add_signed(d as isize).min(limit);
            return;
        }
        let step = self.server_capacity();
        let limit = self.visible().len().saturating_sub(1) / step * step;
        self.offset = (self.offset as i32 + d * step as i32)
            .max(0)
            .min(limit as i32) as usize;
    }

    fn button(
        &mut self,
        c: &Canvas,
        r: Rect,
        a: Act,
        title: &str,
        active: bool,
        primary: bool,
        sz: f32,
    ) {
        if !active && !primary {
            if matches!(a, Act::Range(_)) {
                let t = self.flex(a);
                if t > 0. {
                    c.elastic(
                        r.shrink(2.),
                        15.,
                        crate::paint::fade(c.card, (t * 255.) as u32),
                        2. * t,
                    );
                }
            }
            c.center(title, r, sz, false, c.muted);
            self.hits.push((r, a));
            return;
        }
        let hot = self.heat(a);
        let mut bg = if primary {
            mix(c.ink, c.muted, hot * 0.32)
        } else {
            mix(c.hi, c.ink, hot * 0.06)
        };
        if self.press == Some(a) {
            bg = mix(bg, if primary { c.bg } else { c.ink }, 0.12);
        }
        let amount = self.flex(a);
        let reach = if matches!(a, Act::Range(_)) { 0.75 } else { 3. };
        c.elastic(r, r.3 / 2., bg, reach * amount);
        let color = if primary { c.bg } else { c.ink };
        let icon = match a {
            Act::Ping => Some(crate::chrome::Icon::Ping),
            Act::Refresh => Some(crate::chrome::Icon::Refresh),
            Act::LogsFolder => Some(crate::chrome::Icon::Folder),
            Act::Import => Some(crate::chrome::Icon::Import),
            _ => None,
        };
        if let Some(icon) = icon {
            let gap = self.responsive(4., 6.);
            let width = c.width(title, sz, true).ceil();
            let left = r.0 + (r.2 - width - gap - 16.) * 0.5;
            crate::chrome::icon(c, icon, left + 8., r.1 + r.3 * 0.5, color);
            c.text(
                title,
                Rect(left + 16. + gap, r.1, width + 1., r.3),
                sz,
                true,
                color,
                0,
            );
        } else {
            c.center(title, r, sz, true, color);
        }
        self.hits.push((r, a));
    }
    pub fn draw(&mut self, c: &Canvas) {
        c.clear();
        self.hits.clear();
        let (w, h) = self.size();
        let mini = self.small;
        let mid = w / 2.;
        self.header(c, true);
        match self.page {
            0 => {
                let expansion = self.expansion();
                if !mini && expansion > 0.70 {
                    c.earth(
                        self.active(),
                        if self.motion && !self.connecting() {
                            self.at.elapsed().as_secs_f32().min(1.2)
                        } else {
                            1.2
                        },
                    );
                    if expansion < 1. {
                        c.rounded(
                            Rect(0., 73., w, h - 73.),
                            0.,
                            crate::paint::fade(c.bg, ((1. - expansion) / 0.30 * 255.) as u32),
                        );
                    }
                }
                self.connection_header(c);
                let popup = self.menu_frame(Menu::Servers);
                if popup.is_none() {
                    let opacity = if mini {
                        1. - expansion / 0.22
                    } else {
                        (expansion - 0.80) / 0.20
                    };
                    if opacity > 0. {
                        let rect = self.server_button(c, None);
                        if opacity < 1. {
                            c.rounded(
                                rect.shrink(-1.),
                                21.,
                                crate::paint::fade(c.bg, (255. * (1. - opacity)) as u32),
                            );
                        }
                    }
                }
                let layout = overview::Layout::at(expansion);
                let mode_frame = self.menu_frame(Menu::Mode);
                let tip = self.server_controls(c, layout.shortcuts + 20., layout.connect);
                let note_y = layout.options + 24.;
                let msg = self.message();
                if !msg.is_empty() || tip.is_some() {
                    let available = if !mini && self.picker { 360. } else { w - 32. };
                    c.center(
                        tip.as_deref().unwrap_or(msg),
                        Rect(
                            mid - available / 2.,
                            note_y,
                            available,
                            layout.metrics - note_y,
                        ),
                        13.,
                        false,
                        c.ink,
                    );
                } else if self.updates.banner().is_some() {
                    self.update_banner(c, (note_y + layout.metrics) * 0.5);
                }
                self.metrics(c, layout.metrics);
                self.mode_controls(c, layout, mode_frame);
                if self.picker || popup.is_some() {
                    self.server_picker(c, popup);
                }
            }
            1 => self.server_page(c),
            2 => self.stats(c),
            4 => self.settings(c),
            TRANSFER => self.transfer_page(c),
            ROUTES => self.routes_page(c),
            ZAPRET => self.zap_page(c),
            _ => self.import_page(c),
        }
    }

    fn stats(&mut self, c: &Canvas) {
        let (w, h) = self.size();
        c.text(
            "Статистика",
            Rect(23., 87., 177., 45.),
            self.responsive(22., 27.),
            true,
            c.ink,
            0,
        );
        if self.metric != 2 {
            for (i, name) in ["1 мин", "5 мин", "15 мин"].into_iter().enumerate() {
                self.button(
                    c,
                    Rect(w - 230. + i as f32 * 68., 94., 67., 34.),
                    Act::Range(i),
                    name,
                    self.range == i,
                    false,
                    13.,
                );
            }
        }
        self.metrics(c, 150.);
        let r = Rect(27., 278., w - 54., h - 302.);
        c.rounded(r, 18., c.card);
        let n = self.metric;
        if n == 2 {
            let label = if self.test_failed {
                "Проверка не прошла".into()
            } else if let Some(ms) = self.delay {
                format!("{ms} мс")
            } else if self.active() {
                "Проверка связи…".into()
            } else {
                "Пока нет измерений".into()
            };
            c.center(
                &label,
                Rect(r.0, r.1 + r.3 / 2. - 50., r.2, 58.),
                if self.delay.is_some() { 39. } else { 18. },
                true,
                c.ink,
            );
            c.center(
                "Для нового замера нажмите «Пинг» в списке серверов",
                Rect(r.0, r.1 + r.3 / 2. + 15., r.2, 37.),
                self.responsive(12., 15.),
                false,
                c.muted,
            );
            return;
        }
        let len = [60, 300, 900][self.range];
        let mut vals = self
            .history
            .iter()
            .rev()
            .take(len)
            .map(|p| p[n])
            .collect::<Vec<_>>();
        vals.reverse();
        let total = vals.iter().flatten().count();
        let avg = if total > 0 {
            Some(vals.iter().flatten().sum::<f32>() / total as f32)
        } else {
            None
        };
        let label = ["Загрузка, Мбит/с", "Отдача, Мбит/с", "Задержка, мс"][n];
        c.text(label, Rect(42., r.1 + 15., 155., 25.), 14., true, c.ink, 0);
        if let Some(avg) = avg {
            c.text(
                &format!("Среднее   {}", speed(avg)),
                Rect(w - 217., r.1 + 15., 172., 25.),
                13.,
                false,
                c.muted,
                2,
            );
        }
        let age = vals.len().saturating_sub(1);
        c.graph(Rect(49., r.1 + 60., w - 98., r.3 - 111.), &vals);
        let left = format!("{} с назад", age);
        c.text(&left, Rect(43., h - 64., 211., 26.), 13., false, c.muted, 0);
        c.text(
            "Сейчас",
            Rect(w - 146., h - 64., 102., 26.),
            13.,
            false,
            c.muted,
            2,
        );
    }

    fn field(&mut self, c: &Canvas) {
        let r = self.edit_rect();
        let t = self.flex(Act::Search);
        if !self.picker {
            if t > 0. {
                c.elastic(r.shrink(-1.), 14., mix(c.bg, c.line, t), t * 4.);
            }
            c.elastic(r, 13., c.card, t * 4.);
        }
        if self.searching() || self.page == ROUTES {
            if self.edit_clipped
                || self.picker && !self.picker_focus && !self.picker_edit_shown()
                || self.page == ROUTES && (self.route_popup() || self.edit.is_null())
            {
                let hint = if self.adding_route() {
                    "PID, путь к EXE или домен"
                } else if self.small || self.picker || self.page == ROUTES {
                    "Поиск"
                } else {
                    "Поиск по названию или стране"
                };
                c.text(
                    if self.query.is_empty() {
                        hint
                    } else {
                        &self.query
                    },
                    Rect(r.0 + 39., r.1, r.2 - 76., r.3),
                    14.,
                    false,
                    if self.query.is_empty() {
                        c.muted
                    } else {
                        c.ink
                    },
                    0,
                );
            }
            let (x, y) = (r.0 + 19., r.1 + r.3 * 0.5);
            let icon = mix(c.muted, c.ink, t);
            c.arc(x - 1., y - 1., 5.8, 0., 360., 1.6, icon);
            c.stroke(&[(x + 3., y + 3.), (x + 7., y + 7.)], 1.6, icon);
            self.hits.push((r, Act::Search));
            if self.query.is_empty() {
                return;
            }
        }
        let clear = Rect(r.0 + r.2 - 36., r.1 + (r.3 - 30.) / 2., 30., 30.);
        let mid = (clear.0 + 15., clear.1 + 15.);
        c.dot(
            mid.0,
            mid.1,
            11.,
            mix(c.card, c.line, self.heat(Act::Clear)),
        );
        for sign in [-1., 1.] {
            c.stroke(
                &[
                    (mid.0 - 3.5, mid.1 - sign * 3.5),
                    (mid.0 + 3.5, mid.1 + sign * 3.5),
                ],
                1.5,
                c.muted,
            );
        }
        self.hits.push((clear, Act::Clear));
    }
    fn server_capacity(&self) -> usize {
        let rows = if self.sources.multiple() { 5 } else { 6 };
        rows * if self.small { 1 } else { 2 }
    }
    fn server_toolbar(&mut self, c: &Canvas, pad: f32) {
        let right = self.size().0 - pad;
        let (y, h, bw, size) = (
            self.responsive(93., 95.),
            self.responsive(30., 32.),
            self.responsive(88., 106.),
            self.responsive(12., 13.),
        );
        c.text(
            "Серверы",
            Rect(pad, y - 1., self.responsive(106., 146.), h),
            self.responsive(22., 27.),
            true,
            c.ink,
            0,
        );
        let refresh = profiles::has_subscriptions(&self.data);
        let refresh_width = self.responsive(98., 116.);
        let gap = self.responsive(8., 10.);
        let edge = right - bw - gap;
        if self.count() > 0 {
            let width = self.responsive(74., 88.);
            let edge = edge - if refresh { refresh_width + gap } else { 0. };
            let text = if self.pings.checking() {
                "Пинг…"
            } else {
                "Пинг"
            };
            self.button(
                c,
                Rect(edge - width, y, width, h),
                Act::Ping,
                text,
                true,
                false,
                size,
            );
        }
        if refresh {
            self.button(
                c,
                Rect(edge - refresh_width, y, refresh_width, h),
                Act::Refresh,
                "Обновить",
                true,
                false,
                size,
            );
        }
        self.button(
            c,
            Rect(right - bw, y, bw, h),
            Act::Import,
            "Импорт",
            true,
            true,
            size,
        );
        let Rect(_, y, _, h) = self.edit_rect();
        let widths = [self.responsive(67., 88.), self.responsive(115., 148.)];
        let track = Rect(pad, y, widths[0] + widths[1] + 6., h);
        c.rounded(track, 13., c.card);
        let elastic = self.motion && self.experimental;
        if elastic {
            let cells = [
                (
                    Act::Filter(false),
                    Rect(pad + 3., y + 2., widths[0], h - 4.),
                ),
                (
                    Act::Filter(true),
                    Rect(pad + 3. + widths[0], y + 2., widths[1], h - 4.),
                ),
            ];
            self.sweep(c, &cells, Act::Filter(self.filter));
        }
        let mut x = pad + 3.;
        let mut total = 0;
        let mut starred = 0;
        for (i, p) in self.items().iter().enumerate() {
            if self.sources.accepts(p) {
                total += 1;
                starred += usize::from(self.favs.contains(&i));
            }
        }
        for (i, (label, count)) in [("Все", total), ("Избранное", starred)]
            .into_iter()
            .enumerate()
        {
            let act = Act::Filter(i == 1);
            let active = self.filter == (i == 1);
            let rect = Rect(x, y + 3., widths[i], h - 6.);
            let t = self.flex(act);
            if active {
                c.segment(rect, 10., c.line, t);
                let fill = if c.bg > c.ink {
                    c.bg
                } else if elastic {
                    mix(c.hi, c.ink, 0.065)
                } else {
                    c.hi
                };
                c.segment(rect.shrink(1.), 9., fill, t);
            } else if !elastic {
                c.rounded(rect, 10., mix(c.card, c.hi, self.heat(act)));
            }
            let count = count.to_string();
            let font = self.responsive(12.5, 14.);
            let tw = c.width(label, font, true);
            let nw = c.width(&count, 12., false);
            let gap = self.responsive(5., 9.);
            let tx = x + (rect.2 - tw - nw - gap) * 0.5;
            let col = if active {
                c.ink
            } else {
                mix(c.muted, c.ink, self.heat(act))
            };
            c.text(label, Rect(tx, y, tw + 1., h), font, true, col, 0);
            c.text(
                &count,
                Rect(tx + tw + gap, y + 0.5, nw + 1., h),
                12.,
                false,
                c.muted,
                0,
            );
            self.hits.push((Rect(x, y, rect.2, h), act));
            x += rect.2;
        }
        self.field(c);
        self.source_filter(c, pad);
    }
    // Separate alternate rows horizontally before folding them into pairs.
    // Each card has one continuous path and cannot pass through another one.
    fn server_card(&self, pos: usize) -> Rect {
        let w = self.size().0;
        let t = self.expansion();
        let pad = self.responsive(18., 28.);
        let width = if t < 0.5 {
            396. - 136. * t
        } else {
            (w - 2. * pad - 14.) / 2.
        };
        let fold = ((t - 0.5) * 2.).clamp(0., 1.);
        let row = pos as f32 - pos.div_ceil(2) as f32 * fold;
        let x = if pos % 2 == 0 { pad } else { w - pad - width };
        Rect(
            x,
            (if self.sources.multiple() {
                self.responsive(226., 240.)
            } else {
                self.responsive(194., 212.)
            }) + row * self.responsive(59., 64.),
            width,
            self.responsive(53., 56.),
        )
    }

    fn server_page(&mut self, c: &Canvas) {
        let (w, h) = self.size();
        let pad = self.responsive(18., 28.);
        self.server_toolbar(c, pad);
        let list = self.visible();
        let count = list.len();
        let step = self.server_capacity();
        let t = self.expansion();
        let fold = ((t - 0.5) * 2.).clamp(0., 1.);
        let rows = if self.sources.multiple() {
            if fold > 0. {
                10
            } else {
                5
            }
        } else if fold > 0. {
            12
        } else {
            6
        };
        if count == 0 {
            let msg = if self.count() == 0 {
                "Добавьте свою ссылку через «Импорт»"
            } else if self.filter && self.favs.is_empty() {
                "Нажмите звезду рядом с нужным сервером"
            } else {
                "Ничего не найдено"
            };
            c.center(msg, Rect(10., 320., w - 20., 80.), 15., false, c.muted);
        }
        for (pos, i) in list.into_iter().skip(self.offset).take(rows).enumerate() {
            let r = self.server_card(pos);
            let Rect(x, y, cw, _) = r;
            if y >= h - 57. {
                break;
            }
            let mid = y + r.3 / 2.;
            let active = i == self.selected;
            let heat = self.heat(Act::Choose(i)).max(self.heat(Act::Star(i)));
            let card = mix(c.card, c.hi, if active { 1. } else { heat });
            c.elastic(r, 12., card, 4. * self.flex(Act::Choose(i)));
            self.badge(c, i, (x + 22., mid), 10., c.bg, c.muted);
            let reading = self
                .pings
                .values
                .get(i)
                .map(|p| p.label())
                .or_else(|| self.delay.filter(|_| active).map(|ms| format!("{ms} мс")));
            let title = self.title(i);
            let font = self.responsive(13., 13.5);
            let text_x = x + 41.;
            let right = x + cw - 41.;
            let ping_width = reading
                .as_ref()
                .map_or(0., |s| c.width(s, 12., true).ceil().max(46.) + 12.);
            let pill = Rect(right - ping_width - 76., mid - 10., 76., 20.);
            let limit = if active { pill.0 } else { right - ping_width };
            let room = limit - text_x - 9.;
            let out = &self.items()[i]["out"];
            let protocol = match out["type"].as_str().unwrap_or("") {
                "shadowsocks" if out["plugin"] == "v2ray-plugin" => "SS · WS".to_string(),
                "vless" if out["transport"]["type"] == "ws" => "VLESS · WS".to_string(),
                "shadowsocks" => "SS".to_string(),
                t => t.to_ascii_uppercase(),
            };
            let source = self.sources.label(&self.items()[i]);
            let country = self.countries.get(i);
            let baseline = if protocol.is_empty() && country.is_none() {
                mid
            } else {
                mid - 9.
            };
            c.text(
                &title,
                Rect(text_x, baseline - 10., room, 20.),
                font,
                true,
                c.ink,
                0,
            );
            let mut dx = 0.;
            if !protocol.is_empty() {
                let pw = c.width(&protocol, 10., true).ceil() + 11.;
                let tag = Rect(text_x, mid + 2., pw, 15.);
                c.rounded(tag, 4., c.bg);
                c.center(&protocol, tag, 10., true, c.muted);
                dx = pw + 6.;
            }
            let mut details = Vec::new();
            if !source.is_empty() {
                details.push(source.as_str());
            }
            if self.kernel == engine::Kernel::Xray
                && self.kernel.effective(out) == engine::Kernel::SingBox
            {
                details.push("sing-box");
            }
            if let Some(country) = country {
                if details.is_empty()
                    || c.width(
                        &format!("{} · {}", details.join(" · "), country.name),
                        11.,
                        false,
                    ) < room - dx
                {
                    details.push(country.name);
                }
            }
            if !details.is_empty() && room > dx {
                c.text(
                    &details.join(" · "),
                    Rect(text_x + dx, mid + 1., room - dx, 17.),
                    11.,
                    false,
                    c.muted,
                    0,
                );
            }
            if active {
                c.rounded(pill, 10., c.ink);
                c.stroke(
                    &[
                        (pill.0 + 9., mid),
                        (pill.0 + 11.5, mid + 2.5),
                        (pill.0 + 16., mid - 2.5),
                    ],
                    1.5,
                    c.bg,
                );
                c.center(
                    if self.active() {
                        "Активен"
                    } else {
                        "Выбран"
                    },
                    Rect(pill.0 + 18., pill.1, 53., 20.),
                    11.5,
                    true,
                    c.bg,
                );
            }
            if let Some(value) = reading {
                c.text(
                    &value,
                    Rect(right - ping_width, mid - 11., ping_width, 22.),
                    12.,
                    true,
                    c.ink,
                    2,
                );
            }
            self.hits.push((Rect(x, y, cw - 40., r.3), Act::Choose(i)));
            c.star(
                x + cw - 22.,
                mid,
                7.5,
                self.favs.contains(&i),
                mix(c.muted, c.ink, self.heat(Act::Star(i))),
            );
            self.hits
                .push((Rect(x + cw - 40., y, 40., r.3), Act::Star(i)));
        }
        if fold > 0. && fold < 1. {
            c.rounded(Rect(0., h - 57., w, 58.), 0., c.bg);
        }
        if self.busy || !self.message().is_empty() {
            c.center(
                if self.busy {
                    if self.progress.is_some() {
                        "Подключение…"
                    } else {
                        "Обновление…"
                    }
                } else {
                    self.message()
                },
                Rect(10., h - 54., w - 20., 41.),
                14.,
                false,
                c.ink,
            )
        } else if count > step {
            let text = format!(
                "{}–{} из {}",
                (self.offset + 1).min(count),
                (self.offset + step).min(count),
                count
            );
            c.center(
                &text,
                Rect(w / 2. - 83., h - 49., 166., 33.),
                13.,
                false,
                c.muted,
            );
            if self.offset > 0 {
                self.button(
                    c,
                    Rect(pad, h - 49., 80., 33.),
                    Act::Prev,
                    "Назад",
                    true,
                    false,
                    13.,
                )
            }
            if self.offset + step < count {
                self.button(
                    c,
                    Rect(w - pad - 80., h - 49., 80., 33.),
                    Act::Next,
                    "Далее",
                    true,
                    false,
                    13.,
                )
            }
        }
    }
    fn import_page(&mut self, c: &Canvas) {
        let (w, _) = self.size();
        let mid = w / 2.;
        let r = self.edit_rect();
        c.center(
            "Добавить серверы",
            Rect(10., r.1 - 128., w - 20., 55.),
            self.responsive(27., 33.),
            true,
            c.ink,
        );
        c.center(
            "Вставьте ссылки на подписки и серверы",
            Rect(8., r.1 - 73., w - 16., 27.),
            15.5,
            false,
            c.muted,
        );
        c.center(
            "По одной ссылке на строку · Можно вставить списком",
            Rect(8., r.1 - 49., w - 16., 25.),
            13.,
            false,
            c.muted,
        );
        self.field(c);
        let count = format!("Вставлено строк {} · Дубли пропустим", self.paste_lines);
        c.center(
            if self.paste_lines > 1 {
                &count
            } else if self.count() > 0 {
                "Прежние серверы останутся в списке"
            } else {
                "Ссылки хранятся на этом ПК в зашифрованном виде"
            },
            Rect(10., r.1 + 66., w - 20., 24.),
            13.,
            false,
            c.muted,
        );
        let y = r.1 + 133.;
        self.button(
            c,
            Rect(mid - 159., y, 108., 47.),
            Act::Cancel,
            "Назад",
            true,
            false,
            15.,
        );
        self.button(
            c,
            Rect(mid - 41., y, 200., 47.),
            Act::Submit,
            if self.busy {
                "Загрузка…"
            } else if self.count() > 0 {
                "Добавить"
            } else {
                "Импортировать"
            },
            true,
            true,
            15.,
        );
        if self.count() > 0 {
            self.button(
                c,
                Rect(mid - 120., y + 65., 240., 34.),
                Act::Remove,
                "Удалить все серверы",
                false,
                false,
                13.,
            )
        }
        c.center(
            self.message(),
            Rect(8., r.1 + 250., w - 16., 40.),
            13.,
            true,
            c.ink,
        );
    }
}
fn speed(v: f32) -> String {
    if v > 999. {
        format!("{v:.0}")
    } else {
        format!("{v:.1}").replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_is_saved_and_manual_mode_requires_a_service_but_no_profile() {
        let mut a = App::new();
        assert_eq!(a.kernel, engine::Kernel::SingBox);
        a.action(Act::Settings);
        a.action(Act::Kernel(engine::Kernel::Xray));
        assert_eq!(App::new().kernel, engine::Kernel::Xray);
        a.action(Act::Tab(ZAPRET));
        assert_eq!(a.count(), 0);
        a.action(Act::ZapChoice(0, false));
        a.action(Act::ZapChoice(1, false));
        a.action(Act::ZapManual);
        assert!(a.message().contains("Discord"));
        assert!(!a.busy && !a.active());
        a.busy = true;
        a.starting_standalone = true;
        a.events
            .0
            .send(Event::Standalone(Err("mock conflict")))
            .unwrap();
        a.poll();
        assert!(!a.busy && !a.starting_standalone && a.standalone.is_none());
        assert_eq!(a.message(), "mock conflict");
    }
    #[test]
    fn zapret_is_opt_in_and_discarding_a_draft_keeps_existing_rules() {
        let mut a = App::new();
        a.mode = Mode::Tun;
        a.rules.preset(2);
        let old = a.rules.clone();
        a.action(Act::Tab(ZAPRET));
        assert!(!a.zap_draft.enabled);
        a.action(Act::ZapSwitch);
        a.action(Act::Tab(1));
        a.action(Act::Tab(ZAPRET));
        assert_eq!(a.rules, old);
        assert!(!a.zap_draft.enabled);
        a.action(Act::ZapSwitch);
        a.action(Act::ZapChoice(0, false));
        a.action(Act::ZapChoice(1, false));
        a.action(Act::ZapSave);
        assert_eq!(a.rules, old);
        a.action(Act::ZapChoice(1, true));
        a.action(Act::ZapSave);
        let b = App::new();
        assert_eq!(b.rules.zap.dest(0), Some("tunnel"));
        assert_eq!(b.rules.zap.dest(1), Some("direct"));
        assert_eq!(b.rules.selected, old.selected);
        assert_eq!(b.rules.only, old.only);
        std::fs::remove_file(profiles::dir().join("preferences.dat")).unwrap();
    }
    #[test]
    fn pending_tun_allows_navigation_and_cancellation_without_profile_changes() {
        let mut a = App::new();
        a.data = json!({"profiles":[{"label":"First"},{"label":"Second"}]});
        a.mode = Mode::Tun;
        a.busy = true;
        a.progress = Some(connection::Progress::new());
        a.action(Act::Settings);
        assert_eq!(a.page, 4);
        a.action(Act::Cancel);
        assert_eq!(a.page, 0);
        a.action(Act::Tab(1));
        assert_eq!(a.page, 1);
        a.action(Act::Choose(1));
        assert_eq!(a.selected, 0);
        a.action(Act::Tab(2));
        assert_eq!(a.page, 2);
        a.action(Act::Tab(0));
        a.action(Act::Main);
        assert!(a.cancel_start.load(Ordering::Acquire));
        a.events.0.send(Event::Started(Err("cancelled"))).unwrap();
        a.samples
            .0
            .send(Sample::Latency(a.serial, Some(12)))
            .unwrap();
        a.poll();
        assert!(!a.busy && !a.connecting() && !a.active() && a.delay.is_none());
        assert_eq!(a.message(), "Подключение отменено");
    }

    #[test]
    fn debug_toggle_survives_restart_and_can_be_stopped_while_busy() {
        let mut a = App::new();
        assert!(!a.debug_enabled && !a.journal.debug().enabled());
        a.action(Act::Debug);
        assert!(a.debug_enabled && a.journal.debug().enabled());
        a.action(Act::Tab(1));
        a.debug_painted(true);
        a.cleanup();
        let mut b = App::new();
        assert!(b.debug_enabled && b.journal.debug().enabled());
        b.busy = true;
        b.action(Act::Debug);
        assert!(!b.debug_enabled && !b.journal.debug().enabled());
        assert!(!App::new().debug_enabled);
        let file = profiles::dir().join("Logs/Panel-debug.log");
        let log = std::fs::read_to_string(&file).unwrap();
        for expected in [
            "ui.request action=Tab(1)",
            "ui.navigate from=0 to=1",
            "ui.paint page=1 ok=true",
            "app.start",
            "debug.off",
            "log.stop",
        ] {
            assert!(log.contains(expected), "{expected} missing from {log}");
        }
        std::fs::remove_file(file).unwrap();
        std::fs::remove_file(profiles::dir().join("preferences.dat")).unwrap();
    }

    #[test]
    fn admin_preference_survives_mode_changes_and_can_be_disabled() {
        let mut a = App::new();
        assert!(!a.always_admin);
        assert!(!a.close_to_tray && a.tray_menu().is_none());
        assert!(a.updates.automatic);
        a.action(Act::Settings);
        assert_eq!(a.page, 4);
        assert!(!a.experimental);
        a.action(Act::Experimental);
        a.action(Act::AutoUpdates);
        a.close_to_tray = true;
        a.action(Act::Cancel);
        a.action(Act::Mode);
        a.action(Act::AlwaysAdmin);
        assert!(a.choosing);
        a.action(Act::SetMode(Mode::Tun));
        let mut next = App::new();
        assert!(next.close_to_tray && !next.updates.automatic && next.experimental);
        next.action(Act::Experimental);
        assert!(!next.tray_menu().unwrap().active);
        next.action(Act::Tray);
        assert!(!App::new().close_to_tray);
        assert!(next.always_admin);
        assert_eq!(next.mode, Mode::Tun);
        next.action(Act::Mode);
        next.action(Act::AlwaysAdmin);
        assert!(!App::new().always_admin);
        std::fs::remove_file(profiles::dir().join("preferences.dat")).unwrap();
    }

    #[test]
    fn choosing_and_refreshing_keep_the_server_list_and_filter() {
        let mut a = App::new();
        a.small = true;
        a.data = json!({"profiles":(0..10).map(|i|json!({"label":format!("Node {i}")})).collect::<Vec<_>>()});
        a.countries = Countries::new(&a.data);
        a.favs = (0..10).collect();
        a.goto(1);
        a.action(Act::Filter(true));
        a.query = "Node".into();
        a.action(Act::Next);
        a.action(Act::Choose(8));
        assert_eq!((a.page, a.offset, a.selected), (1, 6, 8));
        assert!(a.filter && a.query == "Node");
        let mut refreshed = a.data.clone();
        refreshed["profiles"].as_array_mut().unwrap().reverse();
        a.busy = true;
        a.events.0.send(Event::Imported(Ok(refreshed))).unwrap();
        a.poll();
        assert_eq!((a.page, a.offset, a.selected), (1, 6, 1));
        assert!(a.filter && a.query == "Node" && !a.busy);
        a.action(Act::Tab(0));
        a.action(Act::ShowServers);
        a.action(Act::Choose(3));
        assert!(a.page == 0 && !a.picker && a.selected == 3);
        for file in ["profiles.dat", "preferences.dat", "exit-countries.dat"] {
            std::fs::remove_file(profiles::dir().join(file)).unwrap();
        }
    }

    #[test]
    fn server_search_and_favorites_work_together() {
        let mut a = App::new();
        a.data = json!({"profiles":[{"label":"🇩🇪 Berlin"},{"label":"🇫🇮 Helsinki"},{"label":"🇩🇪 Frankfurt"}]});
        a.countries = Countries::new(&a.data);
        a.favs = HashSet::from([1, 2]);
        a.goto(1);
        a.query = "Германия".into();
        assert_eq!(a.visible(), [0, 2]);
        a.action(Act::Filter(true));
        assert_eq!(a.visible(), [2]);
        a.query = "fi".into();
        assert_eq!(a.visible(), [1]);
        a.query.clear();
        assert_eq!(a.visible(), [1, 2]);
    }

    #[test]
    fn elastic_hover_reverses_without_jumping_and_respects_motion_settings() {
        let mut a = App::new();
        a.motion = true;
        a.experimental = true;
        for act in [
            Act::Import,
            Act::Main,
            Act::Filter(true),
            Act::Search,
            Act::Ping,
        ] {
            a.change_hover(Some(act));
            a.hover_at = Instant::now() - Duration::from_millis(70);
            a.change_hover(None);
            assert!((a.hover_start[1] - 0.5).abs() < 0.08);
            a.change_hover(Some(act));
            a.hover_at = Instant::now() - Duration::from_secs(1);
            assert_eq!(a.flex(act), 1.);
            a.experimental = false;
            assert_eq!(a.flex(act), 0.);
            a.experimental = true;
            a.motion = false;
            assert_eq!(a.flex(act), 0.);
            a.motion = true;
            a.change_hover(None);
        }
    }

    #[test]
    fn interrupted_transitions_continue_from_intermediate_position() {
        let mut a = App::new();
        a.motion = true;
        a.goto(2);
        a.tab_at = Instant::now() - Duration::from_secs_f32(TAB_TIME / 2.);
        a.goto(1);
        assert!(a.tab_from.0 > a.tab_rect(0).0 && a.tab_from.0 < a.tab_rect(2).0);
        assert!(a.header_only());
        a.motion = false;
        assert_eq!(a.indicator(), a.tab_rect(1));
        assert!(!a.animating());
    }
}
