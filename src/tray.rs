//! 托盘图标、右键菜单和全局快捷键。运行在自己的线程里，只用 Win32。

use crate::config::PRESETS;
use crate::engine::Shared;
use crate::rest::{RestConfig, Tick, Timer};
use crate::rest_window::{self, CHOICE_POSTPONE, CHOICE_SKIP, WM_REST_CHOICE};
use crate::shortcut::Action;
use crate::win::{self, wide};
use std::cell::{Cell, RefCell};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_ESCAPE,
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
/// 注册失败（多半被其他程序占用）的动作。
pub static HOTKEY_FAILED: Mutex<Vec<Action>> = Mutex::new(Vec::new());
/// 设置窗口正在录入快捷键：先全部注销，否则按下已注册的组合会被系统拦走。
static HOTKEYS_PAUSED: AtomicBool = AtomicBool::new(false);

/// build.rs 写入的图标编号（Win32 用“小整数指针”表示资源编号）。
const ICON_RESOURCE: usize = 1;
const WM_TRAY: u32 = WM_APP + 1;
const WM_SYNC_HOTKEYS: u32 = WM_APP + 2;
const CMD_OPEN: usize = 1;
const CMD_TOGGLE: usize = 2;
const CMD_QUIT: usize = 3;
const CMD_REST: usize = 4;
const TIMER_ICON: usize = 1;
const TIMER_REST: usize = 2;

/// 休息画面期间临时注册的 Esc 热键编号（不与动作编号 1..=9 重叠）。
const KEY_REST_ESCAPE: i32 = 100;

thread_local! {
    /// 休息计时只在托盘线程里推进和读取。
    static REST: RefCell<Option<Timer>> = const { RefCell::new(None) };
    /// 上一次推进休息计时的墙钟时间；墙钟在电脑睡眠时也在走，睡眠的空档会被算成离开。
    static LAST_TICK: Cell<Option<SystemTime>> = const { Cell::new(None) };
    static ESCAPE_REGISTERED: Cell<bool> = const { Cell::new(false) };
}

/// 距上次推进过了多少整秒（余下的零头留到下次）。
fn elapsed_seconds() -> u64 {
    let now = SystemTime::now();
    LAST_TICK.with(|last| {
        let Some(previous) = last.get() else {
            last.set(Some(now));
            return 0;
        };
        // 系统时间被往回调时从头算起。
        let Ok(gap) = now.duration_since(previous) else {
            last.set(Some(now));
            return 0;
        };
        let seconds = gap.as_secs();
        last.set(Some(previous + Duration::from_secs(seconds)));
        seconds
    })
}

/// 休息画面期间把 Esc 注册成全局热键：休息画面不一定拿得到键盘焦点。
unsafe fn sync_rest_escape(window: HWND, resting: bool) {
    ESCAPE_REGISTERED.with(|on| {
        if resting && !on.get() {
            on.set(RegisterHotKey(window, KEY_REST_ESCAPE, 0, VK_ESCAPE as u32) != 0);
        } else if !resting && on.get() {
            UnregisterHotKey(window, KEY_REST_ESCAPE);
            on.set(false);
        }
    });
}
const CMD_PRESET: usize = 100;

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

/// 录入快捷键期间暂停全部全局快捷键，录完恢复。
pub fn pause_hotkeys(paused: bool) {
    HOTKEYS_PAUSED.store(paused, Ordering::SeqCst);
    sync_hotkeys();
}

/// 改动休息计时并立即刷新画面。只在托盘线程调用。
fn with_rest(change: impl FnOnce(&mut Timer, &RestConfig)) {
    let Some(context) = CONTEXT.get() else { return };
    let config = context.shared.lock().config.rest;
    let window = TRAY_WINDOW.load(Ordering::SeqCst);
    REST.with(|rest| {
        let mut rest = rest.borrow_mut();
        let timer = rest.get_or_insert_with(|| Timer::new(&config));
        timer.sync(&config);
        change(timer, &config);
        rest_window::show(window, &timer.state, config.postpone_minutes);
        // SAFETY: 托盘窗口句柄来自本线程创建的窗口。
        unsafe {
            sync_rest_escape(window as HWND, matches!(timer.state, crate::rest::State::Resting { .. }))
        };
    });
}

