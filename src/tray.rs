//! 托盘图标、右键菜单和全局快捷键。运行在自己的线程里，只用 Win32。

use crate::color::MIN_BRIGHTNESS;
use crate::config::{Config, PRESETS};
use crate::engine::Shared;
use crate::schedule::Phase;
use crate::win::wide;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, VK_END, VK_NEXT, VK_PRIOR,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const WINDOW_TITLE: &str = "暖屏";

pub enum Message {
    Open,
    Quit,
}

struct Context {
    shared: Arc<Shared>,
    sender: Sender<Message>,
}

static CONTEXT: OnceLock<Context> = OnceLock::new();
static TRAY_WINDOW: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// 设置窗口是否开着，由主线程维护。
pub static WINDOW_OPEN: AtomicBool = AtomicBool::new(false);
/// 快捷键被其他程序占用。
pub static HOTKEY_CONFLICT: AtomicBool = AtomicBool::new(false);

/// build.rs 写入的图标编号（Win32 用“小整数指针”表示资源编号）。
const ICON_RESOURCE: usize = 1;
const WM_TRAY: u32 = WM_APP + 1;
const WM_SYNC_HOTKEYS: u32 = WM_APP + 2;
const CMD_OPEN: usize = 1;
const CMD_TOGGLE: usize = 2;
const CMD_QUIT: usize = 3;
const CMD_PRESET: usize = 100;
const KEY_TOGGLE: i32 = 1;
const KEY_BRIGHTER: i32 = 2;
const KEY_DARKER: i32 = 3;

pub fn spawn(shared: Arc<Shared>, sender: Sender<Message>) {
    let _ = CONTEXT.set(Context { shared, sender });
    std::thread::spawn(run);
}

/// 打开窗口；已经开着就带到最前面。
pub fn open_window() {
    if WINDOW_OPEN.load(Ordering::SeqCst) {
        // SAFETY: 标题以 0 结尾；找不到窗口时不做任何事。
        unsafe {
            let window = FindWindowW(null(), wide(WINDOW_TITLE).as_ptr());
            if !window.is_null() {
                ShowWindow(window, SW_RESTORE);
                SetForegroundWindow(window);
            }
        }
    } else if let Some(context) = CONTEXT.get() {
        let _ = context.sender.send(Message::Open);
    }
}

pub fn quit() {
    if let Some(context) = CONTEXT.get() {
        let _ = context.sender.send(Message::Quit);
    }
    // SAFETY: 同上。
    unsafe {
        if WINDOW_OPEN.load(Ordering::SeqCst) {
            let window = FindWindowW(null(), wide(WINDOW_TITLE).as_ptr());
            if !window.is_null() {
                PostMessageW(window, WM_CLOSE, 0, 0);
            }
        }
    }
}

/// 退出前移除图标，避免托盘里留下“幽灵图标”。
pub fn remove_icon() {
    let window = TRAY_WINDOW.load(Ordering::SeqCst) as HWND;
    if !window.is_null() {
        // SAFETY: 只用到窗口句柄和图标编号。
        unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(window)) };
    }
}

pub fn sync_hotkeys() {
    let window = TRAY_WINDOW.load(Ordering::SeqCst) as HWND;
    if !window.is_null() {
        // SAFETY: 向自己的窗口投递消息。
        unsafe { PostMessageW(window, WM_SYNC_HOTKEYS, 0, 0) };
    }
}

fn run() {
    // SAFETY: 标准的窗口创建和消息循环；所有字符串在调用期间有效。
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = wide("nuanping-tray");
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(on_message);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::SeqCst);
        // 不用 message-only 窗口：它收不到资源管理器重启的广播。
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return;
        }
        TRAY_WINDOW.store(window as isize, Ordering::SeqCst);
        update_icon(window, NIM_ADD);
        register_hotkeys(window);
        SetTimer(window, 1, 3000, None);
        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = zeroed();
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data
}

