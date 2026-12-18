#![windows_subsystem = "windows"]
mod earth;
mod engine;
mod paint;
mod profiles;
mod typeface;
mod ui;
use paint::Canvas;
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
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
thread_local! {static STATE:RefCell<Option<App>>=const{RefCell::new(None)};}
const CLASS: windows_sys::core::PCWSTR = w!("LocalPanel.SingleWindow.v1");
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
unsafe fn render(a: &mut App, dc: HDC) {
    let (w, h) = a.size();
    let (w, h) = ((w * a.scale).round() as i32, (h * a.scale).round() as i32);
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, w, h);
    if bmp.is_null() || mem.is_null() {
        if !mem.is_null() {
            DeleteDC(mem);
        }
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        return;
    }
    let old = SelectObject(mem, bmp);
    {
        let c = Canvas::new(mem, a.dark, a.scale);
        a.draw(&c);
    }
    BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
}
fn pt(l: LPARAM, s: f32) -> (f32, f32) {
    ((l as i16) as f32 / s, ((l >> 16) as i16) as f32 / s)
}
unsafe fn redraw(hwnd: HWND) {
    InvalidateRect(hwnd, null(), 0);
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
                    render(a, dc);
                }
                EndPaint(hwnd, &ps);
            }
            WM_TIMER if wp == 3 => {
                if IsIconic(hwnd) != 0 || !a.animating() {
                    KillTimer(hwnd, 3);
                }
                if IsIconic(hwnd) == 0 {
                    redraw(hwnd)
                }
            }
            WM_TIMER => {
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
unsafe fn run() {
    let singleton = CreateMutexW(null(), 0, w!("Local\\LocalPanelSingle_3bc19c20"));
    if singleton.is_null() {
        return;
    }
    if GetLastError() == ERROR_ALREADY_EXISTS {
        let h = FindWindowW(CLASS, null());
        if !h.is_null() {
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
        }
        CloseHandle(singleton);
        return;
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
    let mut a = App::new();
    if let Err(e) = engine::restore() {
        a.notify(e)
    }
    let hwnd = CreateWindowExW(
        WS_EX_APPWINDOW,
        CLASS,
        w!("Подключение"),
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
    fit(&mut a);
    a.update_edit();
    let round = 2i32;
    DwmSetWindowAttribute(hwnd, 33, (&round as *const i32).cast(), 4);
    let border: u32 = 0xfffffffe;
    DwmSetWindowAttribute(hwnd, 34, (&border as *const u32).cast(), 4);
    STATE.with(|s| *s.borrow_mut() = Some(a));
    ShowWindow(hwnd, SW_SHOWNORMAL);
    UpdateWindow(hwnd);
    SetTimer(hwnd, 1, 250, None);
    SetTimer(hwnd, 2, 1000, None);
    let mut msg: MSG = zeroed();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        if msg.message == WM_KEYDOWN {
            let key = msg.wParam as u16;
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let handled = STATE.with(|s| {
                let mut v = s.borrow_mut();
                let a = v.as_mut().unwrap();
                let action = match key {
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
    STATE.with(|s| {
        if let Some(mut app) = s.borrow_mut().take() {
            app.cleanup()
        }
    });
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
            run();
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
