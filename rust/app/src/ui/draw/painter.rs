use jayos_core::model::ProviderId;

use crate::ui::gfx::Gfx;
use crate::ui::look::theme;
use crate::ui::path;
use crate::ui::textcache::{self, Face};
use crate::view::Icon;
use super::*;

#[derive(Clone, Debug)]
pub struct Hit<A = HitAction> {
    pub rect: D2D_RECT_F,
    pub action: A,
    pub drag: bool,
}

pub fn hit_at<A>(hits: &[Hit<A>], x: f32, y: f32) -> Option<&Hit<A>> {
    hits.iter().rev().find(|h| inside(&h.rect, x, y))
}

pub fn action_at<A: Clone>(hits: &[Hit<A>], x: f32, y: f32) -> Option<A> {
    hit_at(hits, x, y).map(|h| h.action.clone())
}

pub struct Painter<'a, A = HitAction> {
    pub g: &'a Gfx,
    pub res: &'a Res,
    pub face: Face,
    pub alpha: f32,
    pub interactive: bool,
    pub hits: &'a mut Vec<Hit<A>>,
    pub hit_clip: Option<D2D_RECT_F>,
    pub hover: Option<A>,
    pub pressed: Option<A>,
    pub scale: f32,
    offset: (f32, f32),
}

impl<'a, A> Painter<'a, A> {
    pub fn new(g: &'a Gfx, res: &'a Res, face: Face, alpha: f32, hits: &'a mut Vec<Hit<A>>) -> Self {
        Painter { g, res, face, alpha, interactive: alpha > 0.5, hits, hit_clip: None, hover: None, pressed: None, scale: 1.0, offset: (0.0, 0.0) }
    }

    pub fn hit(&mut self, r: D2D_RECT_F, action: A) {
        self.hit_as(r, action, false);
    }
    pub fn hit_drag(&mut self, r: D2D_RECT_F, action: A) {
        self.hit_as(r, action, true);
    }
    fn hit_as(&mut self, r: D2D_RECT_F, action: A, drag: bool) {
        let (s, (x, y)) = (self.scale, self.offset);
        let r = D2D_RECT_F { left: (r.left + x) * s, top: (r.top + y) * s, right: (r.right + x) * s, bottom: (r.bottom + y) * s };
        let c = self.hit_clip.unwrap_or(r);
        let rect = D2D_RECT_F { left: r.left.max(c.left), top: r.top.max(c.top), right: r.right.min(c.right), bottom: r.bottom.min(c.bottom) };
        if self.interactive && rect.right > rect.left && rect.bottom > rect.top {
            self.hits.push(Hit { rect, action, drag });
        }
    }

    pub fn dc(&self) -> &ID2D1DeviceContext {
        &self.g.dc
    }
    fn shade(&self, c: D2D1_COLOR_F) -> D2D1_COLOR_F {
        let c = if self.face == Face::Popup { c } else { theme::map_f(c) };
        D2D1_COLOR_F { a: c.a * self.alpha, ..c }
    }
    pub fn color(&self, c: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe { self.res.brush.SetColor(&self.shade(c)) };
        &self.res.brush
    }

