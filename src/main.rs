#![windows_subsystem = "windows"]
mod console;
mod country;
mod earth;
mod engine;
mod journal;
mod paint;
mod profiles;
mod typeface;
mod ui;
use paint::Canvas;
use std::result::Result::Ok;
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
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
unsafe fn fit(a: &mut App) {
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
    SetWindowPos(
        a.hwnd,
        null_mut(),
        x.max(rect.left).min(rect.right - w),
        y.max(rect.top).min(rect.bottom - h),
        w,
        h,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}
struct BackBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    size: (i32, i32),
}
impl BackBuffer {
    unsafe fn new(target: HDC, size: (i32, i32)) -> Option<Self> {
        let dc = CreateCompatibleDC(target);
        if dc.is_null() {
            return None;
        }
        let bitmap = CreateCompatibleBitmap(target, size.0, size.1);
        if bitmap.is_null() {
            DeleteDC(dc);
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
    if a.buffer.as_ref().is_none_or(|b| b.size != size) {
        a.buffer = BackBuffer::new(dc, size);
    }
    let Some(mem) = a.buffer.as_ref().map(|b| b.dc) else {
        return;
    };
    {
        let c = Canvas::new(mem, a.dark, a.scale);
        if !a.hits.is_empty() && area.bottom <= (70. * a.scale).ceil() as i32 {
            c.rounded(paint::Rect(-1., -1., w + 2., 73.), 0., c.bg);
            a.header(&c, false);
        } else {
            a.draw(&c);
        }
    }
    BitBlt(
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
}

// A waitable timer wakes the message loop only during transitions. Input and
// window messages can still interrupt the wait between animation frames.
struct Frames {
    timer: HANDLE,
    running: bool,
}
impl Frames {
    unsafe fn new() -> Self {
        let timer = CreateWaitableTimerExW(
            null(),
            null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS,
        );
        Self {
            timer,
            running: false,
        }
    }
    unsafe fn next_message(&mut self, hwnd: HWND, msg: &mut MSG) -> bool {
        loop {
            let animate = STATE.with(|s| s.borrow().as_ref().is_some_and(App::animating))
                && IsIconic(hwnd) == 0;
            if !animate && !self.running {
                return GetMessageW(msg, null_mut(), 0, 0) > 0;
            }
            if !self.running {
                if !self.timer.is_null()
                    && SetWaitableTimer(self.timer, &-80000, 8, None, null(), 0) == 0
                {
                    CloseHandle(self.timer);
                    self.timer = null_mut();
                }
                self.running = true;
            }
            let count = u32::from(!self.timer.is_null());
            if PeekMessageW(msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                return msg.message != WM_QUIT;
            }
            let wake = MsgWaitForMultipleObjectsEx(
                count,
                &self.timer,
                if count == 0 { 10 } else { 40 },
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            if wake == WAIT_OBJECT_0 + count {
                continue;
            }
            // Paint the final position, even if the last tick overshot the duration.
            let (done, header) = STATE.with(|s| {
                let state = s.borrow();
                let a = state.as_ref().unwrap();
                let header = a.header_only().then_some(RECT {
                    left: 0,
                    top: 0,
                    right: (a.size().0 * a.scale).ceil() as i32,
                    bottom: (70. * a.scale).ceil() as i32,
                });
                (!a.animating(), header)
            });
            let hidden = IsIconic(hwnd) != 0;
            if done || hidden {
                if count != 0 {
                    CancelWaitableTimer(self.timer);
                }
                self.running = false;
            }
            if !hidden {
                InvalidateRect(hwnd, header.as_ref().map_or(null(), std::ptr::from_ref), 0);
                UpdateWindow(hwnd);
            }
        }
    }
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
// Windows uses the system gray for a native cue even on our dark edit background.
unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    m: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if matches!(m, WM_PAINT | WM_PRINTCLIENT) && GetWindowTextLengthW(hwnd) == 0 {
        let dark_search = STATE
            .with(|s| {
                let state = s.try_borrow().ok()?;
                let a = state.as_ref()?;
                (a.edit == hwnd && a.page == 1 && a.dark).then_some((
                    a.brush,
                    a.font,
                    ui::search_hint(a.small),
                ))
            })
            .or_else(|| console::dark_hint(hwnd));
        if let Some((brush, font, hint)) = dark_search {
            let mut ps = zeroed();
            let dc = if m == WM_PAINT {
                BeginPaint(hwnd, &mut ps)
            } else {
                wp as HDC
            };
            if !dc.is_null() {
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                FillRect(dc, &rect, brush);
                let save = SaveDC(dc);
                SelectObject(dc, font);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0xaaaaaa);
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
unsafe extern "system" fn wnd(hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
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
                if !dc.is_null() {
                    render(a, dc, ps.rcPaint);
                }
                EndPaint(hwnd, &ps);
            }
            WM_TIMER | WM_ENGINE_EVENT => {
                let changed = a.poll();
                if IsIconic(hwnd) == 0 && (changed || wp == 2 && a.ticking()) {
                    redraw(hwnd)
                }
            }
            WM_CTLCOLOREDIT => {
                let h = wp as HDC;
                SetTextColor(h, if a.dark { 0xfafafa } else { 0x101010 });
                SetBkColor(h, if a.dark { 0x1c1c1c } else { 0xf6f6f6 });
                return Some(a.brush as isize);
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
                if y < 71. && a.hit(x, y).is_none() {
                    return Some(HTCAPTION as isize);
                }
                return Some(HTCLIENT as isize);
            }
            WM_MOUSEMOVE => {
                let (x, y) = pt(lp, a.scale);
                let next = a.hit(x, y);
                if a.hover != next {
                    a.change_hover(next);
                    redraw(hwnd)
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
            0x02A3 => {
                a.change_hover(None);
                redraw(hwnd)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = pt(lp, a.scale);
                a.press = a.hit(x, y);
                SetCapture(hwnd);
                redraw(hwnd);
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
                if !a.can_close() {
                    a.notify("Дождитесь завершения операции");
                    redraw(hwnd)
                } else {
                    DestroyWindow(hwnd);
                }
            }
            WM_QUERYENDSESSION => return Some(1),
            WM_ENDSESSION if wp != 0 => {
                PostQuitMessage(0);
            }
            WM_DPICHANGED => {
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
fn elevate(hwnd: HWND, connect: bool) -> profiles::R<()> {
    use std::os::windows::ffi::OsStrExt;
    let exe = std::env::current_exe().map_err(|_| "Не найден путь к Panel")?;
    let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let arg = if connect {
        w!("--resume-tun")
    } else {
        w!("--elevated")
    };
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
    let resume = arg.as_deref() == Some(std::ffi::OsStr::new("--resume-tun"));
    let handoff = resume || arg.as_deref() == Some(std::ffi::OsStr::new("--elevated"));
    // Only the elevated successor waits for the previous window to finish cleanup.
    let singleton = CreateMutexW(null(), 1, w!("Local\\LocalPanelSingle_3bc19c20"));
    if singleton.is_null()
        || (GetLastError() == ERROR_ALREADY_EXISTS
            && !(handoff
                && engine::admin()
                && matches!(
                    WaitForSingleObject(singleton, 5000),
                    WAIT_OBJECT_0 | WAIT_ABANDONED
                )))
    {
        let h = FindWindowW(CLASS, null());
        if !h.is_null() {
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
        }
        if !singleton.is_null() {
            CloseHandle(singleton);
        }
        return;
    }
    let mut a = App::new();
    if a.always_admin && !engine::admin() && !handoff {
        match elevate(null_mut(), false) {
            Ok(()) => {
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
    let round = 2i32;
    DwmSetWindowAttribute(hwnd, 33, (&round as *const i32).cast(), 4);
    let border: u32 = 0xfffffffe;
    DwmSetWindowAttribute(hwnd, 34, (&border as *const u32).cast(), 4);
    if resume && engine::admin() {
        a.resume_tun();
    }
    STATE.with(|s| *s.borrow_mut() = Some(a));
    ShowWindow(hwnd, SW_SHOWNORMAL);
    UpdateWindow(hwnd);
    SetTimer(hwnd, 1, 250, None);
    SetTimer(hwnd, 2, 1000, None);
    let mut msg: MSG = zeroed();
    let mut frames = Frames::new();
    while frames.next_message(hwnd, &mut msg) {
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
                    0x4c if ctrl => Act::Console,
                    VK_ESCAPE if a.choosing => Act::Dismiss,
                    VK_ESCAPE if a.page != 0 => Act::Cancel,
                    VK_ESCAPE => Act::Min,
                    VK_RETURN if a.page == 3 => Act::Submit,
                    VK_RETURN | VK_SPACE if a.choosing => Act::Dismiss,
                    VK_RETURN | VK_SPACE if a.page == 0 => Act::Main,
                    VK_NEXT if a.page == 1 => Act::Next,
                    VK_PRIOR if a.page == 1 => Act::Prev,
                    0x4b if ctrl => Act::Tab(1),
                    0x49 if ctrl => Act::Import,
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
    fn timer_width() {
        for scale in [1., 1.25, 1.5, 2.] {
            let width = |s| typeface::measure(s, 1, scale * 85.);
            assert_eq!(width("00:00:00"), width("11:11:11"));
            assert!(width("23:59:59") < 440. * scale);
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
