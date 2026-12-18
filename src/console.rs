use crate::{
    chrome::{self, Icon},
    journal::{Entry, Journal},
    paint::{Canvas, Rect},
    pt, redraw, work_area, BackBuffer,
};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*,
            Shell::SetWindowSubclass, WindowsAndMessaging::*,
        },
    },
};

const CLASS: PCWSTR = w!("LocalPanel.Journal");
const HINT: PCWSTR = w!("Поиск по адресу или ошибке");
const WIDTH: f32 = 860.;
const HEIGHT: f32 = 630.;
const PAD: f32 = 24.;
const RIGHT: f32 = WIDTH - PAD;
const INNER: f32 = PAD + 16.;
const CONTENT: f32 = WIDTH - 2. * PAD;
const SEARCH: Rect = Rect(280., 96., RIGHT - 280., 40.);
const ROW: f32 = 40.;
const TOP: f32 = 180.;
const COLUMN: [f32; 5] = [INNER, 136., 424., 512., 592.];
const HEADINGS: [&str; 5] = ["Время", "Адрес", "Протокол", "Порт", "Событие"];
fn cell(i: usize, y: f32, h: f32) -> Rect {
    let right = COLUMN.get(i + 1).copied().unwrap_or(RIGHT - 16.);
    Rect(COLUMN[i], y, right - COLUMN[i] - 16., h)
}
const PAGE: usize = 7;
thread_local! { static VIEW:RefCell<Option<View>>=const{RefCell::new(None)}; }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Close,
    Min,
    Pause,
    Clear,
    Search,
    Reset,
    Errors(bool),
    Select(u64),
    Prev,
    Next,
}

struct View {
    hwnd: HWND,
    edit: HWND,
    font: HFONT,
    brush: HBRUSH,
    buffer: Option<BackBuffer>,
    scale: f32,
    dark: bool,
    log: Journal,
    revision: u64,
    rows: Vec<Entry>,
    query: String,
    errors: bool,
    paused: bool,
    offset: usize,
    selected: Option<u64>,
    hover: Option<Action>,
    press: Option<Action>,
    hits: Vec<(Rect, Action)>,
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            if !self.brush.is_null() {
                DeleteObject(self.brush);
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
    }
}

