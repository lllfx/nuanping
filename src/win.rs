//! 所有 Windows API 调用（也是全部 unsafe 代码）都在这个文件里。

use crate::color::Ramp;
use crate::controller::Backend;
use crate::schedule::Now;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::{io, thread, time::Duration};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::Graphics::Gdi::{CreateDCW, DeleteDC, EnumDisplayDevicesW, DISPLAY_DEVICEW, HDC};
use windows_sys::Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime, GetTickCount};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, ReleaseMutex, ResetEvent, SetEvent, WaitForSingleObject,
    EVENT_MODIFY_STATE,
};
use windows_sys::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::Magnification::{
    MagInitialize, MagSetFullscreenColorEffect, MagUninitialize, MAGCOLOREFFECT,
};
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowW, MessageBoxW, PeekMessageW, TranslateMessage, MB_ICONERROR, MB_OK, MSG,
    PM_REMOVE,
};

const ATTACHED_TO_DESKTOP: u32 = 0x1;
const MIRRORING_DRIVER: u32 = 0x8;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(s: &[u16]) -> String {
    let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

// ---------- 显示器 ----------

pub struct Gdi;

/// 离开作用域时自动释放的显示器 DC。
struct Dc(HDC);

impl Dc {
    fn open(display: &str) -> Option<Dc> {
        let name = wide(display);
        // SAFETY: name 以 0 结尾，且在调用期间有效；其余参数允许为空。
        let dc = unsafe { CreateDCW(name.as_ptr(), name.as_ptr(), null(), null()) };
        (!dc.is_null()).then_some(Dc(dc))
    }
}

impl Drop for Dc {
    fn drop(&mut self) {
        // SAFETY: 句柄来自 CreateDCW，且只释放一次。
        unsafe { DeleteDC(self.0) };
    }
}

impl Gdi {
    /// (设备名, 显卡描述)
    pub fn list(&self) -> Vec<(String, String)> {
        let mut found = Vec::new();
        for index in 0.. {
            // SAFETY: DISPLAY_DEVICEW 是纯数据结构，全零合法；cb 按要求填写。
            let ok = unsafe {
                let mut device: DISPLAY_DEVICEW = std::mem::zeroed();
                device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
                if EnumDisplayDevicesW(null(), index, &mut device, 0) == 0 {
                    None
                } else {
                    Some(device)
                }
            };
            let Some(device) = ok else { break };
            let flags = device.StateFlags;
            if flags & ATTACHED_TO_DESKTOP != 0 && flags & MIRRORING_DRIVER == 0 {
                found.push((from_wide(&device.DeviceName), from_wide(&device.DeviceString)));
            }
        }
        found
    }
}

impl Backend for Gdi {
    fn displays(&self) -> Vec<String> {
        self.list().into_iter().map(|(name, _)| name).collect()
    }

    fn get(&self, display: &str) -> Option<Ramp> {
        let dc = Dc::open(display)?;
        let mut ramp = Ramp([[0; 256]; 3]);
        // SAFETY: Ramp 是 repr(C) 的 3*256 个 u16，正是该 API 要求的布局。
        let ok = unsafe { GetDeviceGammaRamp(dc.0, (&mut ramp as *mut Ramp).cast()) };
        (ok != 0).then_some(ramp)
    }

    fn set(&self, display: &str, ramp: &Ramp) {
        if let Some(dc) = Dc::open(display) {
            // SAFETY: 同上，API 只读取这块内存。
            unsafe { SetDeviceGammaRamp(dc.0, (ramp as *const Ramp).cast()) };
        }
    }
}

// ---------- 全屏颜色滤镜 ----------

/// 系统全屏颜色效果。进程结束时 Windows 会自动取消它。
/// 必须在同一个线程里创建、使用和释放。
pub struct Filter {
    last: Option<[f64; 3]>,
    _same_thread: std::marker::PhantomData<*const ()>,
}

impl Filter {
    pub fn open() -> Option<Filter> {
        // SAFETY: 无参数；与 Drop 里的 MagUninitialize 配对。
        (unsafe { MagInitialize() } != 0)
            .then_some(Filter { last: None, _same_thread: std::marker::PhantomData })
    }

    pub fn apply(&mut self, gains: [f64; 3]) -> bool {
        if self.last == Some(gains) {
            return true;
        }
        let ok = set_color_effect(gains);
        self.last = ok.then_some(gains);
        ok
    }
}

/// 5x5 颜色矩阵，对角线依次是红、绿、蓝、透明度和常数项。
fn set_color_effect([r, g, b]: [f64; 3]) -> bool {
    let mut transform = [0.0f32; 25];
    for (i, v) in [r, g, b, 1.0, 1.0].into_iter().enumerate() {
        transform[i * 6] = v as f32;
    }
    let effect = MAGCOLOREFFECT { transform };
    // SAFETY: effect 在调用期间有效，API 只读取它。
    unsafe { MagSetFullscreenColorEffect(&effect) != 0 }
}

impl Drop for Filter {
    fn drop(&mut self) {
        set_color_effect([1.0; 3]);
        // SAFETY: 与 open 里的 MagInitialize 配对。
        unsafe { MagUninitialize() };
    }
}

// ---------- 提示框 ----------

pub fn error_box(text: &str) {
    // SAFETY: 两个字符串都以 0 结尾，且在调用期间有效。
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide("暖屏").as_ptr(), MB_OK | MB_ICONERROR) };
}