    pub fn fill_rr(&self, r: D2D_RECT_F, radius: f32, c: D2D1_COLOR_F) {
        unsafe { self.dc().FillRoundedRectangle(&rr(r, radius), self.color(c)) };
    }
    pub fn fill(&self, r: D2D_RECT_F, radius: f32, c: u32) {
        self.fill_rr(r, radius, argb(c));
    }
    pub fn fill_rgb(&self, r: D2D_RECT_F, radius: f32, c: u32) {
        self.fill_rr(r, radius, rgb(c, 1.0));
    }
    pub fn outline(&self, r: D2D_RECT_F, radius: f32, c: u32, width: f32, style: Option<&ID2D1StrokeStyle>) {
        let h = width / 2.0;
        let r = D2D_RECT_F { left: r.left + h, top: r.top + h, right: r.right - h, bottom: r.bottom - h };
        unsafe { self.dc().DrawRoundedRectangle(&rr(r, (radius - h).max(0.0)), self.color(argb(c)), width, style) };
    }
    pub fn stroke(&self, r: D2D_RECT_F, radius: f32, c: u32, width: f32) {
        self.outline(r, radius, c, width, None);
    }
    pub fn boxed(&self, r: D2D_RECT_F, radius: f32, fill: u32, border: u32) {
        if fill >> 24 < 0xFF || border >> 24 < 0xFF {
            self.fill(r, radius, fill);
            return self.stroke(r, radius, border, 1.0);
        }
        self.fill(r, radius, border);
        self.fill(rect(r.left + 1.0, r.top + 1.0, r.right - r.left - 2.0, r.bottom - r.top - 2.0), radius - 1.0, fill);
    }
    pub fn progress(&self, r: D2D_RECT_F, done: f32, track: u32, color: u32) {
        let h = r.bottom - r.top;
        self.fill(r, h / 2.0, track);
        let w = (r.right - r.left) * done.clamp(0.0, 1.0);
        if w > 0.5 {
            self.fill_rgb(rect(r.left, r.top, w.max(h), h), h / 2.0, color);
        }
    }
    pub fn ellipse(&self, cx: f32, cy: f32, r: f32, c: D2D1_COLOR_F) {
        unsafe { self.dc().FillEllipse(&round(cx, cy, r), self.color(c)) };
    }
    pub fn circle(&self, cx: f32, cy: f32, r: f32, c: u32) {
        self.ellipse(cx, cy, r, argb(c));
    }
    pub fn ring(&self, cx: f32, cy: f32, r: f32, c: D2D1_COLOR_F, width: f32) {
        unsafe { self.dc().DrawEllipse(&round(cx, cy, r), self.color(c), width, None) };
    }
    pub fn gradient(&self, r: D2D_RECT_F, radius: f32, stops: &[(f32, u32)], from: (f32, f32), to: (f32, f32)) {
        let stops: Vec<_> = stops.iter().map(|&(at, c)| (at, self.shade(argb(c)))).collect();
        if let Some(b) = gradient(self.dc(), &stops, v2(from.0, from.1), v2(to.0, to.1)) {
            unsafe { self.dc().FillRoundedRectangle(&rr(r, radius), &b) };
        }
    }
    pub fn fade(&self, r: D2D_RECT_F, radius: f32, stops: &[(f32, u32)]) {
        self.gradient(r, radius, stops, (0.0, r.top), (0.0, r.bottom));
    }