impl View {
    fn new(hwnd: HWND, edit: HWND, log: Journal, dark: bool) -> Self {
        let mut view = Self {
            hwnd,
            edit,
            font: null_mut(),
            brush: null_mut(),
            buffer: None,
            scale: 1.,
            dark,
            log,
            revision: 0,
            rows: vec![],
            query: String::new(),
            errors: false,
            paused: false,
            offset: 0,
            selected: None,
            hover: None,
            press: None,
            hits: vec![],
        };
        view.refresh();
        view
    }
    fn refresh(&mut self) -> bool {
        if self.paused {
            return false;
        }
        let Some(rows) = self.log.snapshot(&mut self.revision) else {
            return false;
        };
        self.rows = rows;
        if let Some(id) = self.selected {
            if !self.rows.iter().any(|r| r.id == id) {
                self.selected = None;
            }
        }
        true
    }
    fn matches(&self, row: &Entry) -> bool {
        self.query.is_empty()
            || row.host.to_lowercase().contains(&self.query)
            || row.status.to_lowercase().contains(&self.query)
            || row.network.to_lowercase().contains(&self.query)
            || row.question().eq_ignore_ascii_case(&self.query)
            || row.family.to_lowercase().contains(&self.query)
            || row.port.is_some_and(|p| p.to_string() == self.query)
    }
    fn page(&mut self, forward: bool) {
        let count = self
            .rows
            .iter()
            .filter(|r| self.matches(r) && (!self.errors || r.error))
            .count();
        let limit = count.saturating_sub(1) / PAGE * PAGE;
        self.offset = if forward {
            (self.offset + PAGE).min(limit)
        } else {
            self.offset.saturating_sub(PAGE)
        };
        self.selected = None;
        if self.offset > 0 {
            self.paused = true;
        }
    }
    fn hit(&self, x: f32, y: f32) -> Option<Action> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.inside(x, y))
            .map(|(_, a)| *a)
    }
    unsafe fn act(&mut self, a: Action) {
        match a {
            Action::Min => {
                ShowWindow(self.hwnd, SW_MINIMIZE);
            }
            Action::Close => {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
            Action::Pause => {
                self.paused = !self.paused;
                if !self.paused {
                    self.offset = 0;
                    self.selected = None;
                    self.refresh();
                }
            }
            Action::Search => {
                SetFocus(self.edit);
            }
            Action::Reset => {
                SetWindowTextW(self.edit, w!(""));
                self.query.clear();
                self.selected = None;
                self.offset = 0;
                SetFocus(self.edit);
            }
            Action::Clear => {
                self.log.clear();
                self.paused = false;
                self.selected = None;
                self.offset = 0;
                self.refresh();
                crate::typeface::clear_cache();
            }
            Action::Errors(errors) => {
                self.errors = errors;
                self.offset = 0;
                self.selected = None;
            }
            Action::Select(id) => {
                self.selected = Some(id);
            }
            Action::Prev => self.page(false),
            Action::Next => self.page(true),
        }
        redraw(self.hwnd);
    }
    fn button(&mut self, c: &Canvas, r: Rect, a: Action, title: &str) {
        c.rounded(
            r,
            r.3 / 2.,
            if self.hover == Some(a) || self.press == Some(a) {
                c.hi
            } else {
                c.card
            },
        );
        c.center(title, r, 13., true, c.ink);
        self.hits.push((r, a));
    }
    fn toolbar(&mut self, c: &Canvas, total: usize, failures: usize) {
        chrome::caption_divider(c, WIDTH);
        for a in [Action::Min, Action::Close] {
            let close = a == Action::Close;
            let r = chrome::caption_rect(WIDTH, close);
            let hot = self.hover == Some(a) || self.press == Some(a);
            chrome::caption_button(c, r, r.1 + r.3 * 0.5, close, if hot { 1. } else { 0. });
            self.hits.push((r, a));
        }
        let y = 60.;
        chrome::icon(c, Icon::Terminal, PAD + 8., y, c.ink);
        c.text(
            "Консоль",
            Rect(PAD + 28., y - 18., 200., 36.),
            22.,
            true,
            c.ink,
            0,
        );
        let mut edge = RIGHT;
        let (pause, label) = if self.paused {
            (Icon::Resume, "Продолжить")
        } else {
            (Icon::Pause, "Пауза")
        };
        for (action, icon, title) in [
            (Action::Clear, Icon::Clear, "Очистить"),
            (Action::Pause, pause, label),
        ] {
            let text = c.width(title, 13., true).ceil();
            let width = text + 2. * 16. + 16. + 8.;
            let rect = Rect(edge - width, y - 16., width, 32.);
            let active = action == Action::Pause && self.paused;
            let hot = self.hover == Some(action) || self.press == Some(action);
            let ink = if active { c.bg } else { c.ink };
            c.rounded(
                rect,
                16.,
                if active {
                    c.ink
                } else if hot {
                    c.hi
                } else {
                    c.card
                },
            );
            chrome::icon(c, icon, rect.0 + 24., y, ink);
            c.text(
                title,
                Rect(rect.0 + 40., rect.1, text + 2., rect.3),
                13.,
                true,
                ink,
                0,
            );
            self.hits.push((rect, action));
            edge = rect.0 - 8.;
        }
        c.rounded(Rect(PAD, 96., 240., 40.), 13., c.card);
        for (r, errors, title, count) in [
            (Rect(PAD + 4., 100., 100., 32.), false, "Все", total),
            (Rect(PAD + 104., 100., 132., 32.), true, "Ошибки", failures),
        ] {
            let a = Action::Errors(errors);
            let active = self.errors == errors;
            if active {
                c.rounded(r, 10., c.line);
                c.rounded(r.shrink(1.), 9., if self.dark { c.hi } else { c.bg });
            } else if self.hover == Some(a) {
                c.rounded(r, 10., c.hi);
            }
            let count = count.to_string();
            let tw = c.width(title, 13., true);
            let nw = c.width(&count, 12., false);
            let left = r.0 + (r.2 - tw - nw - 8.) / 2.;
            c.text(
                title,
                Rect(left, r.1, tw + 1., r.3),
                13.,
                true,
                if active { c.ink } else { c.muted },
                0,
            );
            c.text(
                &count,
                Rect(left + tw + 8., r.1, nw + 1., r.3),
                12.,
                false,
                c.muted,
                0,
            );
            self.hits.push((r, a));
        }
        c.rounded(SEARCH, 13., c.card);
        let (sx, sy) = (SEARCH.0 + 18., SEARCH.1 + SEARCH.3 / 2.);
        c.arc(sx, sy - 1., 5.8, 0., 360., 1.6, c.muted);
        c.stroke(&[(sx + 4., sy + 3.), (sx + 8., sy + 7.)], 1.6, c.muted);
        self.hits.push((SEARCH, Action::Search));
        if !self.query.is_empty() {
            cross(c, RIGHT - 20., sy);
            self.hits
                .push((Rect(RIGHT - 36., sy - 16., 32., 32.), Action::Reset));
        }
    }
    fn draw(&mut self, c: &Canvas) {
        c.clear();
        self.hits.clear();
        let mut ids: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| self.matches(r))
            .map(|(i, _)| i)
            .collect();
        let total = ids.len();
        let failures = ids.iter().filter(|&&i| self.rows[i].error).count();
        if self.errors {
            ids.retain(|&i| self.rows[i].error);
        }
        self.toolbar(c, total, failures);
        let count = ids.len();
        self.offset = self.offset.min(count.saturating_sub(1) / PAGE * PAGE);
        let visible = &ids[self.offset..(self.offset + PAGE).min(count)];
        for (i, title) in HEADINGS.iter().enumerate() {
            c.text(title, cell(i, 144., 32.), 12., true, c.muted, 0);
        }
        c.rounded(Rect(PAD, 175., CONTENT, 1.), 0., c.line);
        let focus = self
            .selected
            .and_then(|id| ids.iter().find(|&&i| self.rows[i].id == id))
            .or_else(|| visible.first());
        for (n, &i) in visible.iter().enumerate() {
            let row = &self.rows[i];
            let y = TOP + n as f32 * ROW;
            let r = Rect(PAD, y, CONTENT, ROW);
            let a = Action::Select(row.id);
            if focus == Some(&i) || self.hover == Some(a) {
                c.rounded(r, 10., if focus == Some(&i) { c.hi } else { c.card });
            }
            c.text(&row.time, cell(0, y, ROW), 13., false, c.muted, 0);
            c.text(&row.host, cell(1, y, ROW), 13., true, c.ink, 0);
            c.text(row.network, cell(2, y, ROW), 13., false, c.muted, 0);
            let port = row
                .port
                .map(|p| p.to_string())
                .unwrap_or_else(|| "—".into());
            c.text(&port, cell(3, y, ROW), 13., false, c.muted, 0);
            let error_ink = if self.dark { 0xffff8383 } else { 0xffb52630 };
            let ink = if row.error {
                error_ink
            } else if focus == Some(&i) {
                c.ink
            } else {
                c.muted
            };
            let mut status = cell(4, y, ROW);
            if row.repeats > 1 {
                let count = format!("×{}", row.repeats);
                let width = c.width(&count, 12., true).ceil() + 4.;
                c.text(
                    &count,
                    Rect(status.0 + status.2 - width, y, width, ROW),
                    12.,
                    true,
                    c.muted,
                    2,
                );
                status.2 -= width + 6.;
            }
            c.text(row.status, status, 13., row.error, ink, 0);
            if focus == Some(&i) {
                let x = RIGHT - 20.;
                let mid = y + ROW / 2.;
                c.stroke(
                    &[(x - 2., mid - 4.), (x + 2., mid), (x - 2., mid + 4.)],
                    1.5,
                    c.muted,
                );
            }
            self.hits.push((r, a));
        }
        if visible.is_empty() {
            let (title, hint) = if !self.query.is_empty() {
                ("Ничего не найдено", "Измените запрос или сбросьте фильтр.")
            } else if self.errors {
                ("Ошибок нет", "Здесь появятся ошибки подключения и DNS.")
            } else if self.paused {
                (
                    "Обновление приостановлено",
                    "Нажмите «Продолжить», чтобы увидеть новые события.",
                )
            } else {
                (
                    "Пока нет событий",
                    "Подключитесь и откройте сайт через Panel.",
                )
            };
            c.center(title, Rect(PAD, 283., CONTENT, 36.), 20., true, c.ink);
            c.center(hint, Rect(PAD, 322., CONTENT, 26.), 14., false, c.muted);
        }
        let details = TOP + ROW * PAGE as f32 + 12.;
        c.rounded(Rect(PAD, details, CONTENT, 84.), 14., c.card);
        let (title, detail) = if let Some(&i) = focus {
            let row = &self.rows[i];
            let mut meta = row.network.to_string();
            if !row.question().is_empty() {
                meta.push_str(&format!(" {}", row.question()));
            }
            if !row.family.is_empty() {
                meta.push_str(&format!("  ·  {}", row.family));
            }
            if let Some(port) = row.port {
                meta.push_str(&format!("  ·  {port}"));
            }
            meta.push_str(&format!("  ·  {}", row.time));
            c.text(
                &meta,
                Rect(RIGHT - 244., details + 12., 228., 24.),
                12.,
                false,
                c.muted,
                2,
            );
            (row.host.as_str(), row.detail)
        } else {
            (
                "Подробности соединения",
                "Выберите строку, чтобы увидеть причину ошибки или состояние запроса.",
            )
        };
        c.text(
            title,
            Rect(INNER, details + 12., CONTENT - 280., 24.),
            14.,
            true,
            c.ink,
            0,
        );
        c.text(
            detail,
            Rect(INNER, details + 40., CONTENT - 32., 28.),
            13.,
            false,
            c.muted,
            0,
        );
        c.text(
            if self.paused {
                "Список на паузе, запись продолжается"
            } else {
                "Последние 500 событий хранятся в памяти"
            },
            Rect(PAD, 572., 390., 34.),
            12.,
            false,
            c.muted,
            0,
        );
        if count > PAGE {
            let text = format!(
                "{}–{} из {}",
                self.offset + 1,
                self.offset + visible.len(),
                count
            );
            c.text(
                &text,
                Rect(RIGHT - 360., 572., 160., 34.),
                13.,
                false,
                c.muted,
                2,
            );
            if self.offset > 0 {
                self.button(c, Rect(RIGHT - 184., 572., 88., 34.), Action::Prev, "Назад");
            }
            if self.offset + PAGE < count {
                self.button(c, Rect(RIGHT - 88., 572., 88., 34.), Action::Next, "Далее");
            }
        }
    }
}

