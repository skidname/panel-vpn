#![windows_subsystem = "windows"]
mod chrome;
mod console;
mod country;
mod diagnostics;
mod earth;
#[cfg_attr(feature = "arch-desktop", path = "arch_engine.rs")]
mod engine;
mod journal;
mod paint;
mod profiles;
mod routes;
mod transition;
mod tray;
mod typeface;
mod ui;
mod updates;
#[cfg_attr(feature = "arch-desktop", path = "arch_access.rs")]
mod zapret;
use paint::Canvas;
use std::result::Result::Ok;
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use ui::{Act, App};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*, GdiPlus::*},
        System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass, ShellExecuteW},
            WindowsAndMessaging::*,
        },
    },
};
thread_local! {static STATE:RefCell<Option<App>>=const{RefCell::new(None)};}
const CLASS: windows_sys::core::PCWSTR = w!("LocalPanel.SingleWindow.v1");
const WM_ENGINE_EVENT: u32 = WM_APP + 1;
const WM_BROWSE_ROUTE: u32 = WM_APP + 3;
const WM_RULES_FILE: u32 = WM_APP + 4;
fn wake_window(hwnd: usize) {
    if hwnd != 0 {
        unsafe {
            PostMessageW(hwnd as HWND, WM_ENGINE_EVENT, 0, 0);
        }
    }
}
unsafe fn work_area() -> RECT {
    let mut rect: RECT = zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut rect as *mut RECT).cast(), 0);
    rect
}
unsafe fn target_rect(a: &mut App) -> RECT {
    let rect = work_area();
    let (w, h) = a.size();
    let dw = rect.right - rect.left;
    let dh = rect.bottom - rect.top;
    a.scale = (GetDpiForWindow(a.hwnd) as f32 / 96.)
        .min((dw - 14) as f32 / w)
        .min((dh - 12) as f32 / h)
        .max(0.55);
    let (w, h) = ((w * a.scale).round() as i32, (h * a.scale).round() as i32);
    let mut old: RECT = zeroed();
    GetWindowRect(a.hwnd, &mut old);
    let (x, y) = if IsWindowVisible(a.hwnd) != 0 {
        (
            (old.left + old.right - w) / 2,
            (old.top + old.bottom - h) / 2,
        )
    } else {
        (rect.left + (dw - w) / 2, rect.top + (dh - h) / 2)
    };
    let left = x.clamp(rect.left, (rect.right - w).max(rect.left));
    let top = y.clamp(rect.top, (rect.bottom - h).max(rect.top));
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}
unsafe fn apply_bounds(hwnd: HWND, r: RECT) {
    SetWindowPos(
        hwnd,
        null_mut(),
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
    );
}
unsafe fn fit(a: &mut App) {
    let r = target_rect(a);
    apply_bounds(a.hwnd, r);
    a.update_tooltips();
}
struct BackBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    size: (i32, i32),
}
impl BackBuffer {
    unsafe fn new(target: HDC, size: (i32, i32)) -> Option<Self> {
        Self::from_bitmap(target, size, CreateCompatibleBitmap(target, size.0, size.1))
    }

    unsafe fn from_bitmap(target: HDC, size: (i32, i32), bitmap: HBITMAP) -> Option<Self> {
        if bitmap.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(target);
        if dc.is_null() {
            DeleteObject(bitmap);
            return None;
        }
        let old = SelectObject(dc, bitmap);
        Some(Self {
            dc,
            bitmap,
            old,
            size,
        })
    }
}
impl Drop for BackBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

unsafe fn render(a: &mut App, dc: HDC, area: RECT) {
    let (w, h) = a.size();
    let size = ((w * a.scale).round() as i32, (h * a.scale).round() as i32);
    let fresh = a.buffer.as_ref().is_none_or(|b| b.size != size);
    if fresh {
        a.buffer = BackBuffer::new(dc, size);
    }
    let Some(mem) = a.buffer.as_ref().map(|b| b.dc) else {
        a.debug_painted(false);
        return;
    };
    {
        let c = Canvas::new(mem, a.dark, a.scale);
        if !fresh
            && !a.in_transition()
            && !a.hits.is_empty()
            && area.bottom <= (70. * a.scale).ceil() as i32
        {
            c.rounded(paint::Rect(-1., -1., w + 2., 73.), 0., c.bg);
            a.header(&c, false);
        } else if let Some(r) = a
            .progress_region()
            .filter(|r| !a.hits.is_empty() && EqualRect(&area, &physical_rect(*r, a.scale)) != 0)
        {
            a.draw_progress(&c, r);
        } else {
            a.draw(&c);
        }
    }
    transition::compose(a);
    let presented = BitBlt(
        dc,
        area.left,
        area.top,
        area.right - area.left,
        area.bottom - area.top,
        mem,
        area.left,
        area.top,
        SRCCOPY,
    );
    a.debug_painted(presented != 0);
    // The EDIT paints independently. Reveal it only after its parent surface
    // and the search field background have been copied to the real window.
    a.reveal_edit();
}