    pub fn push_transform(&self, m: Matrix3x2) -> Matrix3x2 {
        let mut old = Matrix3x2::identity();
        unsafe { self.dc().GetTransform(&mut old) };
        self.set_transform(m * old);
        old
    }
    pub fn set_transform(&self, m: Matrix3x2) {
        unsafe { self.dc().SetTransform(&m) };
    }
    pub fn set_offset(&mut self, x: f32, y: f32) {
        self.offset = (x, y);
        self.set_transform(xform(self.scale, x * self.scale, y * self.scale));
    }
    pub fn scaled(&mut self, s: f32, cx: f32, cy: f32, f: impl FnOnce(&mut Self)) {
        let old = self.push_transform(xform(s, cx * (1.0 - s), cy * (1.0 - s)));
        f(self);
        self.set_transform(old);
    }
    pub fn push_clip(&self, r: D2D_RECT_F, radius: f32) {
        self.layer(rect(-1e5, -1e5, 2e5, 2e5), r, radius, 1.0);
    }
    pub fn pop_clip(&self) {
        unsafe { self.dc().PopLayer() };
    }
    fn layer(&self, bounds: D2D_RECT_F, r: D2D_RECT_F, radius: f32, alpha: f32) {
        let geo = unsafe { self.g.d2d_factory.CreateRoundedRectangleGeometry(&rr(r, radius)) };
        push_mask(self.dc(), geo.and_then(|g| g.cast()).ok(), bounds, alpha);
    }
    pub fn cropped(&mut self, r: D2D_RECT_F, f: impl FnOnce(&mut Self)) {
        unsafe { self.dc().PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
        f(self);
        unsafe { self.dc().PopAxisAlignedClip() };
    }

    pub fn text(&self, s: &str, size: f32, weight: i32, c: u32, r: D2D_RECT_F, align: u8) {
        self.text_in(self.face, s, size, weight, c, r, align);
    }
    pub fn glyph(&self, ch: char, size: f32, c: u32, r: D2D_RECT_F) {
        let face = if self.face == Face::Popup { Face::PopupIcons } else { Face::Icons };
        self.text_in(face, ch.encode_utf8(&mut [0; 4]), size, REGULAR, c, r, 2);
    }
    #[allow(clippy::too_many_arguments)]
    fn text_in(&self, face: Face, s: &str, size: f32, weight: i32, c: u32, r: D2D_RECT_F, align: u8) {
        if let Some(f) = textcache::format(&self.g.dwrite, face, size, weight, align, false).filter(|_| !s.is_empty()) {
            textcache::draw(&self.g.dwrite, self.dc(), s, &f, &r, self.color(rgb(c, 1.0)));
        }
    }
    pub fn measure(&self, s: &str, size: f32, weight: i32) -> f32 {
        measure(self.g, self.face, s, size, weight)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn label(&self, s: &str, size: f32, weight: i32, c: u32, x: f32, y: f32, h: f32) -> f32 {
        let w = self.measure(s, size, weight);
        self.text(s, size, weight, c, rect(x, y, w + 2.0, h), 0);
        w
    }
    #[allow(clippy::too_many_arguments)]
    pub fn wrapped(&self, face: Face, s: &str, size: f32, weight: i32, c: u32, x: f32, y: f32, w: f32, max_h: f32) -> f32 {
        let (Some(layout), h) = wrapped_layout(self.g, face, s, size, weight, w) else { return 0.0 };
        unsafe {
            if h > max_h {
                self.dc().PushAxisAlignedClip(&rect(x, y, w + 2.0, max_h), D2D1_ANTIALIAS_MODE_ALIASED);
            }
            self.dc().DrawTextLayout(v2(x, y), &layout, self.color(rgb(c, 1.0)), D2D1_DRAW_TEXT_OPTIONS_NONE);
            if h > max_h {
                self.dc().PopAxisAlignedClip();
            }
        }
        h.min(max_h)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn wrap(&self, s: &str, size: f32, weight: i32, c: u32, x: f32, y: f32, w: f32) -> f32 {
        self.wrapped(self.face, s, size, weight, c, x, y, w, f32::MAX)
    }
    pub fn wrap_height(&self, s: &str, size: f32, weight: i32, w: f32) -> f32 {
        wrapped_layout(self.g, self.face, s, size, weight, w).1
    }

    pub fn figure(&self, data: &str, c: D2D1_COLOR_F, stroke: Option<(f32, &ID2D1StrokeStyle)>) {
        if let Ok(geo) = path::geometry(&self.g.d2d_factory, data) {
            self.geometry(&geo, c, stroke);
        }
    }
    fn geometry(&self, geo: &ID2D1PathGeometry, c: D2D1_COLOR_F, stroke: Option<(f32, &ID2D1StrokeStyle)>) {
        unsafe {
            match stroke {
                Some((width, style)) => self.dc().DrawGeometry(geo, self.color(c), width, style),
                None => self.dc().FillGeometry(geo, self.color(c), None),
            }
        }
    }
    fn shape(&self, data: &'static str, s: f32, x: f32, y: f32, c: u32, stroke: Option<f32>) {
        let Some(geo) = self.res.shape(self.g, data) else { return };
        let old = self.push_transform(xform(s, x, y));
        self.geometry(&geo, rgb(c, 1.0), stroke.map(|w| (w / s, &self.res.round)));
        self.set_transform(old);
    }
    pub fn line_icon(&self, data: &'static str, x: f32, y: f32, size: f32, c: u32, thickness: f32) {
        self.shape(data, size / 16.0, x, y, c, Some(thickness));
    }
    pub fn fill_icon(&self, data: &'static str, x: f32, y: f32, size: f32, grid: f32, c: u32) {
        self.shape(data, size / grid, x, y, c, None);
    }
    pub fn icon(&self, i: Icon, x: f32, y: f32, size: f32, c: u32, thickness: f32) {
        self.line_icon(i.data(), x, y, size, c, thickness);
    }

    pub fn image(&self, bmp: &ID2D1Bitmap1, r: D2D_RECT_F, radius: f32) {
        let size = unsafe { bmp.GetSize() };
        if size.width < 1.0 || size.height < 1.0 {
            return;
        }
        let (bw, bh) = (r.right - r.left, r.bottom - r.top);
        let s = (bw / size.width).max(bh / size.height);
        let (sw, sh) = (bw / s, bh / s);
        self.layer(r, r, radius, self.alpha);
        self.bitmap(bmp, r, 1.0, Some(rect((size.width - sw) / 2.0, (size.height - sh) / 2.0, sw, sh)));
        self.pop_clip();
    }
    pub fn plain_image(&self, bmp: &ID2D1Bitmap1, r: D2D_RECT_F) {
        self.bitmap(bmp, r, self.alpha, None);
    }
    fn bitmap(&self, bmp: &ID2D1Bitmap1, r: D2D_RECT_F, alpha: f32, src: Option<D2D_RECT_F>) {
        let src = src.as_ref().map(std::ptr::from_ref);
        unsafe { self.dc().DrawBitmap(bmp, Some(&r), alpha, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, src, None) };
    }
    pub fn app_icon(&self, x: f32, y: f32, size: f32) {
        if let Some(bmp) = self.res.icon(self.g, None) {
            self.image(&bmp, rect(x, y, size, size), 0.0);
        }
    }
    pub fn provider_tile(&self, id: ProviderId, x: f32, y: f32, size: f32, radius: f32) {
        let r = rect(x, y, size, size);
        if let Some(bmp) = self.res.icon(self.g, Some(id)) {
            return self.image(&bmp, r, radius);
        }
        self.fill_rgb(r, radius, 0x3A3A3C);
        self.text(&crate::view::provider_name(id)[..1], (size * 0.4).max(7.5), BOLD, 0xFFFFFF, r, 2);
    }
}

pub fn faded<A>(p: &mut Painter<A>, by: f32, paint: impl FnOnce(&mut Painter<A>)) {
    let was = p.alpha;
    p.alpha = was * by;
    paint(p);
    p.alpha = was;
}

fn round(cx: f32, cy: f32, r: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE { point: v2(cx, cy), radiusX: r, radiusY: r }
}

pub(super) fn push_mask(dc: &ID2D1DeviceContext, mask: Option<ID2D1Geometry>, bounds: D2D_RECT_F, opacity: f32) {
    let layer = D2D1_LAYER_PARAMETERS1 {
        contentBounds: bounds,
        geometricMask: std::mem::ManuallyDrop::new(mask),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: Matrix3x2::identity(),
        opacity,
        opacityBrush: std::mem::ManuallyDrop::new(None),
        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
    };
    unsafe { dc.PushLayer(&layer, None) };
    drop(std::mem::ManuallyDrop::into_inner(layer.geometricMask));
}

pub fn measure(g: &Gfx, face: Face, s: &str, size: f32, weight: i32) -> f32 {
    textcache::format(&g.dwrite, face, size, weight, 0, false).map_or(0.0, |f| textcache::width(&g.dwrite, s, &f))
}

pub(super) fn wrapped_layout(g: &Gfx, face: Face, s: &str, size: f32, weight: i32, w: f32) -> (Option<IDWriteTextLayout>, f32) {
    let layout = textcache::format(&g.dwrite, face, size, weight, 0, true).filter(|_| !s.is_empty()).and_then(|f| textcache::layout(&g.dwrite, s, &f, w, 10_000.0));
    layout.map_or((None, 0.0), |(l, (_, h))| (Some(l), h.ceil()))
}

pub(super) fn gradient(dc: &ID2D1DeviceContext, stops: &[(f32, D2D1_COLOR_F)], a: Vector2, b: Vector2) -> Option<ID2D1LinearGradientBrush> {
    let stops: Vec<_> = stops.iter().map(|&(position, color)| D2D1_GRADIENT_STOP { position, color }).collect();
    unsafe {
        let coll = dc
            .CreateGradientStopCollection(
                &stops,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_BUFFER_PRECISION_8BPC_UNORM,
                D2D1_EXTEND_MODE_CLAMP,
                D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT,
            )
            .ok()?;
        dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: a, endPoint: b }, None, &coll).ok()
    }
}
