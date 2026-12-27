use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::*;

pub struct Gfx {
    pub d3d: ID3D11Device,
    pub d2d_factory: ID2D1Factory1,
    pub dc: ID2D1DeviceContext,
    pub dwrite: IDWriteFactory,
    swap: IDXGISwapChain1,
    pub dcomp: IDCompositionDevice,
    target: Option<IDCompositionTarget>,
    pub visual: IDCompositionVisual,
}

const FEW_THREADS: D3D11_CREATE_DEVICE_FLAG = D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;

impl Gfx {
    pub fn new(hwnd: HWND, width_px: u32, height_px: u32, dpi: f32) -> Result<Self> {
        unsafe {
            let mut d3d: Option<ID3D11Device> = None;
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
            let mut create = |driver| {
                D3D11CreateDevice(
                    None,
                    driver,
                    Default::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | FEW_THREADS,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d),
                    None,
                    None,
                )
            };
            create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
            let d3d = d3d.ok_or_else(|| Error::from(windows::Win32::Foundation::E_FAIL))?;
            let dxgi_device: IDXGIDevice = d3d.cast()?;

            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let dc = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetDpi(dpi, dpi);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width_px,
                Height: height_px,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = dxgi_factory.CreateSwapChainForComposition(&d3d, &desc, None)?;

            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = dcomp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;

            let gfx = Self {
                d3d,
                d2d_factory,
                dc,
                dwrite,
                swap,
                dcomp,
                target: Some(target),
                visual,
            };
            gfx.bind_target(dpi)?;
            Ok(gfx)
        }
    }

    fn bind_target(&self, dpi: f32) -> Result<()> {
        unsafe {
            let surface: IDXGISurface = self.swap.GetBuffer(0)?;
            let props = bitmap_props(dpi, D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW);
            let bmp = self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.dc.SetTarget(&bmp);
        }
        Ok(())
    }

    pub fn resize(&self, width_px: u32, height_px: u32, dpi: f32) -> Result<()> {
        unsafe {
            self.dc.SetTarget(None);
            self.swap.ResizeBuffers(2, width_px, height_px, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            self.dc.SetDpi(dpi, dpi);
        }
        self.bind_target(dpi)
    }

    pub fn lost(&self) -> bool {
        unsafe { self.d3d.GetDeviceRemovedReason() }.is_err()
    }

    pub fn rebuild(&mut self, hwnd: HWND, width_px: u32, height_px: u32, dpi: f32) -> Result<()> {
        unsafe {
            self.dc.SetTarget(None);
            self.target = None;
            let _ = self.dcomp.Commit();
        }
        *self = Self::new(hwnd, width_px, height_px, dpi)?;
        Ok(())
    }

    pub fn draw(&self, paint: impl FnOnce()) -> Result<()> {
        unsafe {
            self.dc.BeginDraw();
            self.dc.Clear(Some(&D2D1_COLOR_F::default()));
            self.dc.SetTransform(&windows_numerics::Matrix3x2::identity());
            paint();
            self.dc.EndDraw(None, None)
        }
    }

    pub fn bitmap(&self, w: u32, h: u32, bgra: &[u8]) -> Result<ID2D1Bitmap1> {
        let props = bitmap_props(96.0, D2D1_BITMAP_OPTIONS_NONE);
        unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(bgra.as_ptr() as *const _), w * 4, &props) }
    }

    pub fn set_offset(&self, ox_px: f32, oy_px: f32) -> Result<()> {
        unsafe {
            self.visual.SetOffsetX2(-ox_px)?;
            self.visual.SetOffsetY2(-oy_px)?;
        }
        Ok(())
    }

    pub fn present(&self) -> Result<()> {
        unsafe {
            self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
            self.dcomp.Commit()?;
        }
        Ok(())
    }

    pub fn pixels(&self) -> Result<(u32, u32, Vec<u8>)> {
        unsafe {
            let back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            back.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            let mut staging = None;
            self.d3d.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = staging.ok_or_else(|| Error::from(windows::Win32::Foundation::E_FAIL))?;
            let ctx = self.d3d.GetImmediateContext()?;
            ctx.CopyResource(&staging, &back);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let (w, h) = (desc.Width as usize, desc.Height as usize);
            let mut bgra = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                bgra.extend_from_slice(std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize), w * 4));
            }
            ctx.Unmap(&staging, 0);
            Ok((desc.Width, desc.Height, bgra))
        }
    }

    pub fn save_bmp(&self, path: &std::path::Path) -> Result<()> {
        let (w, h, bgra) = self.pixels()?;
        let out = [b"BM".to_vec(), [54 + bgra.len() as u32, 0, 54].map(u32::to_le_bytes).concat(), dib_header(w, -(h as i32)), bgra].concat();
        std::fs::write(path, out).map_err(|_| Error::from(windows::Win32::Foundation::E_FAIL))
    }

    pub fn rest(&self) {
        if let Ok(dev) = unsafe { self.dc.GetDevice() } {
            unsafe { dev.ClearResources(0) };
        }
        self.trim();
    }

    pub fn trim(&self) {
        if let Ok(dxgi) = self.d3d.cast::<IDXGIDevice3>() {
            unsafe { dxgi.Trim() };
        }
    }
}

pub fn dib_header(w: u32, h: i32) -> Vec<u8> {
    [40, w, h as u32, 1 | 32 << 16, 0, w * h.unsigned_abs() * 4, 0, 0, 0, 0].map(u32::to_le_bytes).concat()
}

fn bitmap_props(dpi: f32, options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: dpi,
        dpiY: dpi,
        bitmapOptions: options,
        ..Default::default()
    }
}
