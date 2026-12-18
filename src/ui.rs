use crate::{
    engine::{self, Core, Mode, Sample},
    paint::{fade, mix, Canvas, Rect},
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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Tab(usize),
    Theme,
    Compact,
    Min,
    Close,
    Choose(usize),
    Star(usize),
    Filter(bool),
    Main,
    Mode,
    SetMode(Mode),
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
    tab_from: usize,
    tab_at: Instant,
    pub motion: bool,
    pub press: Option<Act>,
    pub hits: Vec<(Rect, Act)>,
    data: Value,
    selected: usize,
    favs: HashSet<usize>,
    mode: Mode,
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
        let favs = prefs["favorites"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_u64().map(|n| n as usize))
            .collect();
        let len = data["profiles"].as_array().map_or(0, Vec::len);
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
            tab_from: 0,
            tab_at: Instant::now() - Duration::from_secs(2),
            motion: false,
            press: None,
            hits: vec![],
            data,
            selected,
            favs,
            mode,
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
    fn animate(&self) {
        if self.motion && !self.hwnd.is_null() {
            unsafe {
                SetTimer(self.hwnd, 3, 16, None);
            }
        }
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
        self.animate();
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
    fn tabs(&mut self, c: &Canvas) {
        if self.page < 3 {
            let end = self.tab_rect(self.page);
            let start = if self.tab_from < 3 {
                self.tab_rect(self.tab_from)
            } else {
                end
            };
            let t = if self.motion {
                1. - (1. - (self.tab_at.elapsed().as_secs_f32() / 0.21).min(1.)).powi(3)
            } else {
                1.
            };
            c.rounded(
                Rect(
                    start.0 + (end.0 - start.0) * t,
                    end.1,
                    start.2 + (end.2 - start.2) * t,
                    end.3,
                ),
                18.,
                c.hi,
            );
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
            self.hits.push((r, Act::Tab(i)));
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
    fn code(&self, i: usize) -> String {
        let id = self
            .items()
            .get(i)
            .and_then(|p| p["label"].as_str())
            .map(profiles::code)
            .unwrap_or_default();
        if id.is_empty() {
            format!("{:02}", i + 1)
        } else {
            id
        }
    }
    fn visible(&self) -> Vec<usize> {
        let q = self.query.to_lowercase();
        (0..self.count())
            .filter(|&i| {
                (!self.filter || self.favs.contains(&i))
                    && (q.is_empty()
                        || self.title(i).to_lowercase().contains(&q)
                        || self.code(i).to_lowercase().contains(&q))
            })
            .collect()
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
    fn remember(&self) {
        let _ = profiles::save(
            "preferences.dat",
            &json!({"selected":self.selected,"favorites":self.favs,"small":self.small,"dark":self.dark,"mode":match self.mode{Mode::Tun=>"tun",Mode::Proxy=>"proxy",Mode::Local=>"local"}}),
        );
    }
    pub unsafe fn update_edit(&mut self) {
        if self.edit.is_null() {
            return;
        }
        self.guard = true;
        ShowWindow(self.edit, SW_HIDE);
        SetWindowTextW(self.edit, w!(""));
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
            MoveWindow(
                self.edit,
                ((x + 15.) * s) as i32,
                ((y + h / 2. - 12.) * s) as i32,
                ((w - 52.) * s) as i32,
                (25. * s) as i32,
                1,
            );
            let new_font = CreateFontW(
                -(16. * s).round() as i32,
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
            SendMessageW(self.edit, WM_SETFONT, new_font as usize, 1);
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            self.font = new_font;
            ShowWindow(self.edit, SW_SHOW);
            SetFocus(self.edit);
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
        } else {
            Rect(28., if self.small { 183. } else { 161. }, w - 56., 44.)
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
        if self.page != p {
            self.tab_from = self.page;
            self.tab_at = Instant::now();
            self.animate();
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
    fn connect(&mut self) {
        if self.busy {
            return;
        }
        if self.count() == 0 {
            self.goto(3);
            return;
        }
        if self.mode == Mode::Tun && !engine::admin() {
            self.notify("Для TUN запустите приложение от имени администратора");
            return;
        }
        let p = self.items()[self.selected].clone();
        self.busy = true;
        self.reset();
        let old = self.core.take();
        let mode = self.mode;
        let serial = self.serial;
        let samples = self.samples.0.clone();
        let events = self.events.0.clone();
        thread::spawn(move || {
            let result = old
                .map_or(Ok(()), Core::close)
                .and_then(|_| Core::start(engine::core_path(), &p, mode, serial, samples, true));
            let _ = events.send(Event::Started(result));
        });
    }
    fn disconnect(&mut self) {
        if let Some(core) = self.core.take() {
            self.busy = true;
            self.reset();
            let tx = self.events.0.clone();
            thread::spawn(move || {
                let _ = tx.send(Event::Stopped(core.close()));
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
        thread::spawn(move || {
            let text = zeroize::Zeroizing::new(text);
            let _ = tx.send(Event::Imported(profiles::import(&text)));
        });
    }
    fn install(&mut self, data: Value) {
        if let Err(e) = profiles::save("profiles.dat", &data) {
            self.notify(e);
            return;
        }
        let old = self.title(self.selected);
        let liked: HashSet<String> = self.favs.iter().map(|i| self.title(*i)).collect();
        let skipped = data["skipped"].as_u64().unwrap_or(0);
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
                format!("Серверов: {}   ·   Пропущено: {}", self.count(), skipped)
            } else {
                format!("Добавлено серверов: {}", self.count())
            });
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut change = false;
        while let Ok(ev) = self.events.1.try_recv() {
            self.busy = false;
            change = true;
            match ev {
                Event::Started(Ok(core)) => {
                    self.core = Some(core);
                    self.animate();
                    self.at = Instant::now();
                    self.notice.clear()
                }
                Event::Stopped(Ok(())) => self.notice.clear(),
                Event::Imported(Ok(data)) => self.install(data),
                Event::Started(Err(e)) | Event::Stopped(Err(e)) | Event::Imported(Err(e)) => {
                    self.notify(e)
                }
            }
        }
        if self.core.as_mut().is_some_and(|c| !c.alive()) {
            drop(self.core.take());
            self.reset();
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
                    self.delay = delay;
                    self.test_failed = delay.is_none();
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
        if self.busy && !matches!(a, Act::Min | Act::Theme) {
            self.notify("Дождитесь завершения операции");
            return;
        }
        if !matches!(a, Act::Remove | Act::Submit) {
            self.confirm = None;
        }
        if !matches!(a, Act::Mode) {
            self.choosing = false;
        }
        match a {
            Act::Tab(t) => {
                self.notice.clear();
                self.goto(t)
            }
            Act::Min => unsafe {
                ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Act::Close => unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            },
            Act::Theme => {
                self.dark = !self.dark;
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
                self.remember();
                if self.page == 1 {
                    self.query.clear();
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
                    self.offset = 0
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
            Act::SetMode(m) => {
                if !self.active() {
                    self.mode = m;
                    self.remember();
                    if m == Mode::Tun && !engine::admin() {
                        self.notify("Для TUN нужен запуск от имени администратора")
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
    pub fn draw(&mut self, c: &Canvas) {
        self.hits.clear();
        let (w, h) = self.size();
        let mini = self.small;
        let mid = w / 2.;
        self.tabs(c);
        for (i, a) in [Act::Close, Act::Min, Act::Compact, Act::Theme]
            .into_iter()
            .enumerate()
        {
            let x = w - (if mini { 26. } else { 36. }) - i as f32 * if mini { 37. } else { 43. };
            let y = 36.;
            let r = Rect(x - 17., y - 17., 34., 34.);
            let hot = self.heat(a);
            if hot > 0. {
                c.dot(x, y, 17., mix(c.bg, c.hi, hot))
            }
            let col = mix(c.muted, c.ink, hot);
            match a {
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
            self.hits.push((r, a));
        }
        c.rounded(Rect(0., 71., w, 1.), 0., c.line);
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
                if self.active() && !self.test_failed {
                    c.dot(sx, y, 8., fade(c.ink, 34));
                    c.dot(sx, y, 4., c.ink)
                } else {
                    c.arc(sx, y, 4.2, 0., 360., 1.6, c.muted)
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
                let badge = if is_empty {
                    "—".to_string()
                } else {
                    self.code(self.selected)
                };
                let act = Act::Tab(1);
                c.rounded(rect, 20., mix(c.card, c.hi, self.heat(act)));
                c.dot(rect.0 + 21., sy + 19.5, 13., c.bg);
                c.center(
                    &badge,
                    Rect(rect.0 + 7., sy + 5., 28., 28.),
                    if is_empty { 18. } else { 11. },
                    true,
                    c.ink,
                );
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
                        let action = i.map(Act::Choose).unwrap_or(Act::Tab(1));
                        let on = i == Some(self.selected);
                        let hover = self.hover == Some(action);
                        if let Some(idx) = i {
                            if hover {
                                tip = Some(self.title(idx))
                            }
                        }
                        let title = i.map(|v| self.code(v)).unwrap_or_else(|| "+".into());
                        if on {
                            c.arc(qx, qy, 21., 0., 360., 1.3, c.ink)
                        }
                        c.dot(
                            qx,
                            qy,
                            18.,
                            if on {
                                c.ink
                            } else {
                                mix(c.card, c.hi, self.heat(action))
                            },
                        );
                        c.center(
                            &title,
                            Rect(qx - 18., qy - 18., 36., 36.),
                            if i.is_some() { 12. } else { 19. },
                            true,
                            if on { c.bg } else { c.muted },
                        );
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
                    let x = mid - 163.;
                    let y = ay - 140.;
                    c.rounded(Rect(x - 1., y - 1., 328., 203.), 18., c.line);
                    c.rounded(Rect(x, y, 326., 201.), 17., c.card);
                    for (i, (m, detail)) in [
                        (Mode::Proxy, "Для программ с прокси Windows"),
                        (Mode::Tun, "Весь компьютер · нужны права администратора"),
                        (Mode::Local, "Только для настроенных вручную программ"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let ry = y + 6. + i as f32 * 63.;
                        let action = Act::SetMode(m);
                        let r = Rect(x + 6., ry, 314., 61.);
                        if self.hover == Some(action) {
                            c.rounded(r, 12., c.hi)
                        }
                        if self.mode == m {
                            c.dot(x + 24., ry + 30., 4.5, c.ink)
                        } else {
                            c.arc(x + 24., ry + 30., 4.5, 0., 360., 1.4, c.muted)
                        }
                        c.text(
                            m.name(),
                            Rect(x + 39., ry + 7., 281., 24.),
                            15.,
                            true,
                            c.ink,
                            0,
                        );
                        c.text(
                            detail,
                            Rect(x + 39., ry + 30., 281., 22.),
                            12.,
                            false,
                            c.muted,
                            0,
                        );
                        self.hits.push((r, action));
                    }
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
        let label = ["Загрузка · Мбит/с", "Отдача · Мбит/с", "Задержка · мс"][n];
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
        let clear = Rect(r.0 + r.2 - 39., r.1 + (r.3 - 32.) / 2., 32., 32.);
        self.button(c, clear, Act::Clear, "×", false, false, 19.);
    }
    fn server_page(&mut self, c: &Canvas) {
        let (w, h) = self.size();
        let sm = self.small;
        c.text(
            "Серверы",
            Rect(23., 83., 160., 42.),
            if sm { 22. } else { 27. },
            true,
            c.ink,
            0,
        );
        let source = self.data["source"].as_str().is_some_and(|s| !s.is_empty());
        if source {
            self.button(
                c,
                Rect(w - 242., 87., 101., 35.),
                Act::Refresh,
                "Обновить",
                true,
                false,
                14.,
            )
        }
        self.button(
            c,
            Rect(w - 134., 87., 106., 35.),
            Act::Import,
            "Импорт",
            true,
            true,
            14.,
        );
        let y = if sm { 133. } else { 121. };
        self.button(
            c,
            Rect(28., y, 67., 31.),
            Act::Filter(false),
            "Все",
            !self.filter,
            false,
            13.,
        );
        self.button(
            c,
            Rect(98., y, 108., 31.),
            Act::Filter(true),
            "Избранное",
            self.filter,
            false,
            13.,
        );
        c.text(
            "Поиск по названию",
            Rect(w - 212., y, 180., 31.),
            13.,
            false,
            c.muted,
            2,
        );
        self.field(c);
        let list = self.visible();
        let count = list.len();
        let step = if sm { 5 } else { 10 };
        let gap = if sm { 0. } else { 16. };
        let cw = if sm { w - 56. } else { (w - 56. - gap) / 2. };
        let dy = if sm { 61. } else { 72. };
        if count == 0 {
            let msg = if self.count() == 0 {
                "Добавьте свою ссылку через «Импорт»"
            } else {
                "Ничего не найдено"
            };
            c.center(msg, Rect(10., 320., w - 20., 80.), 15., false, c.muted);
        }
        for (pos, i) in list.into_iter().skip(self.offset).take(step).enumerate() {
            let x = 28.
                + if sm {
                    0.
                } else {
                    (pos % 2) as f32 * (cw + gap)
                };
            let y = self.edit_rect().1 + 58. + (if sm { pos } else { pos / 2 }) as f32 * dy;
            let r = Rect(x, y, cw, dy - 5.);
            let mid = y + r.3 / 2.;
            let active = i == self.selected;
            let heat = self.heat(Act::Choose(i)).max(self.heat(Act::Star(i)));
            if active || heat > 0. {
                c.rounded(
                    r,
                    13.,
                    if active {
                        c.hi
                    } else {
                        mix(c.bg, c.card, heat)
                    },
                );
            }
            c.dot(x + 28., mid, 17., if active { c.ink } else { c.card });
            c.center(
                &self.code(i),
                Rect(x + 11., mid - 16., 34., 32.),
                12.,
                true,
                if active { c.bg } else { c.muted },
            );
            let label = self.title(i);
            c.text(
                &label,
                Rect(x + 53., mid - 23., cw - 107., 24.),
                15.,
                true,
                c.ink,
                0,
            );
            let mut details = self.items()[i]["out"]["type"]
                .as_str()
                .unwrap_or("")
                .to_ascii_uppercase();
            if active {
                details.push_str(if self.active() {
                    "   ·   Активен"
                } else {
                    "   ·   Выбран"
                });
                if let Some(ms) = self.delay {
                    details.push_str(&format!("   ·   {ms} мс"))
                }
            }
            c.text(
                &details,
                Rect(x + 53., mid + 1., cw - 100., 20.),
                12.,
                false,
                c.muted,
                0,
            );
            self.hits.push((Rect(x, y, cw - 45., r.3), Act::Choose(i)));
            let liked = self.favs.contains(&i);
            c.star(
                x + cw - 26.,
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
        } else {
            let text = format!(
                "{}–{} из {}",
                (self.offset + 1).min(count),
                (self.offset + step).min(count),
                count
            );
            c.center(
                &text,
                Rect(w / 2. - 83., h - 53., 166., 33.),
                13.,
                false,
                c.muted,
            );
            if self.offset > 0 {
                self.button(
                    c,
                    Rect(28., h - 53., 80., 33.),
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
                    Rect(w - 108., h - 53., 80., 33.),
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
