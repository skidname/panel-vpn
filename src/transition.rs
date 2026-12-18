//! Compositing for page changes and native window size changes. All surfaces
//! belong to Panel, and only the outgoing frame survives a navigation event.
use super::*;

pub struct Transition {
    old: BackBuffer,
    previous_page: usize,
    start: Instant,
    duration: f32,
}

// Resizing has one live surface. Never composite two layouts of the same page.
pub struct Resize {
    from: RECT,
    to: RECT,
    from_scale: f32,
    start: Instant,
    layered: Option<HWND>,
    surface: Surface,
}

// A top-down premultiplied BGRA bitmap is shared by GDI+ and the presenter.
// No per-frame device bitmap allocation or readback from a window DC.
struct Surface {
    mem: BackBuffer,
    image: *mut GpBitmap,
    pixels: *mut u32,
}
impl Surface {
    unsafe fn new(from: RECT, to: RECT) -> Option<Self> {
        let w = (from.right - from.left).max(to.right - to.left);
        let h = (from.bottom - from.top).max(to.bottom - to.top);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            },
            ..zeroed()
        };
        let mut bits = null_mut();
        let dib = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mem = BackBuffer::from_bitmap(null_mut(), (w, h), dib)?;
        let mut image = null_mut();
        if bits.is_null()
            || GdipCreateBitmapFromScan0(w, h, w * 4, 0xe200b, bits.cast(), &mut image) != 0
        {
            return None;
        }
        Some(Self {
            mem,
            image,
            pixels: bits.cast(),
        })
    }

    // Layered windows lose the normal DWM corner clipping during the transition.
    // The full surface is cleared on every frame, so only the four corners need a mask.
    unsafe fn corners(&mut self, size: SIZE, scale: f32) {
        let (w, h) = (size.cx, size.cy);
        let stride = self.mem.size.0;
        let radius = (8. * scale).round().min(w.min(h) as f32 / 2.);
        for y in 0..radius as i32 {
            for x in 0..radius as i32 {
                let d =
                    ((radius - x as f32 - 0.5).powi(2) + (radius - y as f32 - 0.5).powi(2)).sqrt();
                let alpha = ((radius + 0.5 - d).clamp(0., 1.) * 255.).round() as u32;
                if alpha == 255 {
                    continue;
                }
                for (u, v) in [
                    (x, y),
                    (w - 1 - x, y),
                    (x, h - 1 - y),
                    (w - 1 - x, h - 1 - y),
                ] {
                    let p = self.pixels.add((v * stride + u) as usize);
                    let channel = |shift: u32| (((*p >> shift & 255) * alpha + 127) / 255) << shift;
                    *p = (alpha << 24) | channel(16) | channel(8) | channel(0);
                }
            }
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.image.cast());
        }
    }
}

impl Drop for Resize {
    fn drop(&mut self) {
        if let Some(hwnd) = self.layered {
            // Restore the regular window and native EDIT on completion or DPI change.
            unsafe {
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                SetWindowLongW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as i32));
            }
        }
    }
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn bounds(from: RECT, to: RECT, t: f32) -> RECT {
    let lerp = |x: i32, y: i32| x + ((y - x) as f32 * t).round() as i32;
    RECT {
        left: lerp(from.left, to.left),
        right: lerp(from.right, to.right),
        top: lerp(from.top, to.top),
        bottom: lerp(from.bottom, to.bottom),
    }
}

impl Transition {
    fn fraction(&self) -> f32 {
        (self.start.elapsed().as_secs_f32() / self.duration).min(1.)
    }
}

pub fn page(a: &mut App, duration: f32) {
    if a.motion && !a.resizing() {
        a.transition = a.buffer.take().map(|old| Transition {
            old,
            previous_page: a.page,
            start: Instant::now(),
            duration,
        });
    }
}

impl App {
    pub fn in_transition(&self) -> bool {
        self.transition.is_some() || self.resizing()
    }
    pub fn resizing(&self) -> bool {
        self.resize.is_some()
    }

