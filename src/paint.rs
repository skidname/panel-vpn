use crate::typeface;
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::{Gdi::*, GdiPlus::*};
use windows_sys::Win32::UI::Shell::{IUnknown_AtomicRelease, SHCreateMemStream};

pub struct Flags {
    bitmap: *mut GpBitmap,
}
impl Flags {
    pub fn load() -> Option<Self> {
        Self::atlas(include_bytes!("../assets/flags.png"), 1280)
    }
    pub fn logos() -> Option<Self> {
        Self::atlas(include_bytes!("../assets/routes.png"), 240)
    }
    fn atlas(png: &'static [u8], height: i32) -> Option<Self> {
        unsafe {
            let mut stream = SHCreateMemStream(png.as_ptr(), png.len() as u32);
            if stream.is_null() {
                return None;
            }
            let mut bitmap = null_mut();
            if GdipCreateBitmapFromStream(stream, &mut bitmap) != 0 {
                IUnknown_AtomicRelease(&mut stream);
                return None;
            }
            // Convert once to premultiplied BGRA, not on each scaled tile draw.
            let mut atlas = null_mut();
            let status = GdipCloneBitmapAreaI(0, 0, 1280, height, 0xe200b, bitmap, &mut atlas);
            GdipDisposeImage(bitmap.cast());
            IUnknown_AtomicRelease(&mut stream);
            (status == 0).then(|| Self { bitmap: atlas })
        }
    }
    // Sample one emoji from the in-memory atlas; GDI+ writes into our own
    // fixed-size buffer. The original bitmap remains the static fallback.
    fn cloth(&self, tile: usize) -> Option<Vec<u32>> {
        if tile >= 256 {
            return None;
        }
        let mut pixels = vec![0u32; 64 * 64];
        let rect = windows_sys::Win32::Graphics::GdiPlus::Rect {
            X: (tile % 16 * 80 + 8) as i32,
            Y: (tile / 16 * 80 + 8) as i32,
            Width: 64,
            Height: 64,
        };
        let mut data = BitmapData {
            Width: 64,
            Height: 64,
            Stride: 256,
            PixelFormat: 0xe200b,
            Scan0: pixels.as_mut_ptr().cast(),
            Reserved: 0,
        };
        unsafe {
            if GdipBitmapLockBits(
                self.bitmap,
                &rect,
                (ImageLockModeRead | ImageLockModeUserInputBuf) as u32,
                0xe200b,
                &mut data,
            ) != 0
            {
                return None;
            }
            GdipBitmapUnlockBits(self.bitmap, &mut data);
        }
        Some(pixels)
    }

    pub fn wave(
        &self,
        c: &Canvas,
        tile: usize,
        old: Option<usize>,
        center: (f32, f32),
        radius: f32,
        age: f32,
    ) {
        let (x, y) = center;
        let Some(current) = self.cloth(tile) else {
            return self.draw(c, tile, x, y, radius);
        };
        let prev = old
            .filter(|id| *id != tile && age < 0.34)
            .and_then(|id| self.cloth(id));
        let n = (radius * 2. * c.scale()).round() as i32;
        let pad = (n + 4) / 5;
        let h = n + 2 * pad;
        let mut frame = vec![0u32; (h * n) as usize];
        let envelope = (age * 7.).min(1.) * ((0.92 - age) * 3.2).clamp(0., 1.);
        let reveal = (age / 0.34).clamp(0., 1.);
        let reveal = reveal * reveal * (3. - 2. * reveal);
        // The hoist is fixed. Sample the travelling fold at 3x resolution,
        // varying both the surface normal and the height towards the free edge.
        for ix in 0..n {
            for sx in 0..3 {
                let u = (ix as f32 + (sx as f32 + 0.5) / 3.) / n as f32;
                let (slope, normal) = (u * 6.4 - age * 10.).sin_cos();
                let wave = envelope * u;
                let lift = wave * slope * 0.115;
                let src_x = ((u + normal * wave * 0.036) * 64.).floor() as i32;
                if !(0..64).contains(&src_x) {
                    continue;
                }
                let light = 1. + normal * wave * 0.18;
                let cloth = prev.as_ref().filter(|_| u > reveal).unwrap_or(&current);
                for iy in 0..h {
                    for sy in 0..3 {
                        let v = ((iy - pad) as f32 + (sy as f32 + 0.5) / 3.) / n as f32;
                        let src_y = ((v - lift) * 64.).floor() as i32;
                        if !(0..64).contains(&src_y) {
                            continue;
                        }
                        let pixel = cloth[(src_y * 64 + src_x) as usize];
                        let a = pixel >> 24;
                        if a == 0 {
                            continue;
                        }
                        let channel = |shift: u32| {
                            ((((pixel >> shift) & 255) as f32 * light).round() as u32).min(a) / 9
                        };
                        frame[(iy * n + ix) as usize] +=
                            (a / 9) << 24 | channel(16) << 16 | channel(8) << 8 | channel(0);
                    }
                }
            }
        }
        unsafe {
            c.blit(
                &mut frame,
                (x * c.scale() - n as f32 * 0.5).round() as i32,
                (y * c.scale() - h as f32 * 0.5).round() as i32,
                n,
                h,
            );
        }
    }

