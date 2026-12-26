use crate::cache;
use crate::model::{DockEdge, PinItem, PinKind, RectPx};
use crate::render::{BgraImage, premultiply_bgra};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::Foundation::{HWND, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HGDIOBJ,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETSTATE, ABM_GETTASKBARPOS, ABS_AUTOHIDE,
    AO_NONE, APPBARDATA, ApplicationActivationManager, BHID_EnumItems, FOLDERID_AppsFolder,
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
    FileOpenDialog, IApplicationActivationManager, IEnumShellItems, IFileOpenDialog, IShellItem,
    IShellItemImageFactory, SHAppBarMessage, SHCreateItemFromParsingName, SHELLEXECUTEINFOW,
    SHGetKnownFolderItem, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SIIGBF_BIGGERSIZEOK,
    SIIGBF_ICONONLY, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SPI_GETWORKAREA, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{PCWSTR, PWSTR};

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn quote_arg_if_needed(path: &str) -> String {
    if path.contains(' ') || path.contains('\t') {
        format!("\"{}\"", path.replace('"', "\\\""))
    } else {
        path.to_string()
    }
}

/// Launches a pin using shell APIs with explicit parameters (never assembles a command string).
pub fn launch_pin(pin: &PinItem, open_with_file: Option<&str>) {
    match pin.kind {
        PinKind::Separator => {}
        PinKind::PackagedApp => {
            let aumid = if !pin.aumid.is_empty() {
                &pin.aumid
            } else {
                &pin.target
            };
            let args = open_with_file.map(quote_arg_if_needed).unwrap_or_default();
            launch_packaged_app(aumid, &args);
        }
        PinKind::Path => {
            if let Some(doc) = open_with_file {
                let param = quote_arg_if_needed(doc);
                launch_path(&pin.target, &param, &pin.work_dir);
            } else {
                launch_path(&pin.target, &pin.args, &pin.work_dir);
            }
        }
    }
}

/// Launches a local `.exe`, `.lnk`, file, or folder via `ShellExecuteExW`.
/// Preserves `.lnk` embedded arguments and working folder when `args`/`work_dir` are empty.
pub fn launch_path(target: &str, args: &str, work_dir: &str) {
    if target.is_empty() {
        return;
    }
    let verb = to_wide("open");
    let file = to_wide(target);
    let params = if args.is_empty() {
        None
    } else {
        Some(to_wide(args))
    };
    let dir = if work_dir.is_empty() {
        None
    } else {
        Some(to_wide(work_dir))
    };

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: params
            .as_ref()
            .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        let _ = ShellExecuteExW(&mut sei);
    }
}

/// Activates a Store/MSIX packaged app by its AppUserModelID.
pub fn launch_packaged_app(aumid: &str, args: &str) {
    if aumid.is_empty() {
        return;
    }
    let mgr: Result<IApplicationActivationManager, _> =
        unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) };
    let Ok(mgr) = mgr else {
        return;
    };
    let aumid_w = to_wide(aumid);
    let args_w = if args.is_empty() {
        None
    } else {
        Some(to_wide(args))
    };
    let _ = unsafe {
        mgr.ActivateApplication(
            PCWSTR(aumid_w.as_ptr()),
            args_w
                .as_ref()
                .map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())),
            AO_NONE,
        )
    };
}

/// Opens a folder (such as `%APPDATA%\PersonalDock`) in File Explorer.
pub fn open_folder(path: &Path) {
    let _ = std::fs::create_dir_all(path);
    launch_path(&path.to_string_lossy(), "", "");
}

/// Loads a pin's icon using the disposable `%LOCALAPPDATA%` cache first.
/// On cache miss, extracts via WIC (for override images) or `IShellItemImageFactory`.
pub fn load_pin_icon_cached(pin: &PinItem, desired_px: i32, seed: u32) -> BgraImage {
    let sz = desired_px.max(16) as u32;
    let source = pin.source_key();

    if let Some(cached) = cache::load_cached_icon(source, &pin.icon_override, sz) {
        return cached;
    }

    let img = if !pin.icon_override.is_empty() {
        decode_image_wic(Path::new(&pin.icon_override))
            .map(|i| i.resize_bilinear(sz, sz))
            .unwrap_or_else(|| load_shell_icon_for_pin(pin, desired_px, seed))
    } else {
        load_shell_icon_for_pin(pin, desired_px, seed)
    };

    cache::save_cached_icon(source, &pin.icon_override, sz, &img);
    img
}

