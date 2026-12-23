//! 休息预告小窗和全屏休息画面。只用 Win32/GDI，跑在托盘线程里，设置窗口关着也能弹出。

use crate::rest::State;
use crate::win::wide;
use std::cell::RefCell;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// 投递给托盘窗口：wparam 为 `CHOICE_POSTPONE` 或 `CHOICE_SKIP`。
pub const WM_REST_CHOICE: u32 = WM_APP + 3;
pub const CHOICE_POSTPONE: usize = 1;
pub const CHOICE_SKIP: usize = 2;

/// 以下尺寸都是 96 DPI（100% 缩放）下的像素，绘制时按系统 DPI 放大。
const WARNING_SIZE: (i32, i32) = (340, 124);
/// 休息画面不透明度（0–255）。
const REST_ALPHA: u8 = 248;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
const INK: COLORREF = rgb(0x1B, 0x24, 0x33);
const WHITE: COLORREF = rgb(0xFF, 0xFF, 0xFF);
const MUTED: COLORREF = rgb(0xC3, 0xCC, 0xD8);
const AMBER: COLORREF = rgb(0xF0, 0x9A, 0x30);
const RAISED: COLORREF = rgb(0x2C, 0x37, 0x48);

struct View {
    owner: HWND,
    warning: HWND,
    rest: HWND,
    remaining: u64,
    postpone_minutes: u32,
    /// 窗口所在显示器的 DPI（进程按 DPI 感知运行，坐标是物理像素）。
    dpi: i32,
}

impl View {
    /// 把 96 DPI 下的尺寸换算成当前 DPI 下的像素。
    fn px(&self, n: i32) -> i32 {
        n * self.dpi / 96
    }
}

thread_local! {
    static VIEW: RefCell<Option<View>> = const { RefCell::new(None) };
}