fn cross(c: &Canvas, x: f32, y: f32) {
    for sign in [-1., 1.] {
        c.stroke(
            &[(x - 4.5, y - 4.5 * sign), (x + 4.5, y + 4.5 * sign)],
            1.55,
            c.muted,
        );
    }
}

impl View {
    unsafe fn theme(&mut self, dark: bool) {
        self.dark = dark;
        if !self.brush.is_null() {
            DeleteObject(self.brush);
        }
        self.brush = CreateSolidBrush(if dark { 0x1c1c1c } else { 0xf6f6f6 });
        InvalidateRect(self.edit, null(), 1);
        redraw(self.hwnd);
    }
    unsafe fn layout(&mut self, anchor: RECT) {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..zeroed()
        };
        let monitor = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
        let area = if GetMonitorInfoW(monitor, &mut info) != 0 {
            info.rcWork
        } else {
            work_area()
        };
        let scale = (GetDpiForWindow(self.hwnd) as f32 / 96.)
            .min((area.right - area.left - 16) as f32 / WIDTH)
            .min((area.bottom - area.top - 16) as f32 / HEIGHT)
            .max(0.55);
        self.scale = scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (w, h) = (px(WIDTH), px(HEIGHT));
        SetWindowPos(
            self.hwnd,
            null_mut(),
            ((anchor.left + anchor.right - w) / 2)
                .max(area.left)
                .min(area.right - w),
            ((anchor.top + anchor.bottom - h) / 2)
                .max(area.top)
                .min(area.bottom - h),
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let font = CreateFontW(
            -px(14.),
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
        SendMessageW(self.edit, WM_SETFONT, font as usize, 0);
        if !self.font.is_null() {
            DeleteObject(self.font);
        }
        self.font = font;
        MoveWindow(
            self.edit,
            px(SEARCH.0 + 38.),
            px(SEARCH.1 + SEARCH.3 * 0.5) - px(19.) / 2,
            px(SEARCH.2 - 74.),
            px(19.),
            0,
        );
        InvalidateRect(self.edit, null(), 1);
        redraw(self.hwnd);
    }
    unsafe fn paint(&mut self, dc: HDC) {
        let size = (
            (WIDTH * self.scale).round() as i32,
            (HEIGHT * self.scale).round() as i32,
        );
        if self.buffer.as_ref().is_none_or(|b| b.size != size) {
            self.buffer = BackBuffer::new(dc, size);
        }
        if let Some(mem) = self.buffer.as_ref().map(|b| b.dc) {
            self.draw(&Canvas::new(mem, self.dark, self.scale));
            BitBlt(dc, 0, 0, size.0, size.1, mem, 0, 0, SRCCOPY);
        }
    }
}

pub fn dark_hint(hwnd: HWND) -> Option<(HBRUSH, HFONT, PCWSTR)> {
    VIEW.with(|cell| {
        let state = cell.try_borrow().ok()?;
        let v = state.as_ref()?;
        (v.edit == hwnd && v.dark).then_some((v.brush, v.font, HINT))
    })
}
pub fn set_theme(dark: bool) {
    VIEW.with(|cell| {
        if let Some(view) = cell.borrow_mut().as_mut() {
            unsafe { view.theme(dark) }
        }
    });
}
pub fn close() {
    if let Some(v) = VIEW.with(|cell| cell.take()) {
        unsafe {
            KillTimer(v.hwnd, 1);
            DestroyWindow(v.hwnd);
        }
    }
}

pub fn open(parent: HWND, log: Journal, dark: bool) -> bool {
    unsafe {
        if let Some((hwnd, edit)) = VIEW.with(|s| s.borrow().as_ref().map(|v| (v.hwnd, v.edit))) {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
            SetFocus(edit);
            return true;
        }
        let module = GetModuleHandleW(null());
        RegisterClassW(&WNDCLASSW {
            hInstance: module,
            lpfnWndProc: Some(wnd),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadIconW(module, 101usize as *const u16),
            ..zeroed()
        });
        let mut anchor = zeroed();
        GetWindowRect(parent, &mut anchor);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            CLASS,
            w!("Panel — Консоль"),
            WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            anchor.left,
            anchor.top,
            WIDTH as i32,
            HEIGHT as i32,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if hwnd.is_null() {
            return false;
        }
        let edit = CreateWindowExW(
            0,
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_TABSTOP | WS_VISIBLE | ES_AUTOHSCROLL as u32,
            0,
            0,
            1,
            1,
            hwnd,
            null_mut(),
            module,
            null(),
        );
        if edit.is_null() {
            DestroyWindow(hwnd);
            return false;
        }
        SetWindowSubclass(edit, Some(crate::edit_proc), 1, 0);
        SendMessageW(edit, EM_SETCUEBANNER, 1, HINT as isize);
        SendMessageW(edit, EM_SETLIMITTEXT, 256, 0);
        let mut view = View::new(hwnd, edit, log, dark);
        view.theme(dark);
        view.layout(anchor);
        DwmSetWindowAttribute(hwnd, 33, (&2i32 as *const i32).cast(), 4);
        DwmSetWindowAttribute(hwnd, 34, (&0xfffffffeu32 as *const u32).cast(), 4);
        VIEW.with(|s| s.replace(Some(view)));
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
        SetTimer(hwnd, 1, 250, None);
        SetFocus(edit);
        true
    }
}

pub fn key(msg: &MSG) -> bool {
    VIEW.with(|cell| unsafe {
        let mut state = cell.borrow_mut();
        let Some(v) = state.as_mut() else {
            return false;
        };
        if msg.hwnd != v.hwnd && msg.hwnd != v.edit {
            return false;
        }
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        match msg.wParam as u16 {
            VK_ESCAPE if !v.query.is_empty() => v.act(Action::Reset),
            VK_ESCAPE => v.act(Action::Close),
            VK_NEXT => v.act(Action::Next),
            VK_PRIOR => v.act(Action::Prev),
            0x46 | 0x4c | 0x41 if ctrl => {
                SetFocus(v.edit);
                SendMessageW(v.edit, EM_SETSEL, 0, -1);
            }
            _ => return false,
        }
        true
    })
}

unsafe extern "system" fn wnd(hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_ERASEBKGND {
        return 1;
    }
    if m == WM_CLOSE {
        close();
        return 0;
    }
    let result = VIEW.with(|cell| -> Option<LRESULT> {
        let mut state = cell.try_borrow_mut().ok()?;
        let v = state.as_mut()?;
        match m {
            WM_PAINT => {
                let mut ps = zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                if !dc.is_null() {
                    v.paint(dc);
                }
                EndPaint(hwnd, &ps);
            }
            WM_TIMER => {
                if IsIconic(hwnd) == 0 && v.refresh() {
                    redraw(hwnd);
                }
            }
            WM_CTLCOLOREDIT => {
                SetTextColor(wp as HDC, if v.dark { 0xfafafa } else { 0x101010 });
                SetBkColor(wp as HDC, if v.dark { 0x1c1c1c } else { 0xf6f6f6 });
                return Some(v.brush as isize);
            }
            WM_COMMAND if (wp >> 16) as u32 == EN_CHANGE => {
                let mut text = [0u16; 257];
                let n = GetWindowTextW(v.edit, text.as_mut_ptr(), text.len() as i32);
                v.query = String::from_utf16_lossy(&text[..n.max(0) as usize]).to_lowercase();
                v.offset = 0;
                v.selected = None;
                redraw(hwnd);
            }
            WM_NCHITTEST => {
                let (x, y) = pt(lp, 1.);
                let mut p = POINT {
                    x: x as i32,
                    y: y as i32,
                };
                ScreenToClient(hwnd, &mut p);
                let (x, y) = (p.x as f32 / v.scale, p.y as f32 / v.scale);
                return Some(if y < 88. && v.hit(x, y).is_none() {
                    HTCAPTION
                } else {
                    HTCLIENT
                } as isize);
            }
            WM_MOUSEMOVE => {
                let (x, y) = pt(lp, v.scale);
                let a = v.hit(x, y);
                if v.hover != a {
                    v.hover = a;
                    redraw(hwnd);
                }
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
                SetCursor(LoadCursorW(
                    null_mut(),
                    if a.is_some() { IDC_HAND } else { IDC_ARROW },
                ));
            }
            0x02a3 => {
                v.hover = None;
                redraw(hwnd);
            }
            WM_LBUTTONDOWN => {
                let (x, y) = pt(lp, v.scale);
                v.press = v.hit(x, y);
                SetCapture(hwnd);
            }
            WM_LBUTTONUP => {
                ReleaseCapture();
                let (x, y) = pt(lp, v.scale);
                if let Some(a) = v.press.take().filter(|&a| v.hit(x, y) == Some(a)) {
                    v.act(a);
                }
            }
            WM_MOUSEWHEEL => v.act(if (wp >> 16) as i16 > 0 {
                Action::Prev
            } else {
                Action::Next
            }),
            WM_DPICHANGED => v.layout(*(lp as *const RECT)),
            _ => return None,
        }
        Some(0)
    });
    result.unwrap_or_else(|| DefWindowProcW(hwnd, m, wp, lp))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_and_rows_share_column_boundaries() {
        for i in 0..COLUMN.len() {
            let heading = cell(i, 144., 32.);
            let bottom = cell(i, TOP + (PAGE - 1) as f32 * ROW, ROW);
            assert_eq!(heading.0, bottom.0);
            assert_eq!(heading.2, bottom.2);
            assert!(bottom.0 + bottom.2 <= COLUMN.get(i + 1).copied().unwrap_or(RIGHT) - 16.);
        }
        assert_eq!(SEARCH.0 + SEARCH.2, RIGHT);
        assert!(TOP + PAGE as f32 * ROW + 12. + 84. + 16. + 34. <= HEIGHT - PAD);
    }
    #[test]
    fn pause_keeps_the_view_stable_and_search_matches_errors() {
        let log = Journal::default();
        let line =
            b"INFO[0000] [32 0ms] inbound/mixed[in]: inbound connection to demo.example:443\n";
        log.read(1, &line[..]);
        let mut v = View::new(null_mut(), null_mut(), log.clone(), false);
        v.query = "demo".into();
        assert!(v.matches(&v.rows[0]));
        v.paused = true;
        log.read(
            1,
            b"ERROR[0001] [32 1s] context deadline exceeded\n".as_slice(),
        );
        assert!(!v.refresh());
        assert!(!v.rows[0].error);
        v.paused = false;
        assert!(v.refresh());
        v.query = "тайм".into();
        assert!(v.matches(&v.rows[0]) && v.rows[0].error);
        v.query.clear();
        for _ in 0..PAGE {
            log.error("Ошибка");
        }
        v.refresh();
        v.page(true);
        assert_eq!(v.offset, PAGE);
        assert!(v.paused);
        v.page(false);
        assert_eq!(v.offset, 0);
    }
}