// Match the monitor's refresh interval and keep deadlines independent of render time.
struct Frames {
    timer: HANDLE,
    next: Option<Instant>,
    period: Duration,
    monitor: HMONITOR,
}
impl Frames {
    unsafe fn new() -> Self {
        Self {
            timer: CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            ),
            next: None,
            period: Duration::from_secs_f64(1. / 60.),
            monitor: null_mut(),
        }
    }
    unsafe fn begin(&mut self, hwnd: HWND) {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if self.monitor != monitor {
            self.monitor = monitor;
            self.period = Duration::from_secs_f64(1. / 60.);
            let mut info: MONITORINFOEXW = zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            let mut mode: DEVMODEW = zeroed();
            mode.dmSize = size_of::<DEVMODEW>() as u16;
            if GetMonitorInfoW(monitor, &mut info.monitorInfo) != 0
                && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode)
                    != 0
                && mode.dmDisplayFrequency >= 24
            {
                self.period = Duration::from_secs_f64(1. / mode.dmDisplayFrequency.min(500) as f64);
            }
        }
        self.schedule(Instant::now() + self.period);
    }
    unsafe fn schedule(&mut self, deadline: Instant) {
        self.next = Some(deadline);
        let due = -((deadline
            .saturating_duration_since(Instant::now())
            .as_nanos()
            / 100)
            .max(1) as i64);
        if !self.timer.is_null() && SetWaitableTimer(self.timer, &due, 0, None, null(), 0) == 0 {
            CloseHandle(self.timer);
            self.timer = null_mut();
        }
    }
    unsafe fn next_message(&mut self, hwnd: HWND, msg: &mut MSG) -> bool {
        loop {
            let animate = STATE.with(|s| s.borrow().as_ref().is_some_and(App::animating));
            let hidden = IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0;
            if hidden || (!animate && self.next.is_none()) {
                self.next = None;
                return GetMessageW(msg, null_mut(), 0, 0) > 0;
            }
            if self.next.is_none() {
                self.begin(hwnd);
            }
            let next = self.next.unwrap();
            let now = Instant::now();
            if now >= next || !animate {
                if !transition::advance(hwnd) {
                    let area = STATE.with(|s| {
                        s.borrow().as_ref().and_then(|a| {
                            a.progress_region()
                                .map(|r| physical_rect(r, a.scale))
                                .or_else(|| header_area(a))
                        })
                    });
                    InvalidateRect(hwnd, area.as_ref().map_or(null(), std::ptr::from_ref), 0);
                    UpdateWindow(hwnd);
                }
                if animate {
                    // A missed deadline must not cost another full refresh interval.
                    self.schedule((next + self.period).max(Instant::now()));
                } else {
                    self.next = None;
                }
                if PeekMessageW(msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    return msg.message != WM_QUIT;
                }
                continue;
            }
            if PeekMessageW(msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                return msg.message != WM_QUIT;
            }
            let count = u32::from(!self.timer.is_null());
            let timeout = (next - now).as_millis() as u32 + 1;
            MsgWaitForMultipleObjectsEx(
                count,
                &self.timer,
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
        }
    }
}
fn physical_rect(r: paint::Rect, scale: f32) -> RECT {
    RECT {
        left: (r.0 * scale).floor() as i32,
        top: (r.1 * scale).floor() as i32,
        right: ((r.0 + r.2) * scale).ceil() as i32,
        bottom: ((r.1 + r.3) * scale).ceil() as i32,
    }
}
fn header_area(a: &App) -> Option<RECT> {
    a.header_only().then_some(RECT {
        left: 0,
        top: 0,
        right: (a.size().0 * a.scale).ceil() as i32,
        bottom: (70. * a.scale).floor() as i32,
    })
}
unsafe fn redraw_hover(a: &App) {
    let area = header_area(a);
    InvalidateRect(a.hwnd, area.as_ref().map_or(null(), std::ptr::from_ref), 0);
}
impl Drop for Frames {
    fn drop(&mut self) {
        if !self.timer.is_null() {
            unsafe {
                CloseHandle(self.timer);
            }
        }
    }
}
fn pt(l: LPARAM, s: f32) -> (f32, f32) {
    ((l as i16) as f32 / s, ((l >> 16) as i16) as f32 / s)
}
unsafe fn redraw(hwnd: HWND) {
    InvalidateRect(hwnd, null(), 0);
}
fn restore_window(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, SW_RESTORE);
        SetForegroundWindow(hwnd);
        redraw(hwnd);
    }
}
// Windows uses the system gray for a native cue even on our dark edit background.
// EDIT requests colours synchronously, including while App is mutably borrowed
// during layout, keyboard focus changes and native text entry.
const EDIT_DARK: isize = 1;
const EDIT_SEARCH: isize = 2;
const EDIT_SHORT: isize = 4;
const EDIT_OWNED: isize = 8;
const EDIT_ROUTES: isize = 16;
const EDIT_ROUTE_INPUT: isize = 32;
const MOUSE_LEAVE: u32 = 0x02A3;