    pub fn draw(&self, c: &Canvas, tile: usize, x: f32, y: f32, radius: f32) {
        let sx = (tile % 16 * 80 + 8) as f32;
        let sy = (tile / 16 * 80 + 8) as f32;
        unsafe {
            let mut state = 0;
            GdipSaveGraphics(c.g, &mut state);
            GdipSetInterpolationMode(c.g, InterpolationModeHighQualityBicubic);
            GdipSetPixelOffsetMode(c.g, PixelOffsetModeHalf);
            GdipDrawImageRectRect(
                c.g,
                self.bitmap.cast(),
                x - radius,
                y - radius,
                radius * 2.,
                radius * 2.,
                sx,
                sy,
                64.,
                64.,
                UnitPixel,
                std::ptr::null(),
                0,
                null_mut(),
            );
            GdipRestoreGraphics(c.g, state);
        }
    }
}
impl Drop for Flags {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.bitmap.cast());
        }
    }
}

pub struct Fonts(Vec<windows_sys::Win32::Foundation::HANDLE>);
impl Fonts {
    pub fn load() -> Self {
        let mut handles = Vec::new();
        for bytes in [include_bytes!("../fonts/Inter-Regular.ttf").as_slice()] {
            let mut count = 0;
            let h = unsafe {
                AddFontMemResourceEx(
                    bytes.as_ptr().cast(),
                    bytes.len() as u32,
                    null_mut(),
                    &mut count,
                )
            };
            if !h.is_null() {
                handles.push(h)
            }
        }
        Self(handles)
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for h in self.0.drain(..) {
                RemoveFontMemResourceEx(h);
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect(pub f32, pub f32, pub f32, pub f32);
impl Rect {
    pub fn inside(self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.0 + self.2 && y >= self.1 && y < self.1 + self.3
    }
    pub fn shrink(self, a: f32) -> Rect {
        Rect(self.0 + a, self.1 + a, self.2 - 2. * a, self.3 - 2. * a)
    }
}
pub const fn gray(v: u32) -> u32 {
    0xff000000 | v * 0x010101
}
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    gray(
        ((a & 255) as f32 * (1. - t) + (b & 255) as f32 * t)
            .round()
            .clamp(0., 255.) as u32,
    )
}
pub fn fade(col: u32, alpha: u32) -> u32 {
    (col & 0xffffff) | (alpha.min(255) << 24)
}
#[derive(Default)]
struct Dots {
    scale: f32,
    width: i32,
    height: i32,
    pixels: Vec<u32>,
    ink: u32,
}
thread_local! {static MAP:std::cell::RefCell<Dots>=std::cell::RefCell::new(Dots::default());}
impl Dots {
    fn new(scale: f32, ink: u32) -> Self {
        let width = (1000. * scale).ceil() as i32;
        let height = (488. * scale).ceil() as i32;
        let mut pixels = vec![0u32; (width * height) as usize];
        let r = 1.42 * scale;
        for row in crate::earth::EARTH.chunks_exact(3) {
            let y = row[1] as f32;
            for off in (0..=row[2]).step_by(6) {
                let x = (row[0] + off) as f32;
                let opacity = map_opacity(x, y) * 46.;
                if opacity <= 0. {
                    continue;
                }
                let cx = x * scale;
                let cy = (y + 56.42) * scale;
                for py in ((cy - r - 1.) as i32).max((73. * scale) as i32)
                    ..((cy + r + 1.).ceil() as i32).min(height)
                {
                    for px in
                        ((cx - r - 1.) as i32).max(0)..((cx + r + 1.).ceil() as i32).min(width)
                    {
                        let d = ((px as f32 + 0.5 - cx).powi(2) + (py as f32 + 0.5 - cy).powi(2))
                            .sqrt();
                        let a = ((r + 0.5 - d).clamp(0., 1.) * opacity).round() as u32;
                        pixels[(py * width + px) as usize] =
                            (a << 24) | (((ink & 255) * a + 127) / 255) * 0x10101;
                    }
                }
            }
        }
        Self {
            scale,
            width,
            height,
            pixels,
            ink,
        }
    }
}
fn map_opacity(x: f32, y: f32) -> f32 {
    ((x - 500.).abs() / 120. - 1.48).clamp(0., 1.)
        * ((y - 18.) / 90.).clamp(0., 1.)
        * ((423. - y) / 90.).clamp(0., 1.)
}
#[derive(Clone, Copy)]
pub struct MenuBand {
    pub mid: f32,
    pub height: f32,
    pub reach: f32,
    pub alpha: f32,
}

pub struct Canvas {
    pub g: *mut GpGraphics,
    pub bg: u32,
    pub ink: u32,
    pub muted: u32,
    pub card: u32,
    pub line: u32,
    pub hi: u32,
    scale: f32,
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.g);
        }
    }
}
impl Canvas {
    pub unsafe fn new(dc: HDC, dark: bool, scale: f32) -> Self {
        let mut g = null_mut();
        GdipCreateFromHDC(dc, &mut g);
        Self::setup(g, dark, scale)
    }
    pub unsafe fn from_image(image: *mut GpBitmap, dark: bool, scale: f32) -> Option<Self> {
        let mut g = null_mut();
        if GdipGetImageGraphicsContext(image.cast(), &mut g) != 0 {
            return None;
        }
        Some(Self::setup(g, dark, scale))
    }
    unsafe fn setup(g: *mut GpGraphics, dark: bool, scale: f32) -> Self {
        GdipSetPageUnit(g, UnitPixel);
        GdipScaleWorldTransform(g, scale, scale, MatrixOrderPrepend);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let [bg, ink, muted, card, line, hi] = if dark {
            [16, 250, 176, 28, 44, 40]
        } else {
            [255, 10, 95, 246, 225, 235]
        };
        Self {
            g,
            scale,
            bg: gray(bg),
            ink: gray(ink),
            muted: gray(muted),
            card: gray(card),
            line: gray(line),
            hi: gray(hi),
        }
    }
    pub fn clear(&self) {
        unsafe {
            GdipGraphicsClear(self.g, self.bg);
        }
    }
    pub fn width(&self, s: &str, size: f32, bold: bool) -> f32 {
        typeface::measure(s, typeface::face(bold, size), size * self.scale) / self.scale
    }
    pub fn text(&self, s: &str, r: Rect, size: f32, bold: bool, c: u32, align: i32) {
        if r.2 <= 0. || s.is_empty() {
            return;
        }
        let scale = self.scale;
        typeface::with_mask(
            s,
            typeface::face(bold, size),
            size * scale,
            r.2 * scale,
            |mask| {
                let w = mask.width as i32;
                let h = mask.height as i32;
                let dx = match align {
                    1 => (r.2 * scale - w as f32) * 0.5,
                    2 => r.2 * scale - w as f32 + 2.,
                    _ => -2.,
                };
                let x = (r.0 * scale + dx).round() as i32;
                let y = ((r.1 + r.3 * 0.5) * scale - h as f32 * 0.5).round() as i32;
                self.mask(&mask.pixels, w, h, x, y, c);
            },
        )
    }
    pub fn scale(&self) -> f32 {
        self.scale
    }
    pub fn mask(&self, alpha: &[u8], w: i32, h: i32, x: i32, y: i32, c: u32) {
        if w <= 0 || h <= 0 || alpha.len() != w as usize * h as usize {
            return;
        }
        let mut pixels = alpha
            .iter()
            .map(|&v| {
                let a = (v as u32 * (c >> 24) + 127) / 255;
                let channel = |shift: u32| (((c >> shift & 255) * a + 127) / 255) << shift;
                (a << 24) | channel(16) | channel(8) | channel(0)
            })
            .collect::<Vec<_>>();
        unsafe {
            self.blit(&mut pixels, x, y, w, h);
        }
    }
    unsafe fn blit(&self, pixels: &mut [u32], x: i32, y: i32, w: i32, h: i32) {
        let mut bitmap = null_mut();
        if GdipCreateBitmapFromScan0(
            w,
            h,
            4 * w,
            0xe200b,
            pixels.as_mut_ptr().cast(),
            &mut bitmap,
        ) == 0
        {
            let mut state = 0;
            GdipSaveGraphics(self.g, &mut state);
            GdipResetWorldTransform(self.g);
            GdipSetInterpolationMode(self.g, InterpolationModeNearestNeighbor);
            GdipSetPixelOffsetMode(self.g, PixelOffsetModeHalf);
            GdipDrawImageRectRectI(
                self.g,
                bitmap.cast(),
                x,
                y,
                w,
                h,
                0,
                0,
                w,
                h,
                UnitPixel,
                std::ptr::null(),
                0,
                null_mut(),
            );
            GdipRestoreGraphics(self.g, state);
            GdipDisposeImage(bitmap.cast());
        }
    }
    pub fn center(&self, s: &str, r: Rect, size: f32, bold: bool, c: u32) {
        self.text(s, r, size, bold, c, 1)
    }
    // A single outline joins the raised tab to the page. The two bottom
    // corners turn outwards, so there is no seam under the selected label.
    pub fn tab_strip(&self, width: f32, bottom: f32, active: Option<Rect>) {
        let bar = if self.bg < self.ink {
            gray(8)
        } else {
            gray(242)
        };
        self.rounded(Rect(-1., -1., width + 2., bottom + 2.), 0., bar);
        unsafe {
            let mut path = null_mut();
            GdipCreatePath(FillModeWinding, &mut path);
            if let Some(Rect(x, y, w, h)) = active {
                let r = (h * 0.30).min(13.);
                let d = 2. * r;
                GdipAddPathLine(path, -1., bottom, x - r, bottom);
                GdipAddPathArc(path, x - d, bottom - d, d, d, 90., -90.);
                GdipAddPathArc(path, x, y, d, d, 180., 90.);
                GdipAddPathArc(path, x + w - d, y, d, d, 270., 90.);
                GdipAddPathArc(path, x + w, bottom - d, d, d, 180., -90.);
                GdipAddPathLine(path, x + w + r, bottom, width + 1., bottom);
            } else {
                GdipAddPathLine(path, -1., bottom, width + 1., bottom);
            }
            GdipAddPathLine(path, width + 1., bottom, width + 1., bottom + 4.);
            GdipAddPathLine(path, width + 1., bottom + 4., -1., bottom + 4.);
            let mut brush = null_mut();
            GdipCreateSolidFill(self.bg, &mut brush);
            GdipFillPath(self.g, brush.cast(), path);
            GdipDeleteBrush(brush.cast());
            let mut pen = null_mut();
            GdipCreatePen1(fade(self.line, 112), 1. / self.scale, UnitWorld, &mut pen);
            // Stroke only the upper contour, leaving the page open below.
            let mut state = 0;
            GdipSaveGraphics(self.g, &mut state);
            GdipSetClipRect(self.g, 0., 0., width, bottom + 2., CombineModeIntersect);
            GdipDrawPath(self.g, pen, path);
            GdipRestoreGraphics(self.g, state);
            GdipDeletePen(pen);
            GdipDeletePath(path);
        }
    }