/// 按计时状态显示、更新或隐藏两个窗口。只能在托盘线程调用。
/// `owner` 是托盘窗口句柄的整数值，按钮结果以 `WM_REST_CHOICE` 投递给它。
pub fn show(owner: isize, state: &State, postpone_minutes: u32) {
    VIEW.with(|view| {
        let mut view = view.borrow_mut();
        // SAFETY: 窗口都在本线程创建和使用。
        unsafe {
            if view.is_none() {
                *view = create(owner as HWND);
            }
            let Some(v) = view.as_mut() else { return };
            v.postpone_minutes = postpone_minutes;
            match *state {
                State::Warning { remaining } => {
                    v.remaining = remaining;
                    ShowWindow(v.rest, SW_HIDE);
                    if IsWindowVisible(v.warning) == 0 {
                        place_warning(v);
                        ShowWindow(v.warning, SW_SHOWNOACTIVATE);
                    }
                    InvalidateRect(v.warning, null(), 1);
                }
                State::Resting { remaining, .. } => {
                    v.remaining = remaining;
                    ShowWindow(v.warning, SW_HIDE);
                    if IsWindowVisible(v.rest) == 0 {
                        let (x, y, w, h) = virtual_screen();
                        SetWindowPos(v.rest, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
                        SetForegroundWindow(v.rest);
                    }
                    InvalidateRect(v.rest, null(), 1);
                }
                State::Off | State::Working { .. } => {
                    ShowWindow(v.warning, SW_HIDE);
                    ShowWindow(v.rest, SW_HIDE);
                }
            }
        }
    });
}

unsafe fn create(owner: HWND) -> Option<View> {
    let instance = GetModuleHandleW(null());
    let class = wide("nuanping-rest");
    let mut wc: WNDCLASSW = zeroed();
    wc.lpfnWndProc = Some(on_message);
    wc.hInstance = instance;
    wc.lpszClassName = class.as_ptr();
    wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    RegisterClassW(&wc);
    let make = |ex: u32| {
        CreateWindowExW(
            ex | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("暖屏休息").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    let warning = make(WS_EX_NOACTIVATE);
    let rest = make(WS_EX_LAYERED);
    if warning.is_null() || rest.is_null() {
        return None;
    }
    SetLayeredWindowAttributes(rest, 0, REST_ALPHA, LWA_ALPHA);
    // 休息画面以主显示器为准排版；它的窗口从 (0,0) 起，取的就是主显示器的 DPI。
    let dpi = (GetDpiForWindow(rest) as i32).max(96);
    Some(View { owner, warning, rest, remaining: 0, postpone_minutes: 0, dpi })
}

/// 工作区右下角，避开任务栏。
unsafe fn place_warning(v: &View) {
    let mut area: RECT = zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut RECT as *mut _, 0);
    let (w, h, margin) = (v.px(WARNING_SIZE.0), v.px(WARNING_SIZE.1), v.px(16));
    SetWindowPos(
        v.warning,
        HWND_TOPMOST,
        area.right - w - margin,
        area.bottom - h - margin,
        w,
        h,
        SWP_NOACTIVATE,
    );
}

unsafe fn virtual_screen() -> (i32, i32, i32, i32) {
    (
        GetSystemMetrics(SM_XVIRTUALSCREEN),
        GetSystemMetrics(SM_YVIRTUALSCREEN),
        GetSystemMetrics(SM_CXVIRTUALSCREEN),
        GetSystemMetrics(SM_CYVIRTUALSCREEN),
    )
}

/// 主显示器中心在休息窗口里的坐标（休息窗口覆盖整个虚拟桌面）。
unsafe fn primary_center() -> (i32, i32) {
    let (x, y, ..) = virtual_screen();
    (GetSystemMetrics(SM_CXSCREEN) / 2 - x, GetSystemMetrics(SM_CYSCREEN) / 2 - y)
}

fn rect(left: i32, top: i32, width: i32, height: i32) -> RECT {
    RECT { left, top, right: left + width, bottom: top + height }
}

/// 两个按钮：[推迟, 跳过]。
unsafe fn buttons(window: HWND, v: &View) -> [RECT; 2] {
    let p = |n| v.px(n);
    if window == v.rest {
        let (cx, cy) = primary_center();
        [rect(cx - p(190), cy + p(90), p(180), p(48)), rect(cx + p(10), cy + p(90), p(180), p(48))]
    } else {
        let (w, h) = WARNING_SIZE;
        [rect(p(20), p(h - 54), p(150), p(36)), rect(p(w - 20 - 120), p(h - 54), p(120), p(36))]
    }
}

unsafe fn font(height: i32, bold: bool) -> HFONT {
    CreateFontW(
        -height,
        0,
        0,
        0,
        if bold { FW_SEMIBOLD } else { FW_NORMAL } as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        0,
        wide("Microsoft YaHei UI").as_ptr(),
    )
}

unsafe fn text(dc: HDC, s: &str, area: RECT, size: i32, bold: bool, color: COLORREF) {
    let f = font(size, bold);
    let old = SelectObject(dc, f as HGDIOBJ);
    SetTextColor(dc, color);
    let mut area = area;
    let mut s: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(dc, s.as_mut_ptr(), s.len() as i32, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    SelectObject(dc, old);
    DeleteObject(f as HGDIOBJ);
}

unsafe fn button(dc: HDC, area: RECT, label: &str, fill: COLORREF, color: COLORREF, size: i32, radius: i32) {
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, fill);
    let (old_brush, old_pen) = (SelectObject(dc, brush as HGDIOBJ), SelectObject(dc, pen as HGDIOBJ));
    RoundRect(dc, area.left, area.top, area.right, area.bottom, radius, radius);
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(brush as HGDIOBJ);
    DeleteObject(pen as HGDIOBJ);
    text(dc, label, area, size, true, color);
}

unsafe fn paint(window: HWND, v: &View) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(window, &mut ps);
    let mut client: RECT = zeroed();
    GetClientRect(window, &mut client);
    let background = CreateSolidBrush(INK);
    FillRect(dc, &client, background);
    DeleteObject(background as HGDIOBJ);
    SetBkMode(dc, TRANSPARENT as i32);
    let [postpone, skip] = buttons(window, v);
    let postpone_label = format!("推迟 {} 分钟", v.postpone_minutes);
    let p = |n| v.px(n);
    if window == v.rest {
        let (cx, cy) = primary_center();
        text(dc, "看看远处，休息一下", rect(cx - p(400), cy - p(130), p(800), p(60)), p(40), true, WHITE);
        let clock = format!("{}:{:02}", v.remaining / 60, v.remaining % 60);
        text(dc, &clock, rect(cx - p(300), cy - p(60), p(600), p(110)), p(88), true, AMBER);
        button(dc, postpone, &postpone_label, RAISED, WHITE, p(18), p(10));
        button(dc, skip, "跳过（Esc）", RAISED, MUTED, p(18), p(10));
    } else {
        let w = WARNING_SIZE.0;
        text(dc, &format!("{} 秒后休息一下", v.remaining), rect(0, p(14), p(w), p(40)), p(20), true, WHITE);
        button(dc, postpone, &postpone_label, AMBER, INK, p(15), p(10));
        button(dc, skip, "跳过", RAISED, MUTED, p(15), p(10));
    }
    EndPaint(window, &ps);
}

fn hit(area: &RECT, x: i32, y: i32) -> bool {
    x >= area.left && x < area.right && y >= area.top && y < area.bottom
}

unsafe extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let handled = VIEW.with(|view| {
        let view = view.try_borrow().ok()?;
        let v = view.as_ref()?;
        match message {
            WM_PAINT => paint(window, v),
            // 预告小窗被点也不抢焦点，不打断正在打字。
            WM_MOUSEACTIVATE if window == v.warning => return Some(MA_NOACTIVATE as LRESULT),
            WM_LBUTTONUP => {
                let point =
                    POINT { x: (lparam & 0xFFFF) as i16 as i32, y: ((lparam >> 16) & 0xFFFF) as i16 as i32 };
                let [postpone, skip] = buttons(window, v);
                let choice = if hit(&postpone, point.x, point.y) {
                    CHOICE_POSTPONE
                } else if hit(&skip, point.x, point.y) {
                    CHOICE_SKIP
                } else {
                    return Some(0);
                };
                PostMessageW(v.owner, WM_REST_CHOICE, choice, 0);
            }
            WM_KEYDOWN if window == v.rest && wparam == VK_ESCAPE as usize => {
                PostMessageW(v.owner, WM_REST_CHOICE, CHOICE_SKIP, 0);
            }
            // Alt+F4 等于跳过；不能让系统销毁窗口，否则以后的休息都显示不出来。
            WM_CLOSE => {
                PostMessageW(v.owner, WM_REST_CHOICE, CHOICE_SKIP, 0);
            }
            WM_ERASEBKGND => return Some(1),
            _ => return None,
        }
        Some(0)
    });
    handled.unwrap_or_else(|| DefWindowProcW(window, message, wparam, lparam))
}