// The native EDIT owns the middle of a search box. Crossing into it should
// keep the same highlight as the icon and the surrounding padding.
unsafe fn search_hover(a: &mut App) {
    let mut p: POINT = zeroed();
    let next = if a.searching() && GetCursorPos(&mut p) != 0 {
        let under = WindowFromPoint(p);
        if under == a.edit && !a.edit.is_null() {
            Some(Act::Search)
        } else if under == a.hwnd && ScreenToClient(a.hwnd, &mut p) != 0 {
            a.hit(p.x as f32 / a.scale, p.y as f32 / a.scale)
        } else {
            None
        }
    } else {
        None
    };
    if next != a.hover {
        a.change_hover(next);
        redraw_hover(a);
    }
}
unsafe fn style_edit(a: &App) {
    let mut flags = EDIT_OWNED;
    if a.dark {
        flags |= EDIT_DARK;
    }
    if a.searching() {
        flags |= EDIT_SEARCH;
    }
    if a.small || a.picker {
        flags |= EDIT_SHORT;
    }
    if a.page == ui::ROUTES {
        flags |= if a.adding_route() {
            EDIT_ROUTE_INPUT
        } else {
            EDIT_ROUTES
        };
    }
    SetWindowLongPtrW(a.edit, GWLP_USERDATA, flags);
}
unsafe fn edit_colors(dc: HDC, flags: isize) -> HBRUSH {
    let dark = flags & EDIT_DARK != 0;
    let bg = if dark { 0x1c1c1c } else { 0xf6f6f6 };
    SetTextColor(dc, if dark { 0xfafafa } else { 0x101010 });
    SetBkColor(dc, bg);
    SetDCBrushColor(dc, bg);
    GetStockObject(DC_BRUSH)
}
fn profile_lines(raw: &[u16], text: &mut Vec<u16>) {
    for (i, &unit) in raw.iter().enumerate() {
        if unit == 10 && i > 0 && raw[i - 1] == 13 {
            continue;
        }
        text.push(if unit == 10 || unit == 13 {
            0x2028
        } else {
            unit
        });
    }
}

