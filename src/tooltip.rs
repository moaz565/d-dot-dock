use crate::model::{DockEdge, RectPx};
use crate::shell::to_wide;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DEFAULT_GUI_FONT, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
    DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetStockObject, GetTextExtentPoint32W,
    HGDIOBJ, PAINTSTRUCT, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, HWND_TOPMOST,
    RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

const TIP_CLASS: &str = "PersonalDock.Tooltip";

pub struct TooltipWindow {
    hwnd: HWND,
    text: String,
    visible: bool,
}

impl TooltipWindow {
    pub fn new(hinstance: HINSTANCE) -> Option<Box<Self>> {
        let class_name = to_wide(TIP_CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tip_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let atom = unsafe { RegisterClassW(&wc) };
        if atom == 0
            && unsafe { windows::Win32::Foundation::GetLastError() }
                != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS
        {
            return None;
        }

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
                PCWSTR(class_name.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .ok()?;

        let mut tip = Box::new(Self {
            hwnd,
            text: String::new(),
            visible: false,
        });
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                (&mut *tip as *mut TooltipWindow) as isize,
            );
        }
        Some(tip)
    }

    #[allow(dead_code)]
    pub fn show_for(&mut self, label: &str, icon_rect: RectPx, edge: DockEdge, work: RectPx) {
        if label.is_empty() {
            self.hide();
            return;
        }
        self.text = label.to_string();

        let hdc = unsafe { GetDC(Some(self.hwnd)) };
        let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
        let old = unsafe { SelectObject(hdc, font) };
        let wide = to_wide(label);
        let mut sz = SIZE::default();
        unsafe {
            let _ = GetTextExtentPoint32W(hdc, &wide[..wide.len().saturating_sub(1)], &mut sz);
            let _ = SelectObject(hdc, old);
            let _ = ReleaseDC(Some(self.hwnd), hdc);
        }

        let w = (sz.cx + 18).max(40);
        let h = (sz.cy + 10).max(24);
        let gap = 10;

        let (x, y) = match edge {
            DockEdge::Bottom => (
                icon_rect.left + icon_rect.width() / 2 - w / 2,
                icon_rect.top - h - gap,
            ),
            DockEdge::Top => (
                icon_rect.left + icon_rect.width() / 2 - w / 2,
                icon_rect.bottom + gap,
            ),
            DockEdge::Left => (
                icon_rect.right + gap,
                icon_rect.top + icon_rect.height() / 2 - h / 2,
            ),
            DockEdge::Right => (
                icon_rect.left - w - gap,
                icon_rect.top + icon_rect.height() / 2 - h / 2,
            ),
        };

        let cx = x.clamp(work.left + 4, (work.right - w - 4).max(work.left));
        let cy = y.clamp(work.top + 4, (work.bottom - h - 4).max(work.top));

        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), cx, cy, w, h, SWP_NOACTIVATE);
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.hwnd), None, true);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.visible = true;
    }

    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    pub fn cleanup(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
}

impl Drop for TooltipWindow {
    fn drop(&mut self) {
        self.cleanup();
    }
}

unsafe extern "system" fn tip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const TooltipWindow;
        let mut ps = PAINTSTRUCT::default();
        let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
        let bg = unsafe { CreateSolidBrush(COLORREF(0x00242424)) };
        unsafe {
            let _ = FillRect(hdc, &ps.rcPaint, bg);
            let _ = DeleteObject(HGDIOBJ(bg.0));
        }
        if !ptr.is_null() {
            let tip = unsafe { &*ptr };
            let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
            let old = unsafe { SelectObject(hdc, font) };
            unsafe {
                let _ = SetBkMode(hdc, TRANSPARENT);
                let _ = SetTextColor(hdc, COLORREF(0x00FFFFFF));
                let mut wide = to_wide(&tip.text);
                wide.pop();
                let mut rc: RECT = ps.rcPaint;
                let _ = DrawTextW(
                    hdc,
                    &mut wide,
                    &mut rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                let _ = SelectObject(hdc, old);
            }
        }
        unsafe {
            let _ = EndPaint(hwnd, &ps);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
