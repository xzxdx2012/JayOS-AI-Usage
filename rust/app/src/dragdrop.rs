use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{BHID_DataObject, DragQueryFileW, HDROP, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop};
use windows::core::{HSTRING, Ref, Result, implement};

pub enum DropEvent {
    Enter,
    Leave,
    Drop(Vec<PathBuf>),
}

#[implement(IDropTarget)]
struct Target {
    on: Box<dyn Fn(DropEvent) + Send + Sync>,
    accept: Box<dyn Fn() -> bool + Send + Sync>,
    files: AtomicBool,
}

const HDROP_FORMAT: FORMATETC = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };

fn has_files(data: &IDataObject) -> bool {
    unsafe { data.QueryGetData(&HDROP_FORMAT).is_ok() }
}

fn paths(data: &IDataObject) -> Vec<PathBuf> {
    unsafe {
        let Ok(mut medium) = data.GetData(&HDROP_FORMAT) else { return Vec::new() };
        let hdrop = HDROP(medium.u.hGlobal.0);
        let path = |i| {
            let mut buf = vec![0u16; DragQueryFileW(hdrop, i, None) as usize + 1];
            let got = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
            (got > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..got])))
        };
        let out = (0..DragQueryFileW(hdrop, u32::MAX, None)).filter_map(path).collect();
        ReleaseStgMedium(&mut medium);
        out
    }
}

fn show(eff: *mut DROPEFFECT, ok: bool) -> Result<()> {
    if !eff.is_null() {
        unsafe { *eff = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
    }
    Ok(())
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, eff: *mut DROPEFFECT) -> Result<()> {
        let ok = (self.accept)() && data.as_ref().is_some_and(has_files);
        self.files.store(ok, Ordering::Relaxed);
        if ok {
            (self.on)(DropEvent::Enter);
        }
        show(eff, ok)
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, eff: *mut DROPEFFECT) -> Result<()> {
        show(eff, self.files.load(Ordering::Relaxed))
    }

    fn DragLeave(&self) -> Result<()> {
        if self.files.swap(false, Ordering::Relaxed) {
            (self.on)(DropEvent::Leave);
        }
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, eff: *mut DROPEFFECT) -> Result<()> {
        let files = if (self.accept)() { data.as_ref().map(paths).unwrap_or_default() } else { Vec::new() };
        self.files.store(false, Ordering::Relaxed);
        let shown = show(eff, !files.is_empty());
        (self.on)(DropEvent::Drop(files));
        shown
    }
}

pub fn ole_init() -> bool {
    unsafe { OleInitialize(None).is_ok() }
}

pub fn register_if(hwnd: HWND, accept: impl Fn() -> bool + Send + Sync + 'static, on: impl Fn(DropEvent) + Send + Sync + 'static) -> bool {
    let target: IDropTarget = Target { on: Box::new(on), accept: Box::new(accept), files: AtomicBool::new(false) }.into();
    unsafe { RegisterDragDrop(hwnd, &target).is_ok() }
}

pub fn drag_out(hwnd: HWND, path: &Path) {
    unsafe {
        let _ = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(path), None)
            .and_then(|item| item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
            .and_then(|data| SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_LINK));
    }
}
