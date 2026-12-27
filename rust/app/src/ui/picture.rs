use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Ole::CF_DIB;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

use super::draw::{Res, wic};
use super::gfx::{Gfx, dib_header};
use super::kit::{Kit, window};
use super::textcache::Face;
use crate::clipboard;

const SCALE: f32 = 2.0;

pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

extern "system" fn quiet_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

pub fn render((w, h): (f32, f32), paint: impl FnOnce(&mut Kit)) -> Option<Picture> {
    let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW;
    let hwnd = window(w!("JayOSPicture"), Some(quiet_wndproc), ex, w!("JayOS"), WS_POPUP, (-32000, -32000, 1, 1))?;
    let out = draw_and_read(hwnd, (w * SCALE).ceil() as u32, (h * SCALE).ceil() as u32, paint);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    out
}

fn draw_and_read(hwnd: HWND, wp: u32, hp: u32, paint: impl FnOnce(&mut Kit)) -> Option<Picture> {
    let gfx = Gfx::new(hwnd, wp, hp, 96.0 * SCALE).ok()?;
    let res = Res::new(&gfx, 0).ok()?;
    gfx.draw(|| paint(&mut Kit::new(&gfx, &res, Face::Popup, 1.0, &mut Vec::new()))).ok()?;
    let (w, h, bgra) = gfx.pixels().ok()?;
    Some(Picture { w, h, bgra })
}

pub fn encode_png(p: &Picture) -> Option<Vec<u8>> {
    unsafe {
        let wic = wic().ok()?;
        let bmp = wic.CreateBitmapFromMemory(p.w, p.h, &GUID_WICPixelFormat32bppBGRA, p.w * 4, &p.bgra).ok()?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut()).ok()?;
        let frame = frame?;
        frame.Initialize(None).ok()?;
        frame.SetSize(p.w, p.h).ok()?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt).ok()?;
        frame.WriteSource(&bmp, std::ptr::null()).ok()?;
        frame.Commit().ok()?;
        enc.Commit().ok()?;
        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        let len = stat.cbSize as usize;
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut bytes = vec![0; len];
        stream.Read(bytes.as_mut_ptr().cast(), len as u32, None).ok().ok()?;
        Some(bytes)
    }
}

pub fn dib_bytes(p: &Picture) -> Vec<u8> {
    let mut out = dib_header(p.w, p.h as i32);
    for row in p.bgra.rchunks(p.w as usize * 4) {
        out.extend_from_slice(row);
    }
    out
}

pub fn copy(owner: HWND, size: (f32, f32), paint: impl FnOnce(&mut Kit)) -> bool {
    let Some(pic) = render(size, paint) else { return false };
    let Some(png) = encode_png(&pic) else { return false };
    if let Some(dir) = super::kit::snapshot_dir() {
        return std::fs::write(dir.join("picture.png"), png).is_ok();
    }
    let png_format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    clipboard::put(owner, &[(png_format, &png), (CF_DIB.0 as u32, &dib_bytes(&pic))])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dib_is_bottom_up() {
        let p = Picture { w: 2, h: 2, bgra: vec![1, 1, 1, 255, 2, 2, 2, 255, 3, 3, 3, 255, 4, 4, 4, 255] };
        let d = dib_bytes(&p);
        assert_eq!(d.len(), 40 + 16);
        assert_eq!(&d[0..4], &40u32.to_le_bytes());
        assert_eq!(&d[8..12], &2i32.to_le_bytes());
        assert_eq!(d[40], 3, "last row first");
        assert_eq!(d[48], 1);
    }
}