// A native single-line password EDIT otherwise drops everything after the first
// newline on paste. Preserve boundaries as one masked character per line break.
unsafe fn paste_profiles(hwnd: HWND) {
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};
    if OpenClipboard(hwnd) == 0 {
        return;
    }
    let mem = GetClipboardData(13); // CF_UNICODETEXT
    let mut text = zeroize::Zeroizing::new(Vec::<u16>::new());
    if !mem.is_null() {
        let ptr = GlobalLock(mem) as *const u16;
        if !ptr.is_null() {
            let raw = std::slice::from_raw_parts(ptr, (GlobalSize(mem) / 2).min(131074));
            if let Some(end) = raw.iter().position(|&x| x == 0) {
                profile_lines(&raw[..end], &mut text);
            }
            GlobalUnlock(mem);
        }
    }
    CloseClipboard();
    let (mut lo, mut hi) = (0u32, 0u32);
    SendMessageW(
        hwnd,
        0xb0,
        (&mut lo as *mut u32) as usize,
        (&mut hi as *mut u32) as isize,
    ); // EM_GETSEL
    let left =
        (GetWindowTextLengthW(hwnd).max(0) as usize).saturating_sub(hi.abs_diff(lo) as usize);
    if text.is_empty() || left + text.len() > 65536 {
        return;
    }
    text.push(0);
    SendMessageW(hwnd, 0xc2, 1, text.as_ptr() as isize); // EM_REPLACESEL
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    m: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let flags = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    let managed = flags & EDIT_OWNED != 0;
    if managed && (m == WM_PASTE || (m == WM_CHAR && wp == 22)) && flags & EDIT_SEARCH == 0 {
        paste_profiles(hwnd);
        return 0;
    }
    if managed && flags & EDIT_SEARCH != 0 && matches!(m, WM_MOUSEMOVE | MOUSE_LEAVE) {
        if m == WM_MOUSEMOVE {
            TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            });
        }
        STATE.with(|s| {
            if let Ok(mut state) = s.try_borrow_mut() {
                if let Some(a) = state.as_mut().filter(|a| a.edit == hwnd) {
                    search_hover(a);
                }
            }
        });
    }
    if managed && matches!(m, WM_SETFOCUS | WM_KILLFOCUS) {
        let result = DefSubclassProc(hwnd, m, wp, lp);
        InvalidateRect(hwnd, null(), 0);
        return result;
    }
    if managed && m == WM_ERASEBKGND {
        let mut r = zeroed();
        GetClientRect(hwnd, &mut r);
        FillRect(wp as HDC, &r, edit_colors(wp as HDC, flags));
        return 1;
    }
    if matches!(m, WM_PAINT | WM_PRINTCLIENT) && GetWindowTextLengthW(hwnd) == 0 {
        let hint_data = if managed {
            (flags & EDIT_SEARCH != 0 && GetFocus() != hwnd).then(|| {
                (
                    null_mut(),
                    SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT,
                    if flags & EDIT_ROUTE_INPUT != 0 {
                        if cfg!(feature = "arch-desktop") {
                            w!("PID, путь Linux или домен")
                        } else {
                            w!("PID, путь к EXE или домен")
                        }
                    } else if flags & EDIT_ROUTES != 0 {
                        w!("Поиск")
                    } else {
                        ui::search_hint(flags & EDIT_SHORT != 0)
                    },
                )
            })
        } else {
            console::dark_hint(hwnd)
        };
        if let Some((brush, font, hint)) = hint_data {
            let mut ps = zeroed();
            let dc = if m == WM_PAINT {
                BeginPaint(hwnd, &mut ps)
            } else {
                wp as HDC
            };
            if !dc.is_null() {
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                FillRect(
                    dc,
                    &rect,
                    if managed {
                        edit_colors(dc, flags)
                    } else {
                        brush
                    },
                );
                let save = SaveDC(dc);
                SelectObject(dc, font);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(
                    dc,
                    if managed && flags & EDIT_DARK == 0 {
                        0x666666
                    } else {
                        0xaaaaaa
                    },
                );
                rect.left += 2;
                DrawTextW(
                    dc,
                    hint,
                    -1,
                    &mut rect,
                    DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                RestoreDC(dc, save);
            }
            if m == WM_PAINT {
                EndPaint(hwnd, &ps);
            }
            return 0;
        }
    }
    DefSubclassProc(hwnd, m, wp, lp)
}
// The file picker pumps its own message loop. Don't hold a borrow of STATE
// while the parent window is receiving paints or engine events.
unsafe fn browse_route(hwnd: HWND) {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    if !STATE.with(|s| s.borrow().as_ref().is_some_and(App::adding_route)) {
        return;
    }
    let mut path = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: if cfg!(feature = "arch-desktop") {
            w!("Программы Linux\0*\0")
        } else {
            w!("Программы (*.exe)\0*.exe\0")
        },
        lpstrTitle: w!("Выберите программу"),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_HIDEREADONLY,
        ..zeroed()
    };
    if GetOpenFileNameW(&mut dialog) != 0 {
        let len = path.iter().position(|&x| x == 0).unwrap_or(path.len());
        STATE.with(|s| {
            if let Some(a) = s.borrow_mut().as_mut() {
                a.add_route(&String::from_utf16_lossy(&path[..len]));
            }
        });
        redraw(hwnd);
    }
}
// File dialogs run a nested message loop. Don't hold a RefCell borrow while
// Windows can dispatch paints, network notifications or tray messages.
unsafe fn rules_dialog(hwnd: HWND, save: bool) {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    if !STATE.with(|s| {
        s.try_borrow()
            .is_ok_and(|v| v.as_ref().is_some_and(App::file_dialog_allowed))
    }) {
        return;
    }
    let mut buffer = vec![0u16; 32768];
    if save {
        let default = profiles::wide("Panel-rules.panel");
        buffer[..default.len()].copy_from_slice(&default);
    }
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: w!("Правила Panel (*.panel)\0*.panel\0"),
        lpstrDefExt: w!("panel"),
        lpstrTitle: if save {
            if cfg!(feature = "arch-desktop") {
                w!("Экспорт маршрутов и прямого доступа")
            } else {
                w!("Экспорт маршрутов и настроек «Запрета»")
            }
        } else {
            w!("Импорт правил Panel")
        },
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_HIDEREADONLY
            | OFN_DONTADDTORECENT
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            },
        ..zeroed()
    };
    let ok = if save {
        GetSaveFileNameW(&mut dialog)
    } else {
        GetOpenFileNameW(&mut dialog)
    };
    let error = if ok == 0 { CommDlgExtendedError() } else { 0 };
    if ok == 0 && error == 0 {
        return;
    }
    let len = buffer.iter().position(|&x| x == 0).unwrap_or(buffer.len());
    let path = PathBuf::from(OsString::from_wide(&buffer[..len]));
    STATE.with(|s| {
        if let Some(a) = s.borrow_mut().as_mut() {
            if error != 0 {
                a.notify("Не удалось открыть окно выбора файла");
            } else {
                a.rules_file(&path, save);
            }
        }
    });
    redraw(hwnd);
}
unsafe extern "system" fn wnd(hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_RULES_FILE {
        rules_dialog(hwnd, wp != 0);
        return 0;
    }
    if m == WM_BROWSE_ROUTE {
        browse_route(hwnd);
        return 0;
    }
    if m == WM_CTLCOLOREDIT {
        let flags = GetWindowLongPtrW(lp as HWND, GWLP_USERDATA);
        return edit_colors(wp as HDC, flags) as isize;
    }
    if m == tray::MESSAGE {
        let state = STATE.with(|s| s.try_borrow().ok()?.as_ref()?.tray_menu());
        if let Some(cmd) = state.and_then(|menu| tray::command(hwnd, wp, lp, menu)) {
            STATE.with(|s| {
                if let Ok(mut state) = s.try_borrow_mut() {
                    if let Some(a) = state.as_mut() {
                        a.tray_command(cmd);
                    }
                }
            });
            redraw(hwnd);
        }
        return 0;
    }
    if m == WM_ERASEBKGND {
        return 1;
    }
    if m == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    let res = STATE.with(|s| -> Option<isize> {
        let mut st = s.try_borrow_mut().ok()?;
        let a = st.as_mut()?;
        match m {
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                if !dc.is_null() && !a.resizing() {
                    render(a, dc, ps.rcPaint);
                }
                EndPaint(hwnd, &ps);
            }
            WM_TIMER | WM_ENGINE_EVENT => {
                let changed = a.poll();
                if IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 && (changed || a.clock_due()) {
                    redraw(hwnd)
                }
            }
            WM_COMMAND if (wp >> 16) as u32 == EN_CHANGE => {
                a.changed();
                redraw(hwnd);
            }
            WM_NCHITTEST => {
                let (x, y) = pt(lp, 1.);
                let mut p = POINT {
                    x: x as i32,
                    y: y as i32,
                };
                ScreenToClient(hwnd, &mut p);
                let (x, y) = (p.x as f32 / a.scale, p.y as f32 / a.scale);
                if !a.resizing() && y < 71. && a.hit(x, y).is_none() {
                    return Some(HTCAPTION as isize);
                }
                return Some(HTCLIENT as isize);
            }
            WM_MOUSEMOVE => {
                let (x, y) = pt(lp, a.scale);
                if a.press == Some(Act::ScrollPicker) {
                    if wp & 1 != 0 {
                        a.drag_picker(y);
                        redraw(hwnd);
                        return Some(0);
                    }
                    a.press = None;
                }
                let next = a.hit(x, y);
                if a.hover != next {
                    a.change_hover(next);
                    redraw_hover(a)
                }
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut t);
                SetCursor(LoadCursorW(
                    null_mut(),
                    if next.is_some() { IDC_HAND } else { IDC_ARROW },
                ));
            }
            MOUSE_LEAVE => search_hover(a),
            WM_LBUTTONDOWN => {
                let (x, y) = pt(lp, a.scale);
                a.press = a.hit(x, y);
                if a.press == Some(Act::ScrollPicker) {
                    a.begin_picker_drag(y);
                    redraw(hwnd);
                }
                SetCapture(hwnd);
                redraw_hover(a);
            }
            WM_LBUTTONUP => {
                ReleaseCapture();
                let (x, y) = pt(lp, a.scale);
                if let Some(act) = a.press.take() {
                    if a.hit(x, y) == Some(act) {
                        a.action(act);
                        a.change_hover(None);
                    }
                }
                redraw(hwnd);
            }
            WM_MOUSEWHEEL => {
                a.scroll(if ((wp >> 16) as i16) > 0 { -1 } else { 1 });
                redraw(hwnd);
            }
            WM_CLOSE => {
                if a.close_to_tray {
                    if a.sync_tray(true) {
                        console::close();
                        ShowWindow(hwnd, SW_HIDE);
                        a.change_hover(None);
                    } else {
                        redraw(hwnd);
                    }
                } else if !a.can_close() {
                    a.notify("Дождитесь завершения операции");
                    redraw(hwnd)
                } else {
                    a.exit();
                }
            }
            _ if m != 0 && m == a.tray.taskbar_created => {
                a.sync_tray(true);
                redraw(hwnd);
            }
            WM_QUERYENDSESSION => return Some(1),
            WM_ENDSESSION if wp != 0 => {
                PostQuitMessage(0);
            }
            WM_DPICHANGED => {
                a.resize = None;
                a.transition = None;
                fit(a);
                a.update_edit();
                redraw(hwnd)
            }
            _ => return None,
        }
        Some(0)
    });
    res.unwrap_or_else(|| DefWindowProcW(hwnd, m, wp, lp))
}
fn elevate(hwnd: HWND, arg: windows_sys::core::PCWSTR) -> profiles::R<()> {
    use std::os::windows::ffi::OsStrExt;
    let exe = std::env::current_exe().map_err(|_| "Не найден путь к Panel")?;
    let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let result = ShellExecuteW(hwnd, w!("runas"), path.as_ptr(), arg, null(), SW_SHOWNORMAL);
        if result as isize > 32 {
            Ok(())
        } else if GetLastError() == ERROR_CANCELLED {
            Err("Запуск от имени администратора отменён")
        } else {
            Err("Не удалось получить права администратора")
        }
    }
}
unsafe fn run() {
    let arg = std::env::args_os().nth(1);
    let reconnect = arg.as_deref() == Some(std::ffi::OsStr::new("--restart-connected"));
    let restarting = reconnect || arg.as_deref() == Some(std::ffi::OsStr::new("--restart"));
    let resume = arg.as_deref() == Some(std::ffi::OsStr::new("--resume-tun"));
    let manual = arg.as_deref() == Some(std::ffi::OsStr::new("--resume-zapret"));
    let handoff = resume || manual || arg.as_deref() == Some(std::ffi::OsStr::new("--elevated"));
    // An elevated successor or an explicit restart waits for the previous window to finish cleanup.
    let singleton = CreateMutexW(null(), 1, w!("Local\\LocalPanelSingle_3bc19c20"));
    if singleton.is_null()
        || (GetLastError() == ERROR_ALREADY_EXISTS
            && !((restarting || handoff && engine::admin())
                && matches!(
                    WaitForSingleObject(singleton, 5000),
                    WAIT_OBJECT_0 | WAIT_ABANDONED
                )))
    {
        let h = FindWindowW(CLASS, null());
        if !h.is_null() {
            restore_window(h);
        }
        if !singleton.is_null() {
            CloseHandle(singleton);
        }
        return;
    }
    let mut a = App::new();
    if arg.as_deref() == Some(std::ffi::OsStr::new("--debug")) {
        a.enable_debug();
    }
    if a.always_admin && !engine::admin() && !handoff {
        let next = if reconnect {
            w!("--restart-connected")
        } else {
            w!("--elevated")
        };
        match elevate(null_mut(), next) {
            Ok(()) => {
                a.cleanup();
                ReleaseMutex(singleton);
                CloseHandle(singleton);
                return;
            }
            Err(e) => {
                a.record_error(e);
                a.notify(e)
            }
        }
    }
    let module = GetModuleHandleW(null());
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd),
        hInstance: module,
        lpszClassName: CLASS,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: LoadIconW(module, 101usize as *const u16),
        ..zeroed()
    };
    RegisterClassW(&wc);
    if let Err(e) = engine::restore() {
        a.record_error(e);
        a.notify(e)
    }
    let hwnd = CreateWindowExW(
        WS_EX_APPWINDOW,
        CLASS,
        w!("Panel"),
        WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
        0,
        0,
        1000,
        648,
        null_mut(),
        null_mut(),
        module,
        null(),
    );
    if hwnd.is_null() {
        ReleaseMutex(singleton);
        CloseHandle(singleton);
        return;
    }
    for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
        let px = GetSystemMetricsForDpi(metric, GetDpiForWindow(hwnd));
        let icon = LoadImageW(
            module,
            101usize as *const u16,
            IMAGE_ICON,
            px,
            px,
            LR_SHARED,
        );
        if !icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, kind as usize, icon as isize);
        }
    }
    a.hwnd = hwnd;
    a.tray.init(hwnd);
    let mut enabled = 1i32;
    SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        (&mut enabled as *mut i32).cast(),
        0,
    );
    a.motion = enabled != 0;
    a.flags = paint::Flags::load();
    a.edit = CreateWindowExW(
        0,
        w!("EDIT"),
        w!(""),
        WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        0,
        0,
        10,
        10,
        hwnd,
        null_mut(),
        module,
        null(),
    );
    SetWindowSubclass(a.edit, Some(edit_proc), 1, 0);
    fit(&mut a);
    a.update_edit();
    a.debug_state("window.ready");
    let round = 2i32;
    DwmSetWindowAttribute(hwnd, 33, (&round as *const i32).cast(), 4);
    let border: u32 = 0xfffffffe;
    DwmSetWindowAttribute(hwnd, 34, (&border as *const u32).cast(), 4);
    if manual && engine::admin() {
        a.action(Act::Tab(ui::ZAPRET));
        a.action(Act::ZapManual);
    } else if resume && engine::admin() {
        a.resume_tun();
    } else if reconnect {
        a.connect();
    }
    a.sync_tray(true);
    STATE.with(|s| *s.borrow_mut() = Some(a));
    ShowWindow(hwnd, SW_SHOWNORMAL);
    UpdateWindow(hwnd);
    SetTimer(hwnd, 1, 250, None);
    let mut msg: MSG = zeroed();
    let mut frames = Frames::new();
    while frames.next_message(hwnd, &mut msg) {
        if msg.message == WM_DISPLAYCHANGE {
            frames.monitor = null_mut();
        }
        // Keep type-to-search while leaving the empty prompt visible on open.
        if msg.message == WM_CHAR && msg.hwnd == hwnd && (msg.wParam >= 32 || msg.wParam == 22) {
            let edit = STATE.with(|s| {
                let mut state = s.borrow_mut();
                let a = state.as_mut().filter(|a| a.searching())?;
                a.focus_search();
                Some(a.edit)
            });
            if let Some(edit) = edit {
                SendMessageW(edit, WM_CHAR, msg.wParam, msg.lParam);
                continue;
            }
        }
        if msg.message == WM_KEYDOWN && console::key(&msg) {
            continue;
        }
        if msg.message == WM_KEYDOWN {
            let key = msg.wParam as u16;
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let handled = STATE.with(|s| {
                let mut v = s.borrow_mut();
                let a = v.as_mut().unwrap();
                if msg.hwnd != hwnd && msg.hwnd != a.edit {
                    return false;
                }
                let action = match key {
                    0x44 if ctrl && GetKeyState(VK_SHIFT as i32) < 0 => Act::Debug,
                    0x4c if ctrl => Act::Console,
                    0x52 if ctrl => Act::Routes,
                    0xbc if ctrl => Act::Settings,
                    0x51 if ctrl => Act::Exit,
                    VK_ESCAPE if a.choosing || a.picker => Act::Dismiss,
                    VK_ESCAPE if a.page != 0 => Act::Cancel,
                    VK_ESCAPE => Act::Min,
                    VK_RETURN if a.page == 3 => Act::Submit,
                    VK_RETURN if a.adding_route() => Act::Route(ui::RouteAction::ConfirmAdd),
                    VK_RETURN | VK_SPACE if a.choosing => Act::Dismiss,
                    VK_RETURN if a.picker => a.picker_enter(),
                    VK_RETURN | VK_SPACE if a.page == 0 && !a.picker => Act::Main,
                    VK_NEXT if a.searching() => Act::Next,
                    VK_PRIOR if a.searching() => Act::Prev,
                    0x4b if ctrl => Act::Tab(1),
                    0x49 if ctrl => Act::Import,
                    0x34 if ctrl => Act::Tab(ui::ZAPRET),
                    0x31..=0x33 if ctrl => Act::Tab((key - 0x31) as usize),
                    0x41 if ctrl && msg.hwnd == a.edit => {
                        SendMessageW(a.edit, 0xb1, 0, -1);
                        return true;
                    }
                    _ => return false,
                };
                if msg.lParam & (1 << 30) == 0 {
                    a.action(action);
                    redraw(hwnd)
                }
                true
            });
            if handled {
                continue;
            }
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    console::close();
    STATE.with(|s| {
        if let Some(mut app) = s.borrow_mut().take() {
            app.cleanup()
        }
    });
    ReleaseMutex(singleton);
    CloseHandle(singleton);
}
fn main() {
    let _fonts = paint::Fonts::load();
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut token = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            SuppressExternalCodecs: 1,
            ..zeroed()
        };
        if GdiplusStartup(&mut token, &input, null_mut()) == 0 {
            let com = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
            run();
            if com >= 0 {
                CoUninitialize();
            }
            GdiplusShutdown(token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_icon() {
        unsafe {
            assert!(!LoadIconW(GetModuleHandleW(null()), 101usize as *const u16).is_null());
        }
    }
    #[test]
    fn masked_edit_keeps_all_pasted_links() {
        let text="vless://test@1.2.3.4:443#First\r\nvless://test@1.2.3.5:443#Second\nvless://test@1.2.3.6:443#Third";
        let mut lines = Vec::new();
        profile_lines(&text.encode_utf16().collect::<Vec<_>>(), &mut lines);
        lines.push(0);
        unsafe {
            let edit = CreateWindowExW(
                0,
                w!("EDIT"),
                w!(""),
                WS_POPUP | ES_AUTOHSCROLL as u32,
                0,
                0,
                240,
                40,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null_mut(),
            );
            assert!(!edit.is_null());
            SendMessageW(edit, 0xcc, 0x25cf, 0); // EM_SETPASSWORDCHAR
            SendMessageW(edit, 0xc2, 1, lines.as_ptr() as isize);
            let mut raw = vec![0u16; lines.len()];
            let n = GetWindowTextW(edit, raw.as_mut_ptr(), raw.len() as i32);
            DestroyWindow(edit);
            let input = String::from_utf16_lossy(&raw[..n as usize]).replace('\u{2028}', "\n");
            let result = profiles::merge(&serde_json::Value::Null, Some(&input)).unwrap();
            assert_eq!(result["profiles"].as_array().unwrap().len(), 3);
        }
    }
    #[test]
    fn timer_width() {
        for scale in [1., 1.25, 1.5, 2.] {
            for size in [52., 64.] {
                let width = |s| typeface::measure(s, typeface::face(false, size), scale * size);
                assert_eq!(width("00:00:00"), width("11:11:11"));
                assert!(width("23:59:59") < 300. * scale);
            }
        }
    }
    #[test]
    fn cyrillic() {
        for face in 0..3 {
            typeface::with_mask("Серверы", face, 15., 240., |mask| {
                assert!(mask.pixels.iter().any(|a| *a > 0 && *a < 255))
            });
        }
    }
}