    pub fn expansion(&self) -> f32 {
        self.viewport
            .map_or(if self.small { 0. } else { 1. }, |(w, _)| {
                ((w - 432.) / 568.).clamp(0., 1.)
            })
    }

    pub fn responsive(&self, small: f32, wide: f32) -> f32 {
        small + (wide - small) * self.expansion()
    }
}

pub unsafe fn resize(a: &mut App) {
    a.transition = None;
    let mut from: RECT = zeroed();
    if !a.motion
        || IsWindowVisible(a.hwnd) == 0
        || IsIconic(a.hwnd) != 0
        || GetWindowRect(a.hwnd, &mut from) == 0
        || GetWindowLongW(a.hwnd, GWL_EXSTYLE) & WS_EX_LAYERED as i32 != 0
    {
        fit(a);
        return;
    }
    let from_scale = a.scale;
    let to = target_rect(a);
    let Some(surface) = Surface::new(from, to) else {
        fit(a);
        return;
    };
    a.update_tooltips();
    a.resize = Some(Resize {
        from,
        to,
        from_scale,
        start: Instant::now(),
        layered: None,
        surface,
    });
}

// Fully paint into the same allocation before changing window geometry. The
// window manager receives pixels, position and size in one operation.
unsafe fn paint_frame(a: &mut App, fraction: f32) -> bool {
    let Some(resize) = &a.resize else {
        return false;
    };
    let t = ease(fraction);
    let r = bounds(resize.from, resize.to, t);
    let pos = POINT {
        x: r.left,
        y: r.top,
    };
    let size = SIZE {
        cx: r.right - r.left,
        cy: r.bottom - r.top,
    };
    let scale = resize.from_scale + (a.scale - resize.from_scale) * t;
    let view = (
        (size.cx as f32 / scale).clamp(432., 1000.),
        size.cy as f32 / scale,
    );
    if size.cx <= 0
        || size.cy <= 0
        || size.cx > resize.surface.mem.size.0
        || size.cy > resize.surface.mem.size.1
    {
        return false;
    }
    let Some(c) = Canvas::from_image(resize.surface.image, a.dark, scale) else {
        return false;
    };
    let target = a.small;
    a.viewport = Some(view);
    a.small = view.0 < 850.;
    a.draw(&c);
    drop(c);
    a.small = target;
    a.viewport = None;

    let resize = a.resize.as_mut().unwrap();
    if resize.layered.is_none() {
        let ex = GetWindowLongW(a.hwnd, GWL_EXSTYLE);
        SetWindowLongW(a.hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED as i32);
        if GetWindowLongW(a.hwnd, GWL_EXSTYLE) & WS_EX_LAYERED as i32 == 0 {
            return false;
        }
        resize.layered = Some(a.hwnd);
    }
    resize.surface.corners(size, scale);
    let alpha = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    UpdateLayeredWindow(
        a.hwnd,
        null_mut(),
        &pos,
        &size,
        resize.surface.mem.dc,
        &POINT { x: 0, y: 0 },
        0,
        &alpha,
        ULW_ALPHA,
    ) != 0
}

// True means this tick was already presented. At the endpoint or on a failed
// layered update, fall back to the ordinary full client paint immediately.
pub unsafe fn advance(hwnd: HWND) -> bool {
    let mut finish = None;
    let presented = STATE.with(|s| {
        let mut state = s.borrow_mut();
        let Some(a) = state.as_mut() else {
            return false;
        };
        let Some(resize) = a.resize.as_ref() else {
            return false;
        };
        let target = resize.to;
        let fraction = resize.start.elapsed().as_secs_f32() / 0.28;
        if fraction < 1. && paint_frame(a, fraction) {
            return true;
        }
        a.resize = None;
        finish = Some(target);
        false
    });
    if let Some(target) = finish {
        apply_bounds(hwnd, target);
        InvalidateRect(hwnd, null(), 0);
    }
    presented
}

