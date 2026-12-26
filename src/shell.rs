use crate::model::RectPx;
use crate::render::{BgraImage, premultiply_bgra};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABM_GETSTATE, ABM_GETTASKBARPOS, ABS_AUTOHIDE, APPBARDATA, IShellItemImageFactory,
    SHAppBarMessage, SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SIIGBF_BIGGERSIZEOK,
    SIIGBF_ICONONLY, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Launches a target via `ShellExecuteExW` with explicit parameters (never builds a command string).
pub fn launch_target(target: &str, args: &str) {
    let verb = to_wide("open");
    let file = to_wide(target);
    let params = if args.is_empty() {
        None
    } else {
        Some(to_wide(args))
    };

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: params
            .as_ref()
            .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    unsafe {
        let _ = ShellExecuteExW(&mut sei);
    }
}

/// Loads a high-resolution icon for `path` via `IShellItemImageFactory`, returning premultiplied BGRA.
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
        Err(_) => {
            // Retry without ICONONLY (for folders / non-exe items).
            match unsafe { factory.GetImage(size, SIIGBF_BIGGERSIZEOK) } {
                Ok(b) => b,
                Err(_) => return BgraImage::fallback_icon(desired_px.max(16) as u32, seed),
            }
        }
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
            biHeight: -bm.bmHeight, // top-down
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

    // Check if alpha channel is entirely zero (legacy 24-bit style icon bitmap).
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

/// Returns true if the Windows taskbar is set to auto-hide on the bottom edge.
pub fn is_auto_hide_taskbar_bottom() -> bool {
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) } as u32;
    if (state & ABS_AUTOHIDE) == 0 {
        return false;
    }
    let ok = unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) };
    ok != 0 && abd.uEdge == ABE_BOTTOM
}

/// Primary monitor work area as `RectPx`.
pub fn primary_work_area() -> RectPx {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};

    let mut rc = RECT::default();
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut _ as *mut _),
            windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    RectPx {
        left: rc.left,
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
    }
}