unsafe fn update_icon(window: HWND, action: u32) {
    let Some(context) = CONTEXT.get() else { return };
    let tip = {
        let state = context.shared.lock();
        if state.config.enabled {
            let s = state.status.setting;
            format!("暖屏  {}K / {}%", s.kelvin, s.brightness)
        } else {
            "暖屏  已暂停".to_string()
        }
    };
    let mut data = icon_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    data.hIcon = LoadImageW(
        GetModuleHandleW(null()),
        ICON_RESOURCE as *const u16,
        IMAGE_ICON,
        GetSystemMetrics(SM_CXSMICON),
        GetSystemMetrics(SM_CYSMICON),
        LR_SHARED,
    );
    let tip = wide(&tip);
    data.szTip[..tip.len()].copy_from_slice(&tip);
    Shell_NotifyIconW(action, &data);
}

unsafe fn register_hotkeys(window: HWND) {
    let Some(context) = CONTEXT.get() else { return };
    let keys = [(KEY_TOGGLE, VK_END), (KEY_BRIGHTER, VK_PRIOR), (KEY_DARKER, VK_NEXT)];
    for (id, _) in keys {
        UnregisterHotKey(window, id);
    }
    let mut conflict = false;
    if context.shared.lock().config.hotkeys {
        for (id, key) in keys {
            conflict |= RegisterHotKey(window, id, MOD_CONTROL | MOD_ALT, key as u32) == 0;
        }
    }
    HOTKEY_CONFLICT.store(conflict, Ordering::SeqCst);
}

fn change_brightness(config: &mut Config, phase: Phase, delta: i32) {
    let setting = match phase {
        Phase::Day => &mut config.day,
        Phase::Night => &mut config.night,
        Phase::Sleep => &mut config.sleep,
    };
    setting.brightness = (setting.brightness as i32 + delta).clamp(MIN_BRIGHTNESS as i32, 100) as u32;
}

unsafe fn show_menu(window: HWND, context: &Context) {
    let (enabled, preset) = {
        let state = context.shared.lock();
        (state.config.enabled, state.config.preset())
    };
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let add = |flags, id, text: &str| AppendMenuW(menu, flags, id, wide(text).as_ptr());
    add(MF_STRING, CMD_OPEN, "打开设置");
    add(MF_STRING, CMD_TOGGLE, if enabled { "暂停" } else { "恢复" });
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    for (i, p) in PRESETS.iter().enumerate() {
        let check = if preset == Some(i) { MF_CHECKED } else { 0 };
        add(MF_STRING | check, CMD_PRESET + i, p.name);
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    add(MF_STRING, CMD_QUIT, "退出并恢复屏幕");
    SetMenuDefaultItem(menu, CMD_OPEN as u32, 0);

    let mut at: POINT = zeroed();
    GetCursorPos(&mut at);
    // 不先置前的话，点菜单外面时菜单不会消失。
    SetForegroundWindow(window);
    let chosen =
        TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, 0, window, null())
            as usize;
    DestroyMenu(menu);
    match chosen {
        CMD_OPEN => open_window(),
        CMD_TOGGLE => context.shared.update(|c| c.enabled = !c.enabled),
        CMD_QUIT => quit(),
        n if n >= CMD_PRESET && n < CMD_PRESET + PRESETS.len() => {
            let p = &PRESETS[n - CMD_PRESET];
            context.shared.update(|c| {
                (c.day, c.night, c.enabled) = (p.day, p.night, true);
            });
        }
        _ => {}
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(context) = CONTEXT.get() else {
        return DefWindowProcW(window, message, wparam, lparam);
    };
    match message {
        WM_TRAY => match lparam as u32 {
            WM_LBUTTONUP => open_window(),
            WM_RBUTTONUP => show_menu(window, context),
            _ => {}
        },
        WM_TIMER => update_icon(window, NIM_MODIFY),
        WM_SYNC_HOTKEYS => register_hotkeys(window),
        WM_HOTKEY => {
            let phase = context.shared.lock().status.phase;
            context.shared.update(|c| match wparam as i32 {
                KEY_TOGGLE => c.enabled = !c.enabled,
                KEY_BRIGHTER => change_brightness(c, phase, 5),
                _ => change_brightness(c, phase, -5),
            });
        }
        m if m == TASKBAR_CREATED.load(Ordering::SeqCst) => update_icon(window, NIM_ADD),
        _ => return DefWindowProcW(window, message, wparam, lparam),
    }
    0
}