/// 处理完本线程剩余的窗口消息。
///
/// 界面库用“投递消息”的方式销毁窗口，而事件循环此时已经结束，
/// 不在这里处理的话，窗口会一直停在屏幕上。
pub fn finish_closing(title: &str) {
    let title = wide(title);
    for _ in 0..100 {
        // SAFETY: MSG 是纯数据，全零合法；只处理当前线程的消息。
        let gone = unsafe {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            FindWindowW(null(), title.as_ptr()).is_null()
        };
        if gone {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

// ---------- 时间 ----------

pub fn now() -> Now {
    // SAFETY: SYSTEMTIME 是纯数据，全零合法。
    let (local, utc) = unsafe {
        let mut local: SYSTEMTIME = std::mem::zeroed();
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut local);
        GetSystemTime(&mut utc);
        (local, utc)
    };
    let minutes = |t: &SYSTEMTIME| t.wHour as f64 * 60.0 + t.wMinute as f64 + t.wSecond as f64 / 60.0;
    // 时区偏移在 -12 到 +14 小时之间，四舍五入到 15 分钟。
    let diff = ((minutes(&local) - minutes(&utc)) / 15.0).round() * 15.0;
    let utc_offset_minutes = (diff + 720.0 - 1.0).rem_euclid(1440.0) - 720.0 + 1.0;
    let leap = local.wYear % 4 == 0 && (local.wYear % 100 != 0 || local.wYear % 400 == 0);
    let before = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let month = (local.wMonth as usize).clamp(1, 12);
    let day_of_year = before[month - 1] + local.wDay as u32 + (leap && month > 2) as u32;
    Now { day_of_year, minutes: minutes(&local), utc_offset_minutes }
}

// ---------- 休息提醒用到的状态 ----------

/// 距离最后一次键盘鼠标输入的秒数。
pub fn idle_seconds() -> u64 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: cbSize 已填好；失败时按“刚有输入”处理。
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return 0;
    }
    // 两个值都是开机后的毫秒数，约 49 天回绕一次，用回绕减法。
    (unsafe { GetTickCount() }.wrapping_sub(info.dwTime) / 1000) as u64
}

/// 前台是全屏游戏、视频或演示，这时不打扰。
pub fn fullscreen_busy() -> bool {
    let mut state = 0;
    // SAFETY: 只写入一个整数。
    if unsafe { SHQueryUserNotificationState(&mut state) } != 0 {
        return false;
    }
    matches!(state, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
}

// ---------- 开机启动 ----------

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "nuanping";

pub fn autostart_enabled() -> bool {
    // SAFETY: 字符串以 0 结尾；只查询是否存在，不读取内容。
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(RUN_NAME).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            null_mut(),
        ) == 0
    }
}

/// 只写当前用户的启动项，不需要管理员权限。
pub fn set_autostart(on: bool) -> bool {
    let (key, name) = (wide(RUN_KEY), wide(RUN_NAME));
    if !on {
        // SAFETY: 字符串以 0 结尾。
        return unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } == 0;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let command = wide(&format!("\"{}\" --hidden", exe.display()));
    // SAFETY: 长度按字节给出，包含结尾的 0。
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            command.as_ptr().cast(),
            (command.len() * 2) as u32,
        ) == 0
    }
}

// ---------- 单实例与退出信号 ----------

/// 图形界面版专用：再次启动时让已有的窗口显示出来。
pub struct ShowSignal(HANDLE);

