use std::cell::RefCell;
use std::collections::HashMap;

use jayos_core::model::ProviderId;

use crate::ui::gfx::Gfx;
use crate::ui::path;
use super::*;

pub struct Res {
    pub(super) brush: ID2D1SolidColorBrush,
    pub round: ID2D1StrokeStyle,
    pub dash: ID2D1StrokeStyle,
    pub dots: ID2D1StrokeStyle,
    shapes: RefCell<HashMap<&'static str, ID2D1PathGeometry>>,
    images: RefCell<HashMap<Option<ProviderId>, Option<ID2D1Bitmap1>>>,
    pub panel_bg: u32,
    pub brand_img: Option<ID2D1Bitmap1>,
}

pub(super) const BRAND: &str = "M11,5 H26 V9 H22 V20 C22,24 19.5,27 15.5,27 H13 C9,27 6,24 6,20 V18 H10 V20 C10,21.8 11.2,23 13,23 H15.5 C17,23 18,21.8 18,20 V9 H11 Z";

static APP_ICO: &[u8] = include_bytes!("../../../assets/tray.ico");

pub fn ico_image(want: u32) -> Option<&'static [u8]> {
    let n = u16::from_le_bytes([APP_ICO[4], APP_ICO[5]]) as usize;
    let entry = (0..n)
        .map(|i| {
            let e = &APP_ICO[6 + 16 * i..22 + 16 * i];
            let w = if e[0] == 0 { 256 } else { e[0] as u32 };
            let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            (w, off, size)
        })
        .min_by_key(|&(w, ..)| if w >= want { (false, w) } else { (true, u32::MAX - w) });
    let (_, off, size) = entry?;
    APP_ICO.get(off..off + size)
}

fn icon_bytes(id: Option<ProviderId>) -> Option<&'static [u8]> {
    Some(match id {
        None => return ico_image(256),
        Some(ProviderId::Claude) => include_bytes!("../../../assets/claude.png"),
        Some(ProviderId::Codex) => include_bytes!("../../../assets/codex.png"),
        Some(ProviderId::Cursor) => include_bytes!("../../../assets/cursor.png"),
        Some(ProviderId::DeepSeek) => include_bytes!("../../../assets/deepseek.png"),
        Some(ProviderId::Grok) => include_bytes!("../../../assets/grok.png"),
        Some(ProviderId::Antigravity) => include_bytes!("../../../assets/antigravity.png"),
    })
}

pub fn wic() -> Result<IWICImagingFactory> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
    }
}

pub fn premultiplied(wic: &IWICImagingFactory, source: &IWICBitmapSource) -> Result<IWICFormatConverter> {
    unsafe {
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(source, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        Ok(conv)
    }
}

pub fn load_bitmap(dc: &ID2D1DeviceContext, bytes: &[u8]) -> Result<ID2D1Bitmap1> {
    unsafe {
        let wic = wic()?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let frame = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?.GetFrame(0)?;
        dc.CreateBitmapFromWicBitmap(&premultiplied(&wic, &frame)?, None)
    }
}

impl Res {
    pub fn new(g: &Gfx, panel_bg: u32) -> Result<Self> {
        let stroke = |cap, lengths: Option<&[f32]>| unsafe {
            let props = D2D1_STROKE_STYLE_PROPERTIES1 {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: cap,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: if lengths.is_some() { D2D1_DASH_STYLE_CUSTOM } else { D2D1_DASH_STYLE_SOLID },
                ..Default::default()
            };
            g.d2d_factory.CreateStrokeStyle(&props, lengths).map(ID2D1StrokeStyle::from)
        };
        Ok(Self {
            brush: unsafe { g.dc.CreateSolidColorBrush(&rgb(0xFFFFFF, 1.0), None)? },
            round: stroke(D2D1_CAP_STYLE_ROUND, None)?,
            dash: stroke(D2D1_CAP_STYLE_FLAT, Some(&[4.0, 3.0]))?,
            dots: stroke(D2D1_CAP_STYLE_ROUND, Some(&[2.0, 2.0]))?,
            shapes: Default::default(),
            images: Default::default(),
            panel_bg,
            brand_img: None,
        })
    }

    pub(super) fn shape(&self, g: &Gfx, data: &'static str) -> Option<ID2D1PathGeometry> {
        if let Some(geo) = self.shapes.borrow().get(data) {
            return Some(geo.clone());
        }
        let geo = path::geometry(&g.d2d_factory, data).ok()?;
        self.shapes.borrow_mut().insert(data, geo.clone());
        Some(geo)
    }

    pub(super) fn icon(&self, g: &Gfx, id: Option<ProviderId>) -> Option<ID2D1Bitmap1> {
        let load = || icon_bytes(id).and_then(|b| load_bitmap(&g.dc, b).ok());
        self.images.borrow_mut().entry(id).or_insert_with(load).clone()
    }
}

pub const REGULAR: i32 = 400;
pub const SEMIBOLD: i32 = 600;
pub const BOLD: i32 = 700;