    pub fn clipped(&self, r: Rect, draw: impl FnOnce()) {
        unsafe {
            let mut state = 0;
            GdipSaveGraphics(self.g, &mut state);
            GdipSetClipRect(self.g, r.0, r.1, r.2, r.3, CombineModeIntersect);
            draw();
            GdipRestoreGraphics(self.g, state);
        }
    }

    // Buttons use the same curved sides as a menu with a single row.
    pub fn elastic(&self, r: Rect, radius: f32, fill: u32, reach: f32) {
        if reach <= 0.01 {
            self.rounded(r, radius, fill);
            return;
        }
        let band = MenuBand {
            mid: r.1 + r.3 * 0.5,
            height: r.3.min(28.),
            reach,
            alpha: 0.,
        };
        self.contour(r, radius, band, fill, false);
    }

    // Keep adjacent segments inside their own cells as the corners flex.
    pub fn segment(&self, r: Rect, radius: f32, fill: u32, amount: f32) {
        let dx = 3. * amount;
        let dy = 2. * amount;
        self.elastic(
            Rect(r.0 + dx, r.1 - dy, r.2 - 2. * dx, r.3 + 2. * dy),
            radius,
            fill,
            dx,
        );
    }

    pub fn menu_band(&self, r: Rect, radius: f32, band: MenuBand) {
        self.contour(r, radius, band, self.card, true);
    }

