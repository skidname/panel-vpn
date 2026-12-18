use crate::{
    country::Countries,
    engine::{self, Core, Mode, Sample},
    journal::Journal,
    paint::{mix, Canvas, Flags, Rect},
    profiles::{self, R},
};
use serde_json::{json, Value};
use std::{
    collections::{HashSet, VecDeque},
    ptr::{null, null_mut},
    sync::mpsc::{channel, Receiver, Sender},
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
    ShowServers,
    Theme,
    Console,
    Compact,
    Min,
    Close,
    Choose(usize),
    Star(usize),
    Filter(bool),
    Main,
    Mode,
    SetMode(Mode),
    AlwaysAdmin,
    Search,
    Dismiss,
    Import,
    Submit,
    Refresh,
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
    journal: Journal,
    pub hwnd: HWND,
    pub edit: HWND,
    pub font: HFONT,
    pub brush: HBRUSH,
    pub scale: f32,
    pub dark: bool,
    pub small: bool,
    pub page: usize,
    pub hover: Option<Act>,
    previous: Option<Act>,
    hover_at: Instant,
    tab_from: Rect,
    tab_at: Instant,
    pub motion: bool,
    pub press: Option<Act>,
    pub hits: Vec<(Rect, Act)>,
    data: Value,
    selected: usize,
    favs: HashSet<usize>,
    mode: Mode,
    pub always_admin: bool,
    pub flags: Option<Flags>,
    countries: Countries,
    filter: bool,
    query: String,
    offset: usize,
    pub choosing: bool,
    busy: bool,
    notice: String,
    notice_since: Instant,
    confirm: Option<Act>,
    at: Instant,
    core: Option<Core>,
    serial: u64,
    delay: Option<u64>,
    test_failed: bool,
    history: VecDeque<[Option<f32>; 3]>,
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
            _ => Mode::Proxy,
        };
        Self {
            buffer: None,
            journal: Journal::default(),
            hwnd: null_mut(),
            edit: null_mut(),
            font: null_mut(),
            brush: null_mut(),
            scale: 1.,
            small,
            dark,
            page: 0,
            hover: None,
            previous: None,
            hover_at: Instant::now() - Duration::from_secs(2),
            tab_from: Rect::default(),
            tab_at: Instant::now() - Duration::from_secs(2),
            motion: false,
            press: None,
            hits: vec![],
            countries: Countries::new(&data),
            flags: None,
            data,
            selected,
            favs,
            mode,
            always_admin: prefs["always_admin"].as_bool().unwrap_or(false),
            filter: false,
            query: String::new(),
            offset: 0,
            choosing: false,
            busy: false,
            notice,
            notice_since: Instant::now(),
            confirm: None,
            at: Instant::now(),
            core: None,
            serial: 0,
            delay: None,
            test_failed: false,
            history: VecDeque::with_capacity(901),
            rate: [None; 3],
            metric: 0,
            range: 0,
            events: channel(),
            samples: channel(),
            guard: false,
        }
    }
    pub fn size(&self) -> (f32, f32) {
        if self.small {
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
        self.hover.iter().chain(self.previous.iter()).all(|a| {
            matches!(
                a,
                Act::Tab(_) | Act::Min | Act::Close | Act::Theme | Act::Compact | Act::Console
            )
        }) && !(self.active()
            && self.page == 0
            && !self.small
            && self.at.elapsed().as_millis() < 1250)
    }
    pub fn animating(&self) -> bool {
        self.motion
            && (self.hover_at.elapsed().as_millis() < 140
                || self.tab_at.elapsed().as_millis() < 210
                || (self.active()
                    && self.page == 0
                    && !self.small
                    && self.at.elapsed().as_millis() < 1200))
    }
    pub fn change_hover(&mut self, next: Option<Act>) {
        if next == self.hover {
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
            t
        } else if self.previous == Some(act) {
            1. - t
        } else {
            0.
        }
    }
    fn tab_rect(&self, id: usize) -> Rect {
        let cols = if self.small {
            [63., 73., 92.]
        } else {
            [82., 96., 116.]
        };
        let x =
            if self.small { 10. } else { 27. } + cols[..id].iter().sum::<f32>() + 2. * id as f32;
        Rect(x, 18., cols[id], 36.)
    }
    fn indicator(&self) -> Rect {
        let end = self.tab_rect(self.page);
        let start = self.tab_from;
        if !self.motion || start.2 == 0. {
            return end;
        }
        let t = (self.tab_at.elapsed().as_secs_f32() / 0.21).min(1.);
        let t = t * t * (3. - 2. * t);
        Rect(
            start.0 + (end.0 - start.0) * t,
            end.1,
            start.2 + (end.2 - start.2) * t,
            end.3,
        )
    }
    fn tabs(&mut self, c: &Canvas, register: bool) {
        if self.page < 3 {
            c.rounded(self.indicator(), 18., c.hi);
        }
        for (i, s) in ["Обзор", "Серверы", "Статистика"].into_iter().enumerate()
        {
            let r = self.tab_rect(i);
            let col = if self.page == i {
                c.ink
            } else {
                mix(c.muted, c.ink, self.heat(Act::Tab(i)))
            };
            c.center(s, r, if self.small { 13. } else { 15. }, true, col);
            if register {
                self.hits.push((r, Act::Tab(i)));
            }
        }
    }
    pub fn ticking(&self) -> bool {
        self.active() && self.page == 0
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
            flags.draw(c, country.tile, x, y, r);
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
                (!self.filter || self.favs.contains(&i))
                    && (q.is_empty()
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
                "mode": match self.mode {Mode::Tun=>"tun",Mode::Proxy=>"proxy",Mode::Local=>"local"}
            }),
        );
        if let Err(e) = result {
            self.notify(e);
        }
        result.is_ok()
    }
    pub unsafe fn update_edit(&mut self) {
        if self.edit.is_null() {
            return;
        }
        self.guard = true;
        ShowWindow(self.edit, SW_HIDE);
        let query = profiles::wide(&self.query);
        SetWindowTextW(
            self.edit,
            if self.page == 1 {
                query.as_ptr()
            } else {
                w!("")
            },
        );
        if !self.brush.is_null() {
            DeleteObject(self.brush);
        }
        self.brush = CreateSolidBrush(if self.dark { 0x1c1c1c } else { 0xf6f6f6 });
        if self.page == 1 || self.page == 3 {
            SendMessageW(
                self.edit,
                EM_SETPASSWORDCHAR,
                if self.page == 3 { 0x25cf } else { 0 },
                0,
            );
            SendMessageW(
                self.edit,
                EM_SETLIMITTEXT,
                if self.page == 3 { 65536 } else { 256 },
                0,
            );
            let Rect(x, y, w, h) = self.edit_rect();
            let s = self.scale;
            let search = self.page == 1;
            let hint = if search {
                search_hint(self.small)
            } else {
                w!("")
            };
            SendMessageW(self.edit, EM_SETCUEBANNER, 1, hint as isize);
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
            ShowWindow(self.edit, SW_SHOW);
            SetFocus(self.edit);
            InvalidateRect(self.edit, null(), 1);
        } else {
            SetFocus(self.hwnd);
        }
        self.guard = false;
    }
    fn edit_rect(&self) -> Rect {
        let w = self.size().0;
        if self.page == 3 {
            let f = (w - 56.).min(590.);
            Rect((w - f) / 2., if self.small { 238. } else { 247. }, f, 54.)
        } else if self.small {
            Rect(218., 140., 196., 38.)
        } else {
            Rect(w - 360., 150., 332., 42.)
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
            self.confirm = None;
            self.notice.clear()
        }
        if !self.guard && self.page == 1 {
            self.query = self.read_edit();
            self.offset = 0
        }
    }
    fn goto(&mut self, p: usize) {
        self.choosing = false;
        if self.page == 1 && p == 1 {
            if !self.edit.is_null() {
                unsafe {
                    SetFocus(self.edit);
                }
            }
            return;
        }
        if self.page != p {
            self.tab_from = if self.page < 3 && p < 3 {
                self.indicator()
            } else {
                Rect::default()
            };
            self.tab_at = Instant::now();
        }
        self.page = p;
        self.confirm = None;
        self.filter = false;
        self.query.clear();
        self.offset = 0;
        self.previous = None;
        self.hover = None;
        self.press = None;
        unsafe { self.update_edit() }
    }
    fn reset(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        self.history.clear();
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
    fn connect(&mut self) {
        if self.busy {
            return;
        }
        if self.count() == 0 {
            self.goto(3);
            return;
        }
        if self.mode == Mode::Tun && !engine::admin() {
            if self.remember() {
                match crate::elevate(self.hwnd, true) {
                    Ok(()) => unsafe {
                        DestroyWindow(self.hwnd);
                    },
                    Err(msg) => {
                        self.record_error(msg);
                        self.notify(msg)
                    }
                }
            }
            return;
        }
        let p = self.items()[self.selected].clone();
        self.busy = true;
        self.reset();
        let old = self.core.take();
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
                    serial,
                    samples,
                    journal,
                    true,
                )
            });
            let _ = events.send(Event::Started(result));
            crate::wake_window(hwnd);
        });
    }
    fn disconnect(&mut self) {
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
    fn import(&mut self, text: String) {
        if self.busy || self.active() {
            self.notify("Сначала отключитесь");
            return;
        }
        if text.trim().is_empty() {
            self.notify("Вставьте ссылку в поле");
            return;
        }
        self.busy = true;
        self.notice.clear();
        let tx = self.events.0.clone();
        let hwnd = self.hwnd as usize;
        thread::spawn(move || {
            let text = zeroize::Zeroizing::new(text);
            let _ = tx.send(Event::Imported(profiles::import(&text)));
            crate::wake_window(hwnd);
        });
    }
    fn install(&mut self, data: Value) {
        if let Err(e) = profiles::save("profiles.dat", &data) {
            self.record_error(e);
            self.notify(e);
            return;
        }
        let old = self.title(self.selected);
        let liked: HashSet<String> = self.favs.iter().map(|i| self.title(*i)).collect();
        let skipped = data["skipped"].as_u64().unwrap_or(0);
        self.countries = Countries::new(&data);
        self.data = data;
        self.favs = (0..self.count())
            .filter(|i| liked.contains(&self.title(*i)))
            .collect();
        self.selected = (0..self.count())
            .find(|i| self.title(*i) == old)
            .unwrap_or(0);
        self.remember();
        self.reset();
        self.goto(0);
        if self.count() > 0 {
            self.notify(&if skipped > 0 {
                format!(
                    "Добавлено серверов: {}, пропущено: {}",
                    self.count(),
                    skipped
                )
            } else {
                format!("Добавлено серверов: {}", self.count())
            });
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut change = self.countries.poll();
        while let Ok(ev) = self.events.1.try_recv() {
            self.busy = false;
            change = true;
            match ev {
                Event::Started(Ok(core)) => {
                    self.core = Some(core);
                    self.at = Instant::now();
                    self.notice.clear()
                }
                Event::Stopped(Ok(())) => self.notice.clear(),
                Event::Imported(Ok(data)) => self.install(data),
                Event::Started(Err(e)) | Event::Stopped(Err(e)) | Event::Imported(Err(e)) => {
                    self.journal.error(e);
                    self.notify(e)
                }
            }
        }
        if self.core.as_mut().is_some_and(|c| !c.alive()) {
            drop(self.core.take());
            self.reset();
            self.journal.error("Ядро неожиданно остановилось");
            self.notify("Ядро остановилось");
            change = true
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
                    change |= self.page == 2;
                }
                Sample::Latency(n, delay) if n == self.serial => {
                    self.countries
                        .retry(self.selected, &self.items()[self.selected]);
                    self.delay = delay;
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
        if !self.notice.is_empty() && self.notice_since.elapsed() > Duration::from_secs(9) {
            self.notice.clear();
            self.confirm = None;
            change = true
        }
        change
    }
    pub fn cleanup(&mut self) {
        if let Some(c) = self.core.take() {
            let _ = c.close();
        }
        unsafe {
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            if !self.brush.is_null() {
                DeleteObject(self.brush);
            }
        }
    }
    pub fn action(&mut self, a: Act) {
        if self.busy && !matches!(a, Act::Min | Act::Theme | Act::Console) {
            self.notify("Дождитесь завершения операции");
            return;
        }
        if !matches!(a, Act::Remove | Act::Submit) {
            self.confirm = None;
        }
        if !matches!(a, Act::Mode | Act::AlwaysAdmin) {
            self.choosing = false;
        }
        match a {
            Act::Tab(t) => {
                self.notice.clear();
                self.goto(t)
            }
            Act::ShowServers => self.goto(1),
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
                self.dark = !self.dark;
                crate::console::set_theme(self.dark);
                self.remember();
                unsafe {
                    if !self.brush.is_null() {
                        DeleteObject(self.brush);
                    }
                    self.brush = CreateSolidBrush(if self.dark { 0x1c1c1c } else { 0xf6f6f6 });
                    InvalidateRect(self.edit, null(), 1);
                }
            }
            Act::Compact => {
                self.small = !self.small;
                self.tab_from = Rect::default();
                self.remember();
                if self.page == 1 {
                    self.offset = 0;
                }
                unsafe {
                    crate::fit(self);
                    self.update_edit();
                }
            }
            Act::Choose(i) => {
                if i < self.count() {
                    let switch = self.active() && i != self.selected;
                    self.selected = i;
                    self.remember();
                    self.goto(0);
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
            Act::Dismiss => {}
            Act::AlwaysAdmin => {
                self.always_admin = !self.always_admin;
                if !self.remember() {
                    self.always_admin = !self.always_admin;
                    self.choosing = false;
                }
            }
            Act::Search => unsafe {
                SetFocus(self.edit);
            },
            Act::SetMode(m) => {
                if !self.active() {
                    self.mode = m;
                    if self.remember() && m == Mode::Tun && !engine::admin() {
                        self.notify("При подключении Windows запросит разрешение")
                    }
                }
            }
            Act::Refresh => {
                if let Some(source) = self.data["source"].as_str() {
                    self.import(source.to_string())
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
                if self.count() > 0 && self.confirm != Some(a) {
                    self.confirm = Some(a);
                    self.notify("Заменить текущий список? Нажмите ещё раз");
                } else {
                    self.confirm = None;
                    self.import(unsafe { self.read_edit() });
                }
            }
            Act::Remove => {
                if self.confirm != Some(a) {
                    self.confirm = Some(a);
                    self.notify("Удалить подписку и серверы? Нажмите ещё раз")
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
            Act::Prev => self.scroll(-1),
            Act::Next => self.scroll(1),
        }
    }
    pub fn can_close(&self) -> bool {
        !self.busy
    }
    pub fn scroll(&mut self, d: i32) {
        if self.page != 1 {
            return;
        }
        let step = if self.small { 5 } else { 10 };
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
        let hot = self.heat(a);
        let mut bg = if primary {
            mix(c.ink, c.muted, hot * 0.32)
        } else if active {
            mix(c.hi, c.ink, hot * 0.06)
        } else {
            mix(c.bg, c.hi, hot)
        };
        if self.press == Some(a) {
            bg = mix(bg, if primary { c.bg } else { c.ink }, 0.12);
        }
        c.rounded(r, r.3 / 2., bg);
        c.center(
            title,
            r,
            sz,
            primary || active,
            if primary {
                c.bg
            } else if active {
                c.ink
            } else {
                mix(c.muted, c.ink, hot)
            },
        );
        self.hits.push((r, a));
    }
    pub fn header(&mut self, c: &Canvas, register: bool) {
        let w = self.size().0;
        let mini = self.small;
        self.tabs(c, register);
        for (i, a) in [Act::Close, Act::Min, Act::Compact, Act::Theme, Act::Console]
            .into_iter()
            .enumerate()
        {
            let x = w - (if mini { 22. } else { 36. }) - i as f32 * if mini { 34. } else { 43. };
            let y = 36.;
            let r = Rect(x - 17., y - 17., 34., 34.);
            let hot = self.heat(a);
            if a == Act::Console && !mini {
                let r = Rect(x - 93., 19., 109., 34.);
                c.rounded(r, 17., mix(c.card, c.hi, hot));
                c.terminal(r.0 + 21., y, c.ink);
                c.text(
                    "Консоль",
                    Rect(r.0 + 39., 19., 68., 34.),
                    13.,
                    true,
                    c.ink,
                    0,
                );
                if register {
                    self.hits.push((r, a));
                }
                continue;
            }
            if hot > 0. {
                c.dot(x, y, 17., mix(c.bg, c.hi, hot))
            }
            let col = mix(c.muted, c.ink, hot);
            match a {
                Act::Console => c.terminal(x, y, col),
                Act::Close => {
                    for v in [1., -1.] {
                        c.stroke(&[(x - 5., y - 5. * v), (x + 5., y + 5. * v)], 1.5, col)
                    }
                }
                Act::Min => c.stroke(&[(x - 6., y), (x + 6., y)], 1.45, col),
                Act::Compact => {
                    for dx in [-1., 1.] {
                        for dy in [-1., 1.] {
                            let (a, b) = if mini { (7., 3.) } else { (3., 7.) };
                            c.stroke(
                                &[
                                    (x + dx * a, y + dy * b),
                                    (x + dx * a, y + dy * a),
                                    (x + dx * b, y + dy * a),
                                ],
                                1.5,
                                col,
                            )
                        }
                    }
                }
                Act::Theme => {
                    if self.dark {
                        c.arc(x, y, 4., 0., 360., 1.5, col);
                        for k in 0..8 {
                            let (s, t) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                            c.stroke(
                                &[(x + 7. * s, y + 7. * t), (x + 9. * s, y + 9. * t)],
                                1.4,
                                col,
                            )
                        }
                    } else {
                        c.dot(x, y, 8., col);
                        c.dot(
                            x + 3.,
                            y - 3.,
                            7.,
                            if self.hover == Some(a) { c.hi } else { c.bg },
                        )
                    }
                }
                _ => {}
            }
            if register {
                self.hits.push((r, a));
            }
        }
        c.rounded(Rect(0., 71., w, 1.), 0., c.line);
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
                if !mini {
                    c.earth(
                        self.active(),
                        if self.motion {
                            self.at.elapsed().as_secs_f32().min(1.2)
                        } else {
                            1.2
                        },
                    )
                }
                let is_empty = self.count() == 0;
                let state = if self.busy {
                    "Подождите…"
                } else if self.active() && self.test_failed {
                    "Проверка не прошла"
                } else if self.active() && self.delay.is_none() {
                    "Проверка связи"
                } else if self.active() {
                    "Подключено"
                } else {
                    "Отключено"
                };
                let y = if mini { 104. } else { 111. };
                let sx = mid - c.width(state, 15., true) / 2. - 8.;
                if self.active() && self.delay.is_some() {
                    c.check(sx - 3., y, 8., c.ink, c.bg);
                } else if self.busy || (self.active() && !self.test_failed) {
                    c.arc(sx - 3., y, 6., -80., 265., 1.7, c.muted);
                } else {
                    c.stroke(&[(sx - 8., y), (sx + 2., y)], 1.8, c.muted);
                }
                c.center(
                    state,
                    Rect(mid - 140. + 8., y - 14., 280., 28.),
                    15.,
                    true,
                    c.ink,
                );
                let t = if self.active() {
                    self.at.elapsed().as_secs()
                } else {
                    0
                };
                let timer = format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60);
                c.center(
                    &timer,
                    Rect(mid - 221., y + 4., 442., if mini { 84. } else { 104. }),
                    if mini { 65. } else { 85. },
                    true,
                    c.ink,
                );
                let sy = if mini { 201. } else { 228. };
                let title = if is_empty {
                    "Выбрать сервер".to_string()
                } else {
                    self.title(self.selected)
                };
                let tw =
                    (c.width(&title, 15., true) + 88.).clamp(205., if mini { 344. } else { 405. });
                let rect = Rect(mid - tw / 2., sy, tw, 39.);
                let act = Act::ShowServers;
                c.rounded(rect, 20., mix(c.card, c.hi, self.heat(act)));
                if is_empty {
                    c.dot(rect.0 + 21., sy + 19.5, 13., c.bg);
                    c.center("—", Rect(rect.0 + 7., sy + 5., 28., 28.), 18., true, c.ink);
                } else {
                    self.badge(
                        c,
                        self.selected,
                        (rect.0 + 21., sy + 19.5),
                        13.,
                        c.bg,
                        c.ink,
                    );
                }
                c.center(
                    &title,
                    Rect(rect.0 + 35., sy, tw - 63., 39.),
                    15.,
                    true,
                    c.ink,
                );
                let end = mid + tw / 2. - 18.;
                c.stroke(
                    &[(end - 4., sy + 18.), (end, sy + 22.), (end + 4., sy + 18.)],
                    1.3,
                    c.muted,
                );
                self.hits.push((rect, act));
                let mut ids = Vec::new();
                if !is_empty {
                    for i in std::iter::once(self.selected)
                        .chain((0..self.count()).filter(|n| self.favs.contains(n)))
                        .chain(0..self.count())
                    {
                        if !ids.contains(&i) {
                            ids.push(i)
                        }
                        if ids.len() >= 6 {
                            break;
                        }
                    }
                    ids.sort_unstable();
                }
                let mut tip = None;
                let qy = sy + 78.;
                if is_empty {
                    c.center(
                        "Добавьте подписку или ссылку на сервер",
                        Rect(12., qy - 16., w - 24., 32.),
                        15.,
                        false,
                        c.muted,
                    );
                } else {
                    let mut qx = mid - ids.len() as f32 * 22.;
                    for i in ids.into_iter().map(Some).chain([None]) {
                        let action = i.map(Act::Choose).unwrap_or(Act::ShowServers);
                        let on = i == Some(self.selected);
                        let hover = self.hover == Some(action);
                        if let Some(idx) = i {
                            if hover {
                                tip = Some(self.title(idx))
                            }
                        }
                        if on {
                            c.arc(qx, qy, 21., 0., 360., 1.3, c.ink)
                        }
                        let bg = if on {
                            c.ink
                        } else {
                            mix(c.card, c.hi, self.heat(action))
                        };
                        if let Some(idx) = i {
                            self.badge(c, idx, (qx, qy), 18., bg, if on { c.bg } else { c.muted });
                            if on {
                                c.dot(qx + 13., qy + 13., 9., c.bg);
                                c.check(qx + 13., qy + 13., 7.5, c.ink, c.bg);
                            }
                            if !on && self.heat(action) > 0. {
                                c.arc(
                                    qx,
                                    qy,
                                    21.,
                                    0.,
                                    360.,
                                    1.3,
                                    mix(c.bg, c.muted, self.heat(action)),
                                );
                            }
                        } else {
                            c.dot(qx, qy, 18., bg);
                            c.center("+", Rect(qx - 18., qy - 18., 36., 36.), 19., true, c.muted);
                        }
                        self.hits.push((Rect(qx - 21., qy - 21., 42., 42.), action));
                        qx += 44.;
                    }
                }
                let main = if is_empty {
                    "Вставить ссылку"
                } else if self.busy {
                    "Подождите…"
                } else if self.active() {
                    "Отключить"
                } else {
                    "Подключить"
                };
                let ay = qy + 43.;
                self.button(
                    c,
                    Rect(mid - 109., ay, 218., 50.),
                    Act::Main,
                    main,
                    true,
                    true,
                    16.,
                );
                let mode = if self.active() && self.mode == Mode::Local {
                    format!("127.0.0.1:{}", self.core.as_ref().unwrap().port)
                } else if self.active() {
                    self.mode.name().into()
                } else {
                    format!("{}     ", self.mode.name())
                };
                self.button(
                    c,
                    Rect(mid - 103., ay + 55., 206., 34.),
                    Act::Mode,
                    &mode,
                    false,
                    false,
                    14.,
                );
                if !self.active() {
                    let x = mid + c.width(self.mode.name(), 14., false) * 0.5 + 3.;
                    let y = ay + 72.;
                    c.stroke(
                        &[(x - 4., y - 2.), (x, y + 2.), (x + 4., y - 2.)],
                        1.3,
                        c.muted,
                    );
                }
                let msg = self.message();
                if !msg.is_empty() || tip.is_some() {
                    c.center(
                        tip.as_deref().unwrap_or(msg),
                        Rect(10., ay + 90., w - 20., if mini { 34. } else { 46. }),
                        13.5,
                        false,
                        c.ink,
                    );
                }
                self.metrics(c, h - 136.);
                if self.choosing {
                    self.hits.push((Rect(0., 0., w, h), Act::Dismiss));
                    let x = mid - 182.;
                    let y = ay - 201.;
                    c.rounded(Rect(x - 1., y - 1., 366., 260.), 18., c.line);
                    c.rounded(Rect(x, y, 364., 258.), 17., c.card);
                    for (i, (m, detail)) in [
                        (Mode::Proxy, "Для программ с прокси Windows"),
                        (Mode::Tun, "Весь компьютер, нужны права администратора"),
                        (Mode::Local, "Только для настроенных вручную программ"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let ry = y + 6. + i as f32 * 63.;
                        let action = Act::SetMode(m);
                        let r = Rect(x + 6., ry, 352., 61.);
                        if self.mode == m || self.hover == Some(action) {
                            c.rounded(r, 12., c.hi)
                        }
                        if self.mode == m {
                            c.check(x + 333., ry + 30., 10., c.ink, c.bg)
                        }
                        c.text(
                            m.name(),
                            Rect(x + 20., ry + 7., 281., 24.),
                            15.,
                            true,
                            c.ink,
                            0,
                        );
                        c.text(
                            detail,
                            Rect(x + 20., ry + 30., 298., 22.),
                            12.,
                            false,
                            c.muted,
                            0,
                        );
                        self.hits.push((r, action));
                    }
                    c.rounded(Rect(x + 16., y + 197., 332., 1.), 0., c.line);
                    let check = Rect(x + 6., y + 203., 352., 49.);
                    c.rounded(check, 12., mix(c.card, c.hi, self.heat(Act::AlwaysAdmin)));
                    let box_rect = Rect(x + 16., y + 219., 17., 17.);
                    c.rounded(
                        box_rect,
                        5.,
                        if self.always_admin { c.ink } else { c.muted },
                    );
                    if self.always_admin {
                        c.stroke(
                            &[
                                (x + 20., y + 227.),
                                (x + 23., y + 230.),
                                (x + 29., y + 224.),
                            ],
                            1.8,
                            c.bg,
                        );
                    } else {
                        c.rounded(box_rect.shrink(1.5), 3.5, c.card);
                    }
                    c.text(
                        "Всегда запускать от имени администратора",
                        Rect(x + 43., y + 204., 309., 25.),
                        13.,
                        true,
                        c.ink,
                        0,
                    );
                    c.text(
                        "Применится при следующем запуске",
                        Rect(x + 43., y + 226., 309., 21.),
                        12.,
                        false,
                        c.muted,
                        0,
                    );
                    self.hits.push((check, Act::AlwaysAdmin));
                }
            }
            1 => self.server_page(c),
            2 => self.stats(c),
            _ => self.import_page(c),
        }
    }
    fn metrics(&mut self, c: &Canvas, y: f32) {
        let w = self.size().0;
        let sm = self.small;
        let pad = if sm { 15. } else { 29. };
        let gap = if sm { 7. } else { 14. };
        let cw = (w - 2. * pad - 2. * gap) / 3.;
        for (n, title) in ["Загрузка", "Отдача", "Задержка"].into_iter().enumerate()
        {
            let x = pad + n as f32 * (cw + gap);
            let r = Rect(x, y, cw, 106.);
            let a = Act::Metric(n);
            if self.page == 2 && self.metric == n {
                c.rounded(r, 18., c.ink)
            }
            c.rounded(
                if self.page == 2 && self.metric == n {
                    r.shrink(1.5)
                } else {
                    r
                },
                17.,
                mix(c.card, c.hi, self.heat(a)),
            );
            let v = fmt(self.rate[n], n);
            let unit = if n == 2 { "мс" } else { "Мбит/с" };
            if sm {
                c.center(title, Rect(x, y + 9., cw, 21.), 13., false, c.muted);
                c.center(&v, Rect(x, y + 30., cw, 38.), 23., true, c.ink);
                c.center(unit, Rect(x, y + 69., cw, 21.), 12., false, c.muted);
            } else {
                let tx = x + 27.;
                let ty = y + 30.;
                if n == 2 {
                    c.stroke(
                        &[
                            (tx - 8., ty),
                            (tx - 4., ty),
                            (tx - 2., ty - 7.),
                            (tx + 2., ty + 7.),
                            (tx + 5., ty),
                            (tx + 9., ty),
                        ],
                        1.5,
                        c.ink,
                    )
                } else {
                    let d = if n == 0 { 1. } else { -1. };
                    c.stroke(&[(tx, ty - 7. * d), (tx, ty + 5. * d)], 1.6, c.ink);
                    c.stroke(
                        &[(tx - 5., ty), (tx, ty + 5. * d), (tx + 5., ty)],
                        1.6,
                        c.ink,
                    )
                }
                c.text(
                    title,
                    Rect(x + 44., y + 16., 145., 27.),
                    14.,
                    false,
                    c.muted,
                    0,
                );
                c.text(&v, Rect(x + 18., y + 43., 118., 43.), 27., true, c.ink, 0);
                let width = c.width(&v, 27., true);
                c.text(
                    unit,
                    Rect(x + 26. + width, y + 56., 60., 24.),
                    13.,
                    false,
                    c.muted,
                    0,
                );
                if n == 2 && self.delay.is_some() {
                    c.center(
                        "При запуске",
                        Rect(x + cw - 120., y + 50., 107., 25.),
                        12.,
                        false,
                        c.muted,
                    );
                } else {
                    let mut samples = self
                        .history
                        .iter()
                        .rev()
                        .take(40)
                        .map(|p| p[n])
                        .collect::<Vec<_>>();
                    samples.reverse();
                    c.graph(Rect(x + cw - 119., y + 38., 99., 47.), &samples, false);
                }
            }
            self.hits.push((r, a))
        }
    }
    fn stats(&mut self, c: &Canvas) {
        let (w, h) = self.size();
        let sm = self.small;
        c.text(
            "Статистика",
            Rect(23., 87., 177., 45.),
            if sm { 22. } else { 27. },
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
                "Задержка измеряется один раз при подключении",
                Rect(r.0, r.1 + r.3 / 2. + 15., r.2, 37.),
                if sm { 12. } else { 15. },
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
        c.text(
            &format!("Среднее   {}", fmt(avg, n)),
            Rect(w - 217., r.1 + 15., 172., 25.),
            13.,
            false,
            c.muted,
            2,
        );
        let age = vals.len().saturating_sub(1);
        c.graph(Rect(49., r.1 + 60., w - 98., r.3 - 111.), &vals, true);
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
        c.rounded(r, 13., c.card);
        if self.page == 1 {
            let (x, y) = (r.0 + 19., r.1 + r.3 * 0.5);
            c.arc(x - 1., y - 1., 5.8, 0., 360., 1.6, c.muted);
            c.stroke(&[(x + 3., y + 3.), (x + 7., y + 7.)], 1.6, c.muted);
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
    fn server_toolbar(&mut self, c: &Canvas, pad: f32) {
        let sm = self.small;
        let right = self.size().0 - pad;
        let (y, h, bw, size) = if sm {
            (90., 36., 91., 13.)
        } else {
            (92., 38., 112., 14.)
        };
        c.text(
            "Серверы",
            Rect(pad, y - 1., 146., h),
            if sm { 22. } else { 27. },
            true,
            c.ink,
            0,
        );
        if self.data["source"].as_str().is_some_and(|s| !s.is_empty()) {
            self.button(
                c,
                Rect(right - bw * 2. - 8., y, bw, h),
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
        let widths = if sm { [67., 115.] } else { [88., 148.] };
        let track = Rect(pad, y, widths[0] + widths[1] + 6., h);
        c.rounded(track, 13., c.card);
        let mut x = pad + 3.;
        for (i, (label, count)) in [("Все", self.count()), ("Избранное", self.favs.len())]
            .into_iter()
            .enumerate()
        {
            let act = Act::Filter(i == 1);
            let active = self.filter == (i == 1);
            let rect = Rect(x, y + 3., widths[i], h - 6.);
            if active {
                c.rounded(rect, 10., c.line);
                c.rounded(rect.shrink(1.), 9., if c.bg > c.ink { c.bg } else { c.hi });
            } else {
                c.rounded(rect, 10., mix(c.card, c.hi, self.heat(act)));
            }
            let count = count.to_string();
            let font = if sm { 12.5 } else { 14. };
            let tw = c.width(label, font, true);
            let nw = c.width(&count, 12., false);
            let gap = if sm { 5. } else { 9. };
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
    }
    fn server_page(&mut self, c: &Canvas) {
        let (w, h) = self.size();
        let sm = self.small;
        let pad = if sm { 18. } else { 28. };
        self.server_toolbar(c, pad);
        let list = self.visible();
        let count = list.len();
        let step = if sm { 5 } else { 10 };
        let gap = if sm { 0. } else { 14. };
        let cw = (w - 2. * pad - gap) / if sm { 1. } else { 2. };
        let dy = if sm { 69. } else { 78. };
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
        for (pos, i) in list.into_iter().skip(self.offset).take(step).enumerate() {
            let x = pad
                + if sm {
                    0.
                } else {
                    (pos % 2) as f32 * (cw + gap)
                };
            let y = (if sm { 194. } else { 212. }) + (if sm { pos } else { pos / 2 }) as f32 * dy;
            let r = Rect(x, y, cw, dy - if sm { 8. } else { 10. });
            let mid = y + r.3 / 2.;
            let active = i == self.selected;
            let heat = self.heat(Act::Choose(i)).max(self.heat(Act::Star(i)));
            let card = mix(c.card, c.hi, heat);
            if active {
                c.rounded(r, 15., c.ink);
                c.rounded(r.shrink(1.35), 13.65, card);
            } else {
                c.rounded(r, 15., card);
            }
            self.badge(
                c,
                i,
                (x + 32., mid),
                17.,
                if active { c.ink } else { c.bg },
                if active { c.bg } else { c.muted },
            );
            let label = self.title(i);
            let name_width = cw - 116. - if active { 99. } else { 0. };
            c.text(
                &label,
                Rect(x + 62., mid - 23., name_width, 24.),
                15.,
                true,
                c.ink,
                0,
            );
            let protocol = self.items()[i]["out"]["type"]
                .as_str()
                .unwrap_or("")
                .to_ascii_uppercase();
            let pw = c.width(&protocol, 11., true) + 14.;
            c.rounded(Rect(x + 62., mid + 3., pw, 18.), 6., c.bg);
            c.center(
                &protocol,
                Rect(x + 62., mid + 3., pw, 18.),
                11.,
                true,
                c.muted,
            );
            let room = cw - 124. - pw - if active { 96. } else { 0. };
            if let Some(country) = self.countries.get(i) {
                c.text(
                    country.name,
                    Rect(x + 70. + pw, mid + 1., room, 22.),
                    12.,
                    false,
                    c.muted,
                    0,
                );
            }
            if active {
                let left = x + cw - 144.;
                let top = mid - if self.delay.is_some() { 22. } else { 12. };
                c.rounded(Rect(left, top, 91., 24.), 12., c.ink);
                c.stroke(
                    &[
                        (left + 11., top + 12.),
                        (left + 14., top + 15.),
                        (left + 20., top + 9.),
                    ],
                    1.6,
                    c.bg,
                );
                c.center(
                    if self.active() {
                        "Активен"
                    } else {
                        "Выбран"
                    },
                    Rect(left + 20., top, 65., 24.),
                    12.,
                    true,
                    c.bg,
                );
                if let Some(ms) = self.delay {
                    c.center(
                        &format!("{ms} мс"),
                        Rect(left, top + 24., 91., 20.),
                        12.,
                        false,
                        c.muted,
                    );
                }
            }
            self.hits.push((Rect(x, y, cw - 45., r.3), Act::Choose(i)));
            let liked = self.favs.contains(&i);
            c.star(
                x + cw - 28.,
                mid,
                liked,
                mix(c.muted, c.ink, self.heat(Act::Star(i))),
            );
            self.hits
                .push((Rect(x + cw - 45., y, 45., r.3), Act::Star(i)));
        }
        if self.busy || !self.message().is_empty() {
            c.center(
                if self.busy {
                    "Обновление…"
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
            if self.small { 27. } else { 33. },
            true,
            c.ink,
        );
        c.center(
            "Вставьте ссылку на подписку или сервер",
            Rect(8., r.1 - 73., w - 16., 27.),
            15.5,
            false,
            c.muted,
        );
        c.center(
            "HTTPS, VLESS, VMess, Trojan, SS, HY2, TUIC",
            Rect(8., r.1 - 49., w - 16., 25.),
            13.,
            false,
            c.muted,
        );
        self.field(c);
        c.center(
            "Ссылка будет скрыта и зашифрована в Windows",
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
                "Заменить список"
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
                "Удалить подписку и серверы",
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
fn fmt(v: Option<f32>, n: usize) -> String {
    match v {
        Some(f) if n == 2 || f > 999. => format!("{f:.0}"),
        Some(f) => format!("{f:.1}").replace('.', ","),
        None => "—".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_preference_survives_mode_changes_and_can_be_disabled() {
        let mut a = App::new();
        assert!(!a.always_admin);
        a.action(Act::Mode);
        a.action(Act::AlwaysAdmin);
        assert!(a.choosing);
        a.action(Act::SetMode(Mode::Tun));
        let mut next = App::new();
        assert!(next.always_admin);
        assert_eq!(next.mode, Mode::Tun);
        next.action(Act::Mode);
        next.action(Act::AlwaysAdmin);
        assert!(!App::new().always_admin);
        std::fs::remove_file(profiles::dir().join("preferences.dat")).unwrap();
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
    fn interrupted_transitions_continue_from_intermediate_position() {
        let mut a = App::new();
        a.motion = true;
        a.goto(2);
        a.tab_at = Instant::now() - Duration::from_millis(105);
        a.goto(1);
        assert!(a.tab_from.0 > a.tab_rect(0).0 && a.tab_from.0 < a.tab_rect(2).0);
        assert!(a.header_only());
        a.motion = false;
        assert_eq!(a.indicator(), a.tab_rect(1));
        assert!(!a.animating());
    }
}
