use crate::cache;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use windows::Win32::Foundation::{POINTL, S_OK};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    ReleaseStgMedium,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, Result, implement};

/// Coarse classification of an incoming OLE `CF_HDROP` payload, computed once in `DragEnter`
/// so both the live drop indicator and the final drop handler agree on whether dropping over
/// an icon inserts between pins or targets that icon ("Open with" / custom icon override).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DropPayloadKind {
    /// Apps, shortcuts, folders, or multi-item drops: always insert at the exact bar position.
    #[default]
    AppOrPin,
    /// A single supported image file (`.png`, `.ico`, `.tif`, `.tiff`).
    IconImage,
    /// A single non-app file that can either be opened with a hovered app or pinned between apps.
    Document,
}

pub fn classify_drop_paths(paths: &[String]) -> DropPayloadKind {
    if paths.len() != 1 {
        return DropPayloadKind::AppOrPin;
    }
    let p = Path::new(&paths[0]);
    if p.is_dir() {
        return DropPayloadKind::AppOrPin;
    }
    if cache::is_supported_icon_image(p) {
        return DropPayloadKind::IconImage;
    }
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if matches!(ext.as_deref(), Some("exe") | Some("lnk") | Some("url")) {
        DropPayloadKind::AppOrPin
    } else {
        DropPayloadKind::Document
    }
}

#[derive(Debug, Clone)]
pub enum DropEvent {
    Enter {
        target: DropTargetKind,
        x: i32,
        y: i32,
        payload: DropPayloadKind,
    },
    Over {
        target: DropTargetKind,
        x: i32,
        y: i32,
    },
    Leave {
        target: DropTargetKind,
    },
    Drop {
        target: DropTargetKind,
        x: i32,
        y: i32,
        paths: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropTargetKind {
    Pin(usize),
    GapOverlay,
    SettingsAddZone,
}

#[implement(IDropTarget)]
pub struct OleDropTarget {
    kind: DropTargetKind,
    tx: Sender<DropEvent>,
    notify_hwnd: usize,
    notify_msg: u32,
    can_drop: AtomicBool,
}

impl OleDropTarget {
    pub fn new(
        kind: DropTargetKind,
        tx: Sender<DropEvent>,
        notify_hwnd: windows::Win32::Foundation::HWND,
        notify_msg: u32,
    ) -> Self {
        Self {
            kind,
            tx,
            notify_hwnd: notify_hwnd.0 as usize,
            notify_msg,
            can_drop: AtomicBool::new(false),
        }
    }

    fn ping(&self) {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
        let hwnd = HWND(self.notify_hwnd as *mut _);
        unsafe {
            let _ = PostMessageW(Some(hwnd), self.notify_msg, WPARAM(0), LPARAM(0));
        }
    }
}

impl IDropTarget_Impl for OleDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Ref<'_, windows::Win32::System::Com::IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let ok = has_hdrop(pdataobj.as_ref());
        self.can_drop.store(ok, Ordering::Release);
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
            }
        }
        if ok {
            let paths = extract_hdrop(pdataobj.as_ref());
            let payload = classify_drop_paths(&paths);
            let _ = self.tx.send(DropEvent::Enter {
                target: self.kind,
                x: pt.x,
                y: pt.y,
                payload,
            });
            self.ping();
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let ok = self.can_drop.load(Ordering::Acquire);
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
            }
        }
        if ok {
            let _ = self.tx.send(DropEvent::Over {
                target: self.kind,
                x: pt.x,
                y: pt.y,
            });
            self.ping();
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.can_drop.store(false, Ordering::Release);
        let _ = self.tx.send(DropEvent::Leave { target: self.kind });
        self.ping();
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Ref<'_, windows::Win32::System::Com::IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.can_drop.store(false, Ordering::Release);
        let paths = extract_hdrop(pdataobj.as_ref());
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = if paths.is_empty() {
                    DROPEFFECT_NONE
                } else {
                    DROPEFFECT_COPY
                };
            }
        }
        if !paths.is_empty() {
            let _ = self.tx.send(DropEvent::Drop {
                target: self.kind,
                x: pt.x,
                y: pt.y,
                paths,
            });
            self.ping();
        } else {
            let _ = self.tx.send(DropEvent::Leave { target: self.kind });
            self.ping();
        }
        Ok(())
    }
}

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn has_hdrop(obj: Option<&windows::Win32::System::Com::IDataObject>) -> bool {
    let Some(obj) = obj else {
        return false;
    };
    let fmt = hdrop_format();
    unsafe { obj.QueryGetData(&fmt) == S_OK }
}

fn extract_hdrop(obj: Option<&windows::Win32::System::Com::IDataObject>) -> Vec<String> {
    let Some(obj) = obj else {
        return Vec::new();
    };
    let fmt = hdrop_format();
    let Ok(mut stg) = (unsafe { obj.GetData(&fmt) }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let hglobal = unsafe { stg.u.hGlobal };
    let hdrop = HDROP(hglobal.0);
    let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
    for i in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, i, None) };
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
        if copied > 0 {
            let os = OsString::from_wide(&buf[..copied as usize]);
            out.push(os.to_string_lossy().into_owned());
        }
    }
    unsafe { ReleaseStgMedium(&mut stg) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_drop_paths_distinguishes_apps_icons_and_docs() {
        assert_eq!(
            classify_drop_paths(&["C:\\Windows\\notepad.exe".into()]),
            DropPayloadKind::AppOrPin
        );
        assert_eq!(
            classify_drop_paths(&["C:\\Users\\Me\\Desktop\\App.lnk".into()]),
            DropPayloadKind::AppOrPin
        );
        assert_eq!(
            classify_drop_paths(&["a.txt".into(), "b.txt".into()]),
            DropPayloadKind::AppOrPin
        );
        assert_eq!(
            classify_drop_paths(&["C:\\Icons\\custom.png".into()]),
            DropPayloadKind::IconImage
        );
        assert_eq!(
            classify_drop_paths(&["C:\\Docs\\report.pdf".into()]),
            DropPayloadKind::Document
        );
    }
}
