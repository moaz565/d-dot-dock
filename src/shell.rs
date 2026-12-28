use crate::cache;
use crate::model::{DockEdge, PinItem, PinKind, RectPx};
use crate::render::{BgraImage, premultiply_bgra};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HGDIOBJ,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance, IPersistFile,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETSTATE, ABM_GETTASKBARPOS, ABS_AUTOHIDE,
    AO_NONE, APPBARDATA, ApplicationActivationManager, BHID_EnumItems, CSIDL_DESKTOP,
    FOLDERID_AppsFolder, FOLDERID_Desktop, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
    FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog,
    IApplicationActivationManager, IEnumShellItems, IFileOpenDialog, IFolderView, IShellBrowser,
    IShellItem, IShellItemImageFactory, IShellLinkW, IShellWindows, SHAppBarMessage,
    SHChangeNotify, SHCNE_CREATE, SHCNE_DELETE, SHCNF_PATHW, SHCreateItemFromParsingName,
    SHELLEXECUTEINFOW, SHGetKnownFolderItem, SHGetKnownFolderPath, SHParseDisplayName,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    SVSI_POSITIONITEM, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellExecuteExW, ShellLink, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SPI_GETWORKAREA, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{Interface, PCWSTR, PWSTR};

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

/// Resolves the user's Desktop folder (handles OneDrive-redirected Desktop paths).
fn desktop_dir() -> Option<PathBuf> {
    let pw = unsafe {
        SHGetKnownFolderPath(
            &FOLDERID_Desktop,
            windows::Win32::UI::Shell::KF_FLAG_DEFAULT,
            None,
        )
    }
    .ok()?;
    let s = pwstr_to_string(pw);
    unsafe {
        windows::Win32::System::Com::CoTaskMemFree(Some(pw.0 as *const _));
    }
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        "Shortcut".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unique_shortcut_path(dir: &Path, label: &str, ext: &str) -> PathBuf {
    let base = sanitize_filename(label);
    let candidate = dir.join(format!("{base}.{ext}"));
    if !candidate.exists() {
        return candidate;
    }
    for n in 2..=999 {
        let next = dir.join(format!("{base} ({n}).{ext}"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{base}-{}.{ext}", std::process::id()))
}

fn notify_shell_change(event: windows::Win32::UI::Shell::SHCNE_ID, path: &Path) {
    let wide = to_wide(&path.to_string_lossy());
    unsafe {
        SHChangeNotify(event, SHCNF_PATHW, Some(wide.as_ptr() as *const _), None);
    }
}

/// If `raw_path` is a `.lnk` or `.url` shortcut living directly on the user's Desktop,
/// moves it into `%APPDATA%\PersonalDock\shortcuts\` and notifies Explorer to remove the
/// Desktop icon immediately so the app lives only in the dock.
/// Real executables, folders, and documents are never moved or deleted.
pub fn adopt_desktop_shortcut(raw_path: &str) -> String {
    let src = Path::new(raw_path);
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let Some(ext) = ext.filter(|e| e == "lnk" || e == "url") else {
        return raw_path.to_string();
    };
    let Some(desktop) = desktop_dir() else {
        return raw_path.to_string();
    };
    let Some(parent) = src.parent() else {
        return raw_path.to_string();
    };
    if !parent
        .to_string_lossy()
        .eq_ignore_ascii_case(&desktop.to_string_lossy())
    {
        return raw_path.to_string();
    }

    let store = crate::config::shortcuts_store_dir();
    if std::fs::create_dir_all(&store).is_err() {
        return raw_path.to_string();
    }
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Shortcut");
    let dest = unique_shortcut_path(&store, stem, &ext);

    let moved = std::fs::rename(src, &dest).is_ok()
        || (std::fs::copy(src, &dest).is_ok() && std::fs::remove_file(src).is_ok());
    if moved {
        notify_shell_change(SHCNE_DELETE, src);
        dest.to_string_lossy().into_owned()
    } else {
        raw_path.to_string()
    }
}

/// Creates a `.lnk` (or copies an existing `.lnk`/`.url`) shortcut on the user's Desktop
/// when a pin is dragged out of the dock, and notifies Explorer immediately so it appears
/// without requiring a manual Refresh.
pub fn create_desktop_shortcut(pin: &PinItem) -> Option<PathBuf> {
    if pin.is_separator() {
        return None;
    }
    let desktop = desktop_dir()?;

    if pin.kind == PinKind::Path {
        let src = Path::new(&pin.target);
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        if let Some(ref ext) = ext
            && (ext == "lnk" || ext == "url")
            && src.exists()
        {
            let dest = unique_shortcut_path(&desktop, &pin.label, ext);
            if std::fs::copy(src, &dest).is_ok() {
                notify_shell_change(SHCNE_CREATE, &dest);
                return Some(dest);
            }
        }
    }

    let dest = unique_shortcut_path(&desktop, &pin.label, "lnk");
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    unsafe {
        match pin.kind {
            PinKind::Path => {
                let _ = link.SetPath(PCWSTR(to_wide(&pin.target).as_ptr()));
                if !pin.args.is_empty() {
                    let _ = link.SetArguments(PCWSTR(to_wide(&pin.args).as_ptr()));
                }
                if !pin.work_dir.is_empty() {
                    let _ = link.SetWorkingDirectory(PCWSTR(to_wide(&pin.work_dir).as_ptr()));
                }
                if !pin.icon_override.is_empty() {
                    let _ = link.SetIconLocation(PCWSTR(to_wide(&pin.icon_override).as_ptr()), 0);
                }
            }
            PinKind::PackagedApp => {
                let _ = link.SetPath(PCWSTR(to_wide("explorer.exe").as_ptr()));
                let arg = format!("shell:AppsFolder\\{}", pin.aumid);
                let _ = link.SetArguments(PCWSTR(to_wide(&arg).as_ptr()));
            }
            PinKind::Separator => return None,
        }
        let persist: IPersistFile = link.cast().ok()?;
        persist
            .Save(PCWSTR(to_wide(&dest.to_string_lossy()).as_ptr()), true)
            .ok()?;
    }
    notify_shell_change(SHCNE_CREATE, &dest);
    Some(dest)
}

/// Attempts to place the newly created Desktop shortcut at `(screen_x, screen_y)` using
/// the documented `IShellWindows` -> `IShellBrowser` -> `IFolderView::SelectAndPositionItems`
/// COM path (no cross-process memory injection). Fails silently if Auto-Arrange is enabled.
/// Returns `true` if `SelectAndPositionItems` succeeded.
pub fn position_desktop_icon(shortcut_path: &Path, screen_x: i32, screen_y: i32) -> bool {
    use windows::Win32::System::Com::IServiceProvider;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::SID_STopLevelBrowser;

    let Ok(shell_windows): Result<IShellWindows, _> =
        (unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER) })
    else {
        return false;
    };

    let loc = VARIANT::from(CSIDL_DESKTOP as i32);
    let empty = VARIANT::default();
    let mut hwnd_out: i32 = 0;
    let Ok(disp) = (unsafe {
        shell_windows.FindWindowSW(
            &loc,
            &empty,
            SWC_DESKTOP,
            &mut hwnd_out,
            SWFO_NEEDDISPATCH,
        )
    }) else {
        return false;
    };
    let Ok(sp): Result<IServiceProvider, _> = disp.cast() else {
        return false;
    };
    let Ok(browser): Result<IShellBrowser, _> = (unsafe { sp.QueryService(&SID_STopLevelBrowser) })
    else {
        return false;
    };
    let Ok(view) = (unsafe { browser.QueryActiveShellView() }) else {
        return false;
    };
    let Ok(fv): Result<IFolderView, _> = view.cast() else {
        return false;
    };

    let mut full_pidl = std::ptr::null_mut();
    let wide = to_wide(&shortcut_path.to_string_lossy());
    if unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut full_pidl, 0, None) }.is_err()
        || full_pidl.is_null()
    {
        return false;
    }

    // Grab the child PIDL (last item ID) expected by `IFolderView::SelectAndPositionItems`.
    let child_pidl = last_pidl_item(full_pidl);
    let pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    let items = [child_pidl];
    let ok = unsafe {
        fv.SelectAndPositionItems(
            items.len() as u32,
            items.as_ptr(),
            Some(&pt),
            SVSI_POSITIONITEM.0 as u32,
        )
    }
    .is_ok();
    unsafe {
        windows::Win32::System::Com::CoTaskMemFree(Some(full_pidl as *const _));
    }
    ok
}

fn last_pidl_item(
    mut pidl: *const windows::Win32::UI::Shell::Common::ITEMIDLIST,
) -> *const windows::Win32::UI::Shell::Common::ITEMIDLIST {
    let mut last = pidl;
    unsafe {
        while !pidl.is_null() && (*pidl).mkid.cb != 0 {
            last = pidl;
            pidl = (pidl as *const u8).add((*pidl).mkid.cb as usize)
                as *const windows::Win32::UI::Shell::Common::ITEMIDLIST;
        }
    }
    last
}