unsafe fn blend(dc: HDC, src: HDC, dst: (i32, i32), xy: (i32, i32), size: (i32, i32), alpha: f32) {
    if alpha <= 0. || size.0 <= 0 || size.1 <= 0 {
        return;
    }
    let opacity = (alpha.clamp(0., 1.) * 255.).round() as u8;
    GdiAlphaBlend(
        dc,
        dst.0,
        dst.1,
        size.0,
        size.1,
        src,
        xy.0,
        xy.1,
        size.0,
        size.1,
        BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: 0,
        },
    );
}

pub unsafe fn compose(a: &mut App) {
    let Some(t) = &mut a.transition else { return };
    let Some(new) = &a.buffer else { return };
    let fraction = t.fraction();
    let progress = ease(fraction);
    if fraction < 1. && t.old.size == new.size {
        let top = ((if a.small { 70. } else { 56. }) * a.scale).ceil() as i32;
        let (w, h) = new.size;
        if t.previous_page == a.page {
            blend(
                new.dc,
                t.old.dc,
                (0, top),
                (0, top),
                (w, h - top),
                1. - progress,
            );
        } else {
            // Slide adjoining page surfaces. Text from adjacent pages never overlaps.
            let distance = (w as f32 * progress).round() as i32;
            let rest = w - distance;
            let (incoming, outgoing, source) = if t.previous_page < a.page {
                (rest, 0, distance)
            } else {
                (-rest, distance, 0)
            };
            if distance > 0 {
                BitBlt(
                    new.dc,
                    incoming.max(0),
                    top,
                    distance,
                    h - top,
                    new.dc,
                    (-incoming).max(0),
                    top,
                    SRCCOPY,
                );
            }
            if rest > 0 {
                BitBlt(
                    new.dc,
                    outgoing,
                    top,
                    rest,
                    h - top,
                    t.old.dc,
                    source,
                    top,
                    SRCCOPY,
                );
            }
        }
        return;
    }
    a.transition = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resize_replaces_the_whole_frame_and_restores_the_window_style() {
        unsafe {
            let mut token = 0;
            let input = GdiplusStartupInput {
                GdiplusVersion: 1,
                SuppressExternalCodecs: 1,
                ..zeroed()
            };
            assert_eq!(GdiplusStartup(&mut token, &input, null_mut()), 0);
            let mut app = App::new();
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                432,
                602,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!window.is_null());
            app.hwnd = window;
            let style = GetWindowLongW(window, GWL_EXSTYLE);
            let compact = RECT {
                left: 284,
                top: 23,
                right: 716,
                bottom: 625,
            };
            let wide = RECT {
                left: 0,
                top: 0,
                right: 1000,
                bottom: 648,
            };
            for (from, to, small, page) in [(compact, wide, false, 0), (wide, compact, true, 1)] {
                app.small = small;
                app.page = page;
                app.resize = Some(Resize {
                    from,
                    to,
                    from_scale: 1.,
                    layered: None,
                    start: Instant::now(),
                    surface: Surface::new(from, to).unwrap(),
                });
                for t in [0., 0.35, 0.5, 0.75, 1.] {
                    assert!(paint_frame(&mut app, t));
                    assert_eq!(app.small, small);
                    assert!(app.viewport.is_none());
                    let mut r = zeroed();
                    GetWindowRect(window, &mut r);
                    assert_ne!(EqualRect(&r, &bounds(from, to, ease(t))), 0);
                    let surface = &app.resize.as_ref().unwrap().surface;
                    // Moving corners never leave transparent holes in later frames.
                    assert_eq!(*surface.pixels, 0);
                    let width = (r.right - r.left) as usize;
                    for x in 9..width - 9 {
                        assert_eq!(*surface.pixels.add(x) >> 24, 255);
                    }
                }
                app.resize = None;
                assert_eq!(GetWindowLongW(window, GWL_EXSTYLE), style);
                assert_eq!(IsWindowVisible(window), 0);
            }
            DestroyWindow(window);
            drop(app);
            GdiplusShutdown(token);
        }
    }

    #[test]
    #[ignore = "generate local screenshots without opening or connecting the application"]
    fn preview_zapret() {
        unsafe {
            let mut token = 0;
            let input = GdiplusStartupInput {
                GdiplusVersion: 1,
                SuppressExternalCodecs: 1,
                ..zeroed()
            };
            assert_eq!(GdiplusStartup(&mut token, &input, null_mut()), 0);
            {
                for (file, small, dark) in [
                    ("zapret-small", true, true),
                    ("zapret-wide", false, true),
                    ("zapret-light", true, false),
                    ("import-small", true, true),
                    ("xray-settings", true, true),
                    ("xray-wide", false, true),
                    ("source-compact", true, true),
                    ("source-wide", false, true),
                    ("source-picker", false, true),
                    ("rules-preview", true, true),
                    ("rules-wide", false, true),
                    ("rules-saved", true, false),
                ] {
                    if file.starts_with("source") {
                        let rows=(0..23).map(|i|serde_json::json!({"label":if i%2==0{"Berlin"}else{"Stockholm"},"owners":[i%2+1],"out":{"type":if i==0{"shadowsocks"}else{"vless"},"plugin":if i==0{Some("v2ray-plugin")}else{None}}})).collect::<Vec<_>>();
                        profiles::save("profiles.dat",&serde_json::json!({"sources":["https://north.example/1","https://west.example/2"],"profiles":rows})).unwrap();
                    }
                    let mut app = App::new();
                    app.dark = dark;
                    app.small = small;
                    app.motion = false;
                    if file.starts_with("rules") {
                        let mut rules = crate::routes::Rules::default();
                        rules.preset(2);
                        rules.add("example.test").unwrap();
                        rules.zap.enabled = true;
                        let p = profiles::dir().join("preview.panel");
                        crate::routes::transfer::write(&p, &rules).unwrap();
                        app.action(Act::Settings);
                        app.action(Act::Transfer(ui::TransferAction::Open));
                        app.rules_file(&p, false);
                        if file == "rules-saved" {
                            app.action(Act::Transfer(ui::TransferAction::Apply));
                        }
                    } else if file.starts_with("xray") {
                        app.action(Act::Settings);
                        app.action(Act::Kernel(crate::engine::Kernel::Xray));
                    } else if file == "source-picker" {
                        app.action(Act::ShowServers);
                    } else if file.starts_with("source") {
                        app.action(Act::Tab(1));
                    } else if file.starts_with("import") {
                        app.action(Act::Import);
                    } else {
                        app.action(Act::Tab(ui::ZAPRET));
                        app.action(Act::ZapSwitch);
                    }
                    let (w, h) = app.size();
                    let rect = RECT {
                        left: 0,
                        top: 0,
                        right: w as i32,
                        bottom: h as i32,
                    };
                    let surface = Surface::new(rect, rect).unwrap();
                    {
                        let c = Canvas::new(surface.mem.dc, dark, 1.);
                        app.draw(&c);
                    }
                    GdiFlush();
                    for i in 0..(w * h) as usize {
                        *surface.pixels.add(i) |= 0xff000000;
                    }
                    let enc =
                        windows_sys::core::GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
                    let path = profiles::wide(&format!("target\\{file}.png"));
                    assert_eq!(
                        GdipSaveImageToFile(surface.image.cast(), path.as_ptr(), &enc, null()),
                        0
                    );
                }
            }
            GdiplusShutdown(token);
        }
    }

    #[test]
    fn size_frames_are_centered_and_reach_both_endpoints() {
        let a = RECT {
            left: 600,
            top: 130,
            right: 1032,
            bottom: 732,
        };
        let b = RECT {
            left: 316,
            top: 107,
            right: 1316,
            bottom: 755,
        };
        for n in 0..=60 {
            let t = n as f32 / 60.;
            let r = bounds(a, b, ease(t));
            assert_eq!(r.left + r.right, 1632);
            assert_eq!(r.top + r.bottom, 862);
            assert!((432..=1000).contains(&(r.right - r.left)));
        }
        assert_eq!(bounds(a, b, 0.).left, a.left);
        assert_eq!(bounds(a, b, 1.).right, b.right);
    }
}
