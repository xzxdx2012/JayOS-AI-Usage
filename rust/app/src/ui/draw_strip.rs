use std::time::Instant;

use jayos_core::model::ProviderId;

use super::*;
use crate::sessions::SessionPhase;
use crate::ui::strip::{ProviderState, Strip};

fn state(strip: &Strip, id: ProviderId) -> Option<(ProviderState, Option<(u32, f32)>)> {
    let st = strip.of(id)?;
    let busy = match st.phase {
        SessionPhase::Done => None,
        SessionPhase::Waiting => Some((0xFFD60A, strip.dx(&st.key, Instant::now()))),
        _ => Some((0x0A84FF, 0.0)),
    };
    Some((st, busy))
}

pub fn on_ring(p: &mut Painter, f: &App, id: ProviderId, cx: f32, cy: f32, d: f32) {
    let Some((st, busy)) = state(&f.strip, id) else { return };
    let (x, y) = (cx + d * 0.36, cy + d * 0.36);
    if let Some((color, dx)) = busy {
        p.ellipse(x + dx, y, 4.4, rgb(0x000000, 1.0));
        p.ellipse(x + dx, y, 3.0, rgb(color, 1.0));
    } else {
        p.ellipse(x, y, 5.0, rgb(0x000000, 1.0));
        done_tick(p, x, y);
    }
    p.hit(rect(cx - d / 2.0 - 3.0, cy - d / 2.0 - 3.0, d + 6.0, d + 6.0), HitAction::Session(st.key));
}

fn done_tick(p: &Painter, x: f32, y: f32) {
    p.ellipse(x, y, 4.0, rgb(0x30D158, 1.0));
    for side in ["M-2,0.2 L-0.6,1.6", "M-0.6,1.6 L2,-1.4"] {
        p.line_icon(side, x, y, 16.0, 0xFFFFFF, 1.3);
    }
}

pub fn tile(p: &mut Painter, strip: &Strip, id: ProviderId, (x, y, size, radius): (f32, f32, f32, f32), hit: bool) {
    p.provider_tile(id, x, y, size, radius);
    let Some((st, busy)) = state(strip, id) else { return };
    if let Some((color, dx)) = busy {
        p.stroke(rect(x - 2.8 + dx, y - 2.8, size + 5.6, size + 5.6), radius + 2.0, 0xFF00_0000 | color, 1.6);
    } else {
        done_tick(p, x + size - 1.0, y + size - 1.0);
    }
    if st.count > 1 {
        let (bx, by) = (x + size - 1.0, y + 1.0);
        p.ellipse(bx, by, 5.0, rgb(0x1C1C1E, 1.0));
        p.text(&st.count.to_string(), 9.0, SEMIBOLD, 0xFFFFFF, rect(bx - 5.0, by - 5.0, 10.0, 10.0), 2);
    }
    if hit {
        p.hit(rect(x - 3.0, y - 3.0, size + 6.0, size + 6.0), HitAction::Session(st.key));
    }
}
