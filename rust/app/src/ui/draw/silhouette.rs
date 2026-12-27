use crate::ui::gfx::Gfx;
use crate::ui::path;
use super::*;

pub fn silhouette(g: &Gfx, cx: f32, w: f32, h: f32, rb: f32, s: f32, rt: f32) -> Result<ID2D1PathGeometry> {
    path::geometry(&g.d2d_factory, &silhouette_data(cx, w, h, rb, s, rt))
}

pub fn silhouette_data(cx: f32, w: f32, h: f32, rb: f32, s: f32, rt: f32) -> String {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let x = cx - w / 2.0;
    let r = x + w;
    let rb = rb.clamp(0.0, (w / 2.0).min(h));
    let s = if s > 0.05 { s.min((h - rb).max(0.0)) } else { s };
    let y = h - rb;
    let sides = format!("L{x},{y} A{rb},{rb} 0 0 0 {},{h} L{},{h} A{rb},{rb} 0 0 0 {r},{y}", x + rb, r - rb);
    if s > 0.05 {
        return format!("M{},0 A{s},{s} 0 0 1 {x},{s} {sides} L{r},{s} A{s},{s} 0 0 1 {},0 Z", x - s, r + s);
    }
    let rt = rt.min((w / 2.0).min((h - rb).max(0.0))).max(0.0);
    if rt > 0.05 {
        return format!("M{x},{rt} {sides} L{r},{rt} A{rt},{rt} 0 0 0 {},0 L{},0 A{rt},{rt} 0 0 0 {x},{rt} Z", r - rt, x + rt);
    }
    format!("M{x},0 {sides} L{r},0 Z")
}

pub(super) fn backdrop_brush(g: &Gfx, panel: u32) -> Option<ID2D1LinearGradientBrush> {
    let panel = crate::ui::look::theme::panel_bg(panel);
    let bezel = crate::ui::look::theme::bezel();
    let stops = [(0.0, bezel), (0.07, bezel), (0.24, panel), (1.0, panel)].map(|(at, c)| (at, rgb(c, 1.0)));
    gradient(&g.dc, &stops, v2(0.0, 0.0), v2(0.0, 420.0))
}