fn load_shell_icon_for_pin(pin: &PinItem, desired_px: i32, seed: u32) -> BgraImage {
    let parsing_name = match pin.kind {
        PinKind::Separator => return BgraImage::new(16, 16),
        PinKind::PackagedApp => format!("shell:AppsFolder\\{}", pin.aumid),
        PinKind::Path => pin.target.clone(),
    };
    load_shell_icon(&parsing_name, desired_px, seed)
}

/// Loads a high-resolution icon via `IShellItemImageFactory`, returning premultiplied BGRA.
pub fn load_shell_icon(path: &str, desired_px: i32, seed: u32) -> BgraImage {
    let wide = to_wide(path);
    let factory: Result<IShellItemImageFactory, _> =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) };

    let Ok(factory) = factory else {
        return BgraImage::fallback_icon(desired_px.max(16) as u32, seed);
    };

    let size = SIZE {
        cx: desired_px.max(16),
        cy: desired_px.max(16),
    };
    let hbitmap = match unsafe { factory.GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK) } {
        Ok(b) => b,
        Err(_) => match unsafe { factory.GetImage(size, SIIGBF_BIGGERSIZEOK) } {
            Ok(b) => b,
            Err(_) => return BgraImage::fallback_icon(desired_px.max(16) as u32, seed),
        },
    };

    let mut bm = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(hbitmap.0),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut _),
        )
    };
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        let _ = unsafe { DeleteObject(HGDIOBJ(hbitmap.0)) };
        return BgraImage::fallback_icon(desired_px.max(16) as u32, seed);
    }

    let w = bm.bmWidth as u32;
    let h = bm.bmHeight as u32;
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bm.bmWidth,
            biHeight: -bm.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let hdc = unsafe { CreateCompatibleDC(None) };
    let scanlines = unsafe {
        GetDIBits(
            hdc,
            hbitmap,
            0,
            h,
            Some(pixels.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        )
    };
    let _ = unsafe { DeleteDC(hdc) };
    let _ = unsafe { DeleteObject(HGDIOBJ(hbitmap.0)) };

    if scanlines == 0 {
        return BgraImage::fallback_icon(desired_px.max(16) as u32, seed);
    }

    let has_alpha = pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    if !has_alpha {
        for px in pixels.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    } else {
        premultiply_bgra(&mut pixels);
    }

    BgraImage {
        width: w,
        height: h,
        pixels,
    }
}

/// Decodes a PNG, ICO, or TIF image using Windows Imaging Component (WIC) into premultiplied BGRA.
pub fn decode_image_wic(path: &Path) -> Option<BgraImage> {
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let wide = to_wide(&path.to_string_lossy());
    let decoder = unsafe {
        factory.CreateDecoderFromFilename(
            PCWSTR(wide.as_ptr()),
            None,
            windows::Win32::Foundation::GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )
    }
    .ok()?;
    let frame = unsafe { decoder.GetFrame(0) }.ok()?;
    let converter = unsafe { factory.CreateFormatConverter() }.ok()?;
    unsafe {
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .ok()?;

    let mut w = 0u32;
    let mut h = 0u32;
    unsafe { converter.GetSize(&mut w, &mut h) }.ok()?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let stride = w * 4;
    let mut pixels = vec![0u8; (stride * h) as usize];
    unsafe { converter.CopyPixels(std::ptr::null(), stride, &mut pixels) }.ok()?;
    Some(BgraImage {
        width: w,
        height: h,
        pixels,
    })
}

/// Native File Open dialog (returns selected path).
pub fn pick_file(owner: HWND, icon_filter_only: bool) -> Option<String> {
    let dlg: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.ok()?;
    unsafe {
        let opts = dlg.GetOptions().unwrap_or_default();
        let _ = dlg.SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR);
        if icon_filter_only {
            let n1 = to_wide("Icon Images (*.png;*.ico;*.tif;*.tiff)");
            let p1 = to_wide("*.png;*.ico;*.tif;*.tiff");
            let spec = [COMDLG_FILTERSPEC {
                pszName: PCWSTR(n1.as_ptr()),
                pszSpec: PCWSTR(p1.as_ptr()),
            }];
            let _ = dlg.SetFileTypes(&spec);
        } else {
            let n1 = to_wide("Apps & Shortcuts (*.exe;*.lnk)");
            let p1 = to_wide("*.exe;*.lnk");
            let n2 = to_wide("All Files (*.*)");
            let p2 = to_wide("*.*");
            let spec = [
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(n1.as_ptr()),
                    pszSpec: PCWSTR(p1.as_ptr()),
                },
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(n2.as_ptr()),
                    pszSpec: PCWSTR(p2.as_ptr()),
                },
            ];
            let _ = dlg.SetFileTypes(&spec);
        }
        dlg.Show(Some(owner)).ok()?;
        let item = dlg.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
        let s = pwstr_to_string(pwstr);
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));
        Some(s)
    }
}