fn rest_summary() -> Option<String> {
    let config = CONTEXT.get()?.shared.lock().config.rest;
    REST.with(|rest| rest.borrow().as_ref().and_then(|t| t.summary(&config)))
}

/// 休息提醒相关的快捷键和菜单项。
fn on_rest_action(action: Action) {
    match action {
        Action::RestNow => with_rest(|t, c| t.rest_now(c)),
        Action::ToggleRestTimer => with_rest(|t, _| t.toggle_pause()),
        _ => {}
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
        SetTimer(window, TIMER_ICON, 3000, None);
        SetTimer(window, TIMER_REST, 1000, None);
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
    let tip = match rest_summary() {
        Some(rest) => format!("{tip}\n{rest}"),
        None => tip,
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

/// 热键编号：动作在 `Action::ALL` 中的位置 + 1。
unsafe fn register_hotkeys(window: HWND) {
    let Some(context) = CONTEXT.get() else { return };
    for id in 1..=Action::ALL.len() {
        UnregisterHotKey(window, id as i32);
    }
    let mut failed = Vec::new();
    if !HOTKEYS_PAUSED.load(Ordering::SeqCst) {
        let shortcuts = context.shared.lock().config.shortcuts.clone();
        for (i, action) in Action::ALL.iter().enumerate() {
            let Some(s) = shortcuts.get(*action) else { continue };
            // 调亮度、色温按住可以连续调，其余动作按住只触发一次。
            let nudge = matches!(action, Action::Brighter | Action::Darker | Action::Cooler | Action::Warmer);
            let modifiers =
                [(s.ctrl, MOD_CONTROL), (s.alt, MOD_ALT), (s.shift, MOD_SHIFT), (!nudge, MOD_NOREPEAT)]
                    .iter()
                    .filter(|(on, _)| *on)
                    .fold(0, |m, (_, flag)| m | flag);
            if RegisterHotKey(window, i as i32 + 1, modifiers, s.vk() as u32) == 0 {
                failed.push(*action);
            }
        }
    }
    *HOTKEY_FAILED.lock().unwrap_or_else(|e| e.into_inner()) = failed;
}

fn on_hotkey(context: &Context, action: Action) {
    let phase = context.shared.lock().status.phase;
    match action {
        Action::Toggle => context.shared.update(|c| c.enabled = !c.enabled),
        Action::Brighter => context.shared.update(|c| c.nudge_brightness(phase, 5)),
        Action::Darker => context.shared.update(|c| c.nudge_brightness(phase, -5)),
        Action::Cooler => context.shared.update(|c| c.nudge_kelvin(phase, 500)),
        Action::Warmer => context.shared.update(|c| c.nudge_kelvin(phase, -500)),
        Action::CycleMode => context.shared.update(|c| c.mode = c.mode.next()),
        Action::Quit => quit(),
        Action::RestNow | Action::ToggleRestTimer => on_rest_action(action),
    }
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
    add(MF_STRING, CMD_REST, "立即休息");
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
        CMD_REST => on_rest_action(Action::RestNow),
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
        WM_TIMER if wparam == TIMER_REST => {
            let seconds = elapsed_seconds();
            if seconds > 0 {
                with_rest(|t, c| {
                    t.tick(
                        c,
                        Tick {
                            seconds,
                            idle_seconds: win::idle_seconds(),
                            fullscreen: win::fullscreen_busy(),
                        },
                    )
                });
            }
        }
        WM_TIMER => update_icon(window, NIM_MODIFY),
        WM_REST_CHOICE => with_rest(|t, c| match wparam {
            CHOICE_POSTPONE => t.postpone(c),
            CHOICE_SKIP => t.skip(c),
            _ => {}
        }),
        WM_SYNC_HOTKEYS => register_hotkeys(window),
        WM_HOTKEY if wparam as i32 == KEY_REST_ESCAPE => with_rest(|t, c| t.skip(c)),
        WM_HOTKEY => {
            if let Some(action) = wparam.checked_sub(1).and_then(|i| Action::ALL.get(i)) {
                on_hotkey(context, *action);
            }
        }
        m if m == TASKBAR_CREATED.load(Ordering::SeqCst) => update_icon(window, NIM_ADD),
        _ => return DefWindowProcW(window, message, wparam, lparam),
    }
    0
}