    pub fn menu_shadow(&self, r: Rect, radius: f32, amount: f32) {
        let strength = amount.clamp(0., 1.) * if self.bg < self.ink { 1. } else { 0.32 };
        for (pad, alpha) in [(11., 6.), (8., 10.), (5., 16.), (3., 25.), (1., 32.)] {
            let mut layer = r.shrink(-pad);
            layer.1 += 2. + pad * 0.25;
            self.rounded(layer, radius + pad, fade(0, (alpha * strength) as u32));
        }
    }

    fn contour(&self, r: Rect, radius: f32, band: MenuBand, fill: u32, menu: bool) {
        let Rect(x, y, w, h) = r;
        let mid = band.mid;
        let half = band.height * 0.5;
        let radius = radius.min(h / 2.).min(w / 2.);
        // Blend into one continuous quarter ellipse at the first/last item.
        // End the highlight at that same edge, including the menu's padding.
        let near = |gap: f32| {
            let t = (1. - (gap - 8.) / (radius + 4.)).clamp(0., 1.);
            t * t * (3. - 2. * t)
        };
        let top = (mid - half - y).max(0.);
        let bottom = (y + h - mid - half).max(0.);
        unsafe {
            let mut path = null_mut();
            if GdipCreatePath(FillModeWinding, &mut path) != 0 {
                return;
            }
            for (edge, sign, end, dir, reverse) in [
                (x + w, 1., y, 1., false),
                (x + w, 1., y + h, -1., true),
                (x, -1., y + h, -1., false),
                (x, -1., y, 1., true),
            ] {
                let distance = (mid - end) * dir;
                let proximity = if distance <= radius {
                    1.
                } else {
                    near(distance - half) * (band.reach / 3.).min(1.)
                };
                let corner = radius.min(distance) + (distance - radius).max(0.) * proximity;
                let join = (distance - half - 10.).max(corner);
                let side = edge + sign * proximity * band.reach;
                let outer = edge + sign * band.reach;
                let bend = (distance - join).max(0.) * 0.46;
                let bezier = |a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)| {
                    let [p, q, s, t] = if reverse { [d, c, b, a] } else { [a, b, c, d] };
                    GdipAddPathBezier(path, p.0, p.1, q.0, q.1, s.0, s.1, t.0, t.1);
                };
                let arc = || {
                    bezier(
                        (edge - sign * radius, end),
                        (
                            edge - sign * radius
                                + sign * (radius + proximity * band.reach) * 0.552285,
                            end,
                        ),
                        (side, end + dir * corner * 0.447715),
                        (side, end + dir * corner),
                    )
                };
                let bulge = || {
                    bezier(
                        (side, end + dir * join),
                        (side, end + dir * (join + bend)),
                        (outer, mid - dir * bend),
                        (outer, mid),
                    )
                };
                if proximity >= 1. {
                    arc();
                } else if reverse {
                    bulge();
                    arc();
                } else {
                    arc();
                    bulge();
                }
            }
            GdipClosePathFigure(path);
            let mut brush = null_mut();
            GdipCreateSolidFill(fill, &mut brush);
            GdipFillPath(self.g, brush.cast(), path);
            if !menu {
                GdipDeleteBrush(brush.cast());
                GdipDeletePath(path);
                return;
            }
            let mut state = 0;
            GdipSaveGraphics(self.g, &mut state);
            let start = mid - half - near(top) * (top + 1.);
            let end = mid + half + near(bottom) * (bottom + 1.);
            GdipSetClipRect(
                self.g,
                x - band.reach - 1.,
                start,
                w + band.reach * 2. + 2.,
                end - start,
                CombineModeIntersect,
            );
            GdipSetSolidFillColor(
                brush,
                mix(self.card, mix(self.hi, self.ink, 0.055), band.alpha),
            );
            GdipFillPath(self.g, brush.cast(), path);
            GdipRestoreGraphics(self.g, state);
            GdipDeleteBrush(brush.cast());
            let mut pen = null_mut();
            GdipCreatePen1(self.line, 1., UnitWorld, &mut pen);
            GdipDrawPath(self.g, pen, path);
            GdipDeletePen(pen);
            GdipDeletePath(path);
        }
    }

    pub fn rounded(&self, r: Rect, radius: f32, c: u32) {
        unsafe {
            let Rect(x, y, w, h) = r;
            let d = (radius * 2.).min(w).min(h);
            let mut b = null_mut();
            GdipCreateSolidFill(c, &mut b);
            if d < 1. {
                GdipFillRectangle(self.g, b.cast(), x, y, w, h);
            } else {
                let mut path = null_mut();
                GdipCreatePath(FillModeWinding, &mut path);
                for (xx, yy, start) in [
                    (x, y, 180.),
                    (x + w - d, y, 270.),
                    (x + w - d, y + h - d, 0.),
                    (x, y + h - d, 90.),
                ] {
                    GdipAddPathArc(path, xx, yy, d, d, start, 90.);
                }
                GdipClosePathFigure(path);
                GdipFillPath(self.g, b.cast(), path);
                GdipDeletePath(path);
            }
            GdipDeleteBrush(b.cast());
        }
    }
    pub fn dot(&self, x: f32, y: f32, r: f32, c: u32) {
        unsafe {
            let mut b = null_mut();
            GdipCreateSolidFill(c, &mut b);
            GdipFillEllipse(self.g, b.cast(), x - r, y - r, 2. * r, 2. * r);
            GdipDeleteBrush(b.cast());
        }
    }
    pub fn stroke(&self, pts: &[(f32, f32)], w: f32, c: u32) {
        unsafe {
            if pts.len() < 2 {
                return;
            }
            let mut p = null_mut();
            GdipCreatePen1(c, w, UnitWorld, &mut p);
            GdipSetPenStartCap(p, LineCapRound);
            GdipSetPenEndCap(p, LineCapRound);
            GdipSetPenLineJoin(p, LineJoinRound);
            let v = pts
                .iter()
                .map(|&(x, y)| PointF { X: x, Y: y })
                .collect::<Vec<_>>();
            GdipDrawLines(self.g, p, v.as_ptr(), v.len() as i32);
            GdipDeletePen(p);
        }
    }
    pub fn arc(&self, x: f32, y: f32, r: f32, start: f32, angle: f32, width: f32, c: u32) {
        unsafe {
            let mut p = null_mut();
            GdipCreatePen1(c, width, UnitWorld, &mut p);
            GdipSetPenStartCap(p, LineCapRound);
            GdipSetPenEndCap(p, LineCapRound);
            GdipDrawArc(self.g, p, x - r, y - r, r * 2., r * 2., start, angle);
            GdipDeletePen(p);
        }
    }
    pub fn earth(&self, active: bool, pos: f32) {
        unsafe {
            MAP.with(|m| {
                let mut dots = m.borrow_mut();
                if dots.scale != self.scale || dots.ink != self.ink {
                    *dots = Dots::new(self.scale, self.ink);
                }
                let (w, h) = (dots.width, dots.height);
                self.blit(&mut dots.pixels, 0, 0, w, h);
            });
            if !active {
                return;
            }
            for (x, y, k) in [(135., 158., 0.005), (822., 185., -0.004)] {
                for i in -28..28 {
                    let t = i as f32 * 9.;
                    let pt = |u: f32| (x + u, y + 56. + k * u * u + u * 0.49);
                    let (a, b) = pt(t);
                    if (0.0..=1000.).contains(&a) && b > 73. && b < 475. {
                        self.stroke(
                            &[(a, b), pt(t + 4.)],
                            1.45,
                            fade(self.ink, (map_opacity(a, b - 56.) * 149.) as u32),
                        );
                    }
                }
                let pulse = (pos * std::f32::consts::PI / 1.2).sin();
                self.dot(
                    x,
                    y + 56.,
                    13. + pulse,
                    fade(self.ink, (30. + pulse * 9.) as u32),
                );
                self.dot(x, y + 56., 7., self.bg);
                self.dot(x, y + 56., 4.8, self.ink);
            }
        }
    }
    pub fn check(&self, x: f32, y: f32, r: f32, bg: u32, fg: u32) {
        self.dot(x, y, r, bg);
        self.stroke(
            &[
                (x - r * 0.46, y),
                (x - r * 0.12, y + r * 0.34),
                (x + r * 0.48, y - r * 0.32),
            ],
            1.8,
            fg,
        );
    }
    pub fn star(&self, x: f32, y: f32, radius: f32, full: bool, col: u32) {
        let points = (0..=10)
            .map(|i| {
                let r = if i % 2 == 0 { radius } else { radius * 0.5 };
                let (s, c) = (std::f32::consts::PI * i as f32 / 5.).sin_cos();
                (x + r * s, y - r * c)
            })
            .collect::<Vec<_>>();
        if full {
            unsafe {
                let vertices = points
                    .iter()
                    .map(|(x, y)| PointF { X: *x, Y: *y })
                    .collect::<Vec<_>>();
                let mut brush = null_mut();
                GdipCreateSolidFill(self.ink, &mut brush);
                GdipFillPolygon(self.g, brush.cast(), vertices.as_ptr(), 10, FillModeWinding);
                GdipDeleteBrush(brush.cast());
            }
        }
        self.stroke(&points, 1.55, if full { self.ink } else { col });
    }
    pub fn graph(&self, r: Rect, values: &[Option<f32>]) {
        let peak = values.iter().flatten().copied().fold(0.001f32, f32::max);
        for i in 0..5 {
            self.rounded(Rect(r.0, r.1 + r.3 * i as f32 / 4., r.2, 1.), 0., self.line)
        }
        if values.iter().flatten().count() == 0 {
            self.center("Пока нет измерений", r, 15., false, self.muted);
            return;
        }
        let mut points = Vec::new();
        for (i, v) in values.iter().enumerate() {
            let x = r.0 + r.2 * i as f32 / (values.len().max(2) - 1) as f32;
            if let Some(val) = v {
                points.push((x, r.1 + r.3 * (0.94 - 0.88 * val / peak)));
            } else if !points.is_empty() {
                self.stroke(&points, 1.7, self.ink);
                points.clear()
            }
        }
        if let Some(&(x, y)) = points.last() {
            self.stroke(&points, 2.1, self.ink);
            self.dot(x, y, 3.2, self.ink);
        }
    }
}