/// Native Folder picker dialog.
pub fn pick_folder(owner: HWND) -> Option<String> {
    let dlg: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.ok()?;
    unsafe {
        let opts = dlg.GetOptions().unwrap_or_default();
        let _ = dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR);
        dlg.Show(Some(owner)).ok()?;
        let item = dlg.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
        let s = pwstr_to_string(pwstr);
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));
        Some(s)
    }
}

#[derive(Debug, Clone)]
pub struct InstalledApp {
    pub label: String,
    pub aumid: String,
}

/// Enumerates `shell:AppsFolder` strictly ON DEMAND when the user opens the app picker.
/// Never called at startup.
pub fn enumerate_installed_apps_on_demand() -> Vec<InstalledApp> {
    let mut apps = Vec::new();
    let Ok(folder): Result<IShellItem, _> = (unsafe {
        SHGetKnownFolderItem(
            &FOLDERID_AppsFolder,
            windows::Win32::UI::Shell::KF_FLAG_DEFAULT,
            None,
        )
    }) else {
        return apps;
    };
    let Ok(enumerator): Result<IEnumShellItems, _> =
        (unsafe { folder.BindToHandler(None, &BHID_EnumItems) })
    else {
        return apps;
    };

    let mut batch: [Option<IShellItem>; 16] = Default::default();
    loop {
        let mut fetched = 0u32;
        let hr = unsafe { enumerator.Next(&mut batch, Some(&mut fetched)) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        for slot in batch.iter_mut().take(fetched as usize) {
            if let Some(item) = slot.take() {
                let name = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }.ok();
                let parse = unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) }.ok();
                if let (Some(np), Some(pp)) = (name, parse) {
                    let label = pwstr_to_string(np);
                    let aumid = pwstr_to_string(pp);
                    unsafe {
                        windows::Win32::System::Com::CoTaskMemFree(Some(np.0 as *const _));
                        windows::Win32::System::Com::CoTaskMemFree(Some(pp.0 as *const _));
                    }
                    if !label.is_empty() && !aumid.is_empty() {
                        apps.push(InstalledApp { label, aumid });
                    }
                }
            }
        }
    }
    apps.sort_by_key(|a| a.label.to_lowercase());
    apps
}

fn pwstr_to_string(p: PWSTR) -> String {
    if p.0.is_null() {
        return String::new();
    }
    unsafe { p.to_string().unwrap_or_default() }
}

/// Returns true if a pin looks like an executable/app that can accept "Open with" drops.
pub fn pin_accepts_open_with(pin: &PinItem) -> bool {
    match pin.kind {
        PinKind::Separator => false,
        PinKind::PackagedApp => true,
        PinKind::Path => {
            let ext = Path::new(&pin.target)
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());
            matches!(ext.as_deref(), Some("exe") | Some("lnk"))
        }
    }
}

/// Returns true if the Windows taskbar is set to auto-hide on the given monitor edge.
pub fn is_auto_hide_taskbar_on_edge(edge: DockEdge) -> bool {
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) } as u32;
    if (state & ABS_AUTOHIDE) == 0 {
        return false;
    }
    let ok = unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) };
    if ok == 0 {
        return false;
    }
    let target = match edge {
        DockEdge::Bottom => ABE_BOTTOM,
        DockEdge::Top => ABE_TOP,
        DockEdge::Left => ABE_LEFT,
        DockEdge::Right => ABE_RIGHT,
    };
    abd.uEdge == target
}

/// Returns true if Windows reduced-animation preference is enabled (client area animations off).
pub fn reduced_motion_enabled() -> bool {
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && enabled == 0
}

/// Primary monitor work area as `RectPx`.
pub fn primary_work_area() -> RectPx {
    let mut rc = RECT::default();
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    RectPx {
        left: rc.left,
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
    }
}