// SAFETY: 事件句柄可以在任意线程使用。
unsafe impl Send for ShowSignal {}

impl ShowSignal {
    pub fn create() -> Option<ShowSignal> {
        // SAFETY: 名称以 0 结尾。
        let event = unsafe { CreateEventW(null(), 0, 0, wide(SHOW_EVENT).as_ptr()) };
        (!event.is_null()).then_some(ShowSignal(event))
    }

    /// 已有图形界面在运行时通知它，并返回 true。
    pub fn notify_existing() -> bool {
        // SAFETY: 名称以 0 结尾，句柄用完即关。
        unsafe {
            let event = OpenEventW(EVENT_MODIFY_STATE, 0, wide(SHOW_EVENT).as_ptr());
            if event.is_null() {
                return false;
            }
            SetEvent(event);
            CloseHandle(event);
            true
        }
    }

    pub fn wait(&self, timeout: Duration) -> bool {
        // SAFETY: 句柄在 self 存活期间有效。
        unsafe { WaitForSingleObject(self.0, timeout.as_millis() as u32) == WAIT_OBJECT_0 }
    }
}

const SHOW_EVENT: &str = "Local\\nuanping-show";

/// 控制台回调要用的退出事件。
static QUIT: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(null_mut());

// SAFETY: 等待和触发事件可以在任意线程进行。互斥量只由创建它的线程释放。
unsafe impl Sync for Instance {}
unsafe impl Send for Instance {}

/// 保证同一时间只有一个 nuanping 在控制屏幕。
pub struct Instance {
    mutex: HANDLE,
    quit: HANDLE,
}

pub struct Acquired {
    pub instance: Instance,
    /// 是否让一个正在运行的实例退出了。
    pub replaced: bool,
}

impl Instance {
    /// 如果已有实例在运行，通知它恢复屏幕并退出，然后接管。
    pub fn acquire() -> io::Result<Acquired> {
        // SAFETY: 名称以 0 结尾；返回的句柄由 Instance 负责关闭。
        unsafe {
            let mutex = CreateMutexW(null(), 0, wide("Local\\nuanping-instance").as_ptr());
            if mutex.is_null() {
                return Err(io::Error::last_os_error());
            }
            let quit = CreateEventW(null(), 0, 0, wide("Local\\nuanping-quit").as_ptr());
            if quit.is_null() {
                let error = io::Error::last_os_error();
                CloseHandle(mutex);
                return Err(error);
            }
            let owned = |ms| matches!(WaitForSingleObject(mutex, ms), WAIT_OBJECT_0 | WAIT_ABANDONED);
            let mut replaced = false;
            if !owned(0) {
                SetEvent(quit);
                replaced = true;
                if !owned(8000) {
                    CloseHandle(quit);
                    CloseHandle(mutex);
                    return Err(io::Error::other("已有一个 nuanping 在运行，但它没有响应"));
                }
            }
            ResetEvent(quit);
            Ok(Acquired { instance: Instance { mutex, quit }, replaced })
        }
    }

    /// 让 Ctrl+C、关闭窗口、注销和关机都走正常的恢复流程。
    pub fn handle_console_close(&self) {
        QUIT.store(self.quit, Ordering::SeqCst);
        // SAFETY: 回调是静态函数，只访问原子变量。
        unsafe { SetConsoleCtrlHandler(Some(on_console_event), 1) };
    }

    /// 等待退出信号；超时返回 false。
    pub fn wait_quit(&self, timeout: Duration) -> bool {
        // SAFETY: 句柄在 self 存活期间有效。
        unsafe { WaitForSingleObject(self.quit, timeout.as_millis() as u32) == WAIT_OBJECT_0 }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        QUIT.store(null_mut(), Ordering::SeqCst);
        // SAFETY: 句柄由 acquire 创建，只在这里关闭一次。
        unsafe {
            ReleaseMutex(self.mutex);
            CloseHandle(self.mutex);
            CloseHandle(self.quit);
        }
    }
}

unsafe extern "system" fn on_console_event(kind: u32) -> BOOL {
    let quit = QUIT.load(Ordering::SeqCst);
    if quit.is_null() {
        return 0;
    }
    SetEvent(quit);
    if kind != CTRL_C_EVENT && kind != CTRL_BREAK_EVENT {
        // 关窗口、注销、关机：本函数一返回进程就会被结束，留时间给主线程恢复屏幕。
        thread::sleep(Duration::from_secs(4));
    }
    1
}
