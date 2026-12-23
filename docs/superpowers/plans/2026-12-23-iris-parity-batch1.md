# 暖屏 Iris 对齐第一批 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 给暖屏加上可自定义快捷键、白天/夜晚/睡眠分段过渡、带预告的全屏休息提醒。

**Architecture:** 纯逻辑放在跨平台模块（`schedule.rs`、新的 `shortcut.rs`、新的 `rest.rs`），在 Linux 上用 `cargo test --lib` 测试；
Windows 部分（`tray.rs` 注册快捷键和驱动休息计时、新的 `rest_window.rs` 用 Win32/GDI 画预告和休息画面、`ui.rs` 设置界面）
只做交叉编译检查，并在 Windows 测试机上手动验证。

**Tech Stack:** Rust 2021，egui/eframe 0.32，windows-sys 0.61，serde_json。

**Spec:** `docs/superpowers/specs/2026-12-23-iris-parity-batch1-design.md`

## Global Constraints

- 单个 exe，不联网，不需要安装，不需要管理员权限。
- 设置存 `%LOCALAPPDATA%\nuanping\config.json`；读取时忽略未知字段、缺字段用默认值（`#[serde(default)]`），不写迁移代码。
- 测试只覆盖纯逻辑，不碰真实屏幕。
- 验证命令：`cargo test --lib`（Linux）；`cargo build --release --locked --target x86_64-pc-windows-gnu`；
  `cargo clippy --target x86_64-pc-windows-gnu --all-targets` 不得新增警告（现有 1 条在 `config.rs` 测试里）。
- 界面文字用中文，和现有 `ui.rs` 风格一致。

## Review Focus

1. 老 `config.json`（带 `hotkeys: true`、`transition_minutes`，没有新字段）必须照常读出，其余设置不丢 → Task 2 的 `old_config_keeps_settings`。
2. 录入快捷键时，按下的组合键已被本程序注册 → 录入期间先注销全部快捷键（Task 3 手动验证项）。
3. 休息画面期间用户按 Esc 或点跳过后，屏幕颜色仍按暖屏设定、不残留遮罩 → Task 5 手动验证项。
4. 电脑睡眠/锁屏很久后回来，一次推进的秒数很大 → `rest::Timer::tick` 用 idle 判断清零，不能直接跳进休息（Task 4 的 `long_gap_counts_as_rest`）。
5. 快捷键把色温推到滑块范围外，设置窗口打开时被悄悄改回 → 夹在滑块范围（Task 2 的 `kelvin_nudge_stays_in_slider_range`）。

---

### Task 1: 分段过渡

**Files:**
- Modify: `src/config.rs`（字段）、`src/schedule.rs`（逻辑和测试）、`src/ui.rs`（三个滑块）

**Interfaces:**
- Produces: `Config { day_transition: u32, night_transition: u32, sleep_transition: u32, .. }`（分钟，默认 40，`sanitized` 夹到 1..=180）；删除 `transition_minutes`。

- [ ] **Step 1: 写失败测试**（`schedule.rs` tests）

```rust
#[test]
fn each_boundary_uses_its_own_transition() {
    let c = Config { day_transition: 20, night_transition: 120, ..Config::default() };
    // 白天开始 7:00，过渡 20 分钟：6:50 之前全是夜晚，7:10 之后全是白天。
    assert_eq!(target(&c, at(6.0 * 60.0 + 49.0)).0, c.night);
    assert_eq!(target(&c, at(7.0 * 60.0 + 11.0)).0, c.day);
    // 夜晚开始 19:00，过渡 120 分钟：18:00 时刚开始变，20:00 才完全是夜晚。
    assert_eq!(target(&c, at(17.0 * 60.0 + 59.0)).0, c.day);
    assert_ne!(target(&c, at(19.0 * 60.0 + 30.0)).0, c.night);
    assert_eq!(target(&c, at(20.0 * 60.0 + 1.0)).0, c.night);
}

#[test]
fn sleep_transition_applies_at_bedtime_and_wake() {
    let c = Config { sleep_enabled: true, sleep_transition: 10, ..Config::default() };
    // 入睡 23:00、起床 6:30，各自前后 5 分钟过渡。
    assert_eq!(target(&c, at(23.0 * 60.0 + 6.0)).0, c.sleep);
    assert_eq!(target(&c, at(6.0 * 60.0 + 24.0)).0, c.sleep);
    assert_eq!(target(&c, at(6.0 * 60.0 + 36.0)).1, Phase::Night);
}
```

并把 `no_sudden_jumps_all_day` 的配置改成 `day_transition: 20, night_transition: 120, sleep_transition: 60, sleep_enabled: true`。

- [ ] **Step 2: 运行，确认失败**：`cargo test --lib schedule` → 编译失败（字段不存在）。
- [ ] **Step 3: 实现**：`inside(t, start, end, start_transition, end_transition)`——以 `x < length` 区分时，离起点近用起点过渡、离终点近用终点过渡；
  `target` 白天区间传 `(day_transition, night_transition)`，睡眠区间传 `(sleep_transition, sleep_transition)`。
  `ui.rs` 原「过渡」滑块（`advanced` 里 `slider(ui, "过渡", ...)`）换成「白天过渡」「夜晚过渡」，睡眠开启时在睡眠区块加「睡眠过渡」，都是 `5..=120`、步进 5。
- [ ] **Step 4: 运行**：`cargo test --lib` 全过；Windows 交叉编译通过。
- [ ] **Step 5: 提交**：`git commit -m "Set day, night and sleep transitions separately"`

### Task 2: 快捷键模型（纯逻辑）

**Files:**
- Create: `src/shortcut.rs`（并在 `lib.rs` 里 `pub mod shortcut;`，不加 cfg）
- Modify: `src/config.rs`

**Interfaces:**
- Produces:
  - `pub enum Action { Toggle, Brighter, Darker, Warmer, Cooler, CycleMode, RestNow, ToggleRestTimer, Quit }`，`Action::ALL: [Action; 9]`，`Action::label(self) -> &'static str`（「暂停 / 恢复调色」「亮度 +5%」「亮度 −5%」「色温 +500K」「色温 −500K」「切换 自动/白天/夜晚」「立即休息」「暂停 / 恢复休息计时」「退出并恢复屏幕」）。Serialize 为蛇形字符串（`"toggle"` …）。
    - `Cooler` = 色温 +500K（默认 Ctrl+Alt+Up），`Warmer` = 色温 −500K（默认 Ctrl+Alt+Down）；label 按色温数字写，枚举名按效果写。
  - `pub struct Shortcut { pub ctrl: bool, pub alt: bool, pub shift: bool, pub key: &'static str }`；`impl FromStr`（`"Ctrl+Alt+PageUp"`，大小写不敏感，修饰键顺序任意）、`impl Display`（固定顺序 Ctrl+Alt+Shift+键）、`Serialize/Deserialize` 走字符串；`pub fn vk(&self) -> u16`。
  - `pub const KEYS: &[(&str, u16)]`：A–Z、0–9、F1–F24、Up/Down/Left/Right、PageUp/PageDown/Home/End/Insert/Delete、Space，对应 Windows 虚拟键码。
  - `pub struct Shortcuts(BTreeMap<Action, Option<Shortcut>>)`，`Default` 为 spec 默认表；`get(Action) -> Option<Shortcut>`；`assign(&mut self, Action, Option<Shortcut>)`——赋值时把其他动作里相同的组合清掉。
  - `Config { shortcuts: Shortcuts, .. }`，删除 `hotkeys: bool`。
  - `Config::nudge_brightness(&mut self, phase: Phase, delta: i32)`（`MIN_BRIGHTNESS..=100`）、`Config::nudge_kelvin(&mut self, phase: Phase, delta: i32)`（白天/夜晚 `DAY_NIGHT_KELVIN`，睡眠 `SLEEP_KELVIN`）；`pub const DAY_NIGHT_KELVIN: RangeInclusive<u32> = 2000..=6500; pub const SLEEP_KELVIN: RangeInclusive<u32> = 1700..=4500;` 放 `config.rs`，`ui.rs` 的色温滑块改用这两个常量。
  - `Mode::next(self) -> Mode`：Auto → AlwaysDay → AlwaysNight → Auto。

- [ ] **Step 1: 写失败测试**

```rust
// shortcut.rs
#[test] fn parses_and_prints_round_trip() {
    let s: Shortcut = "alt+ctrl+pageup".parse().unwrap();
    assert_eq!(s.to_string(), "Ctrl+Alt+PageUp");
    assert_eq!(s.vk(), 0x21);
}
#[test] fn rejects_bare_keys_and_unknown_names() {
    assert!("PageUp".parse::<Shortcut>().is_err());
    assert!("Ctrl+Alt+Banana".parse::<Shortcut>().is_err());
}
#[test] fn defaults_match_spec() {
    let d = Shortcuts::default();
    assert_eq!(d.get(Action::Toggle).unwrap().to_string(), "Ctrl+Alt+End");
    assert_eq!(d.get(Action::Cooler).unwrap().to_string(), "Ctrl+Alt+Up");
    assert_eq!(d.get(Action::Warmer).unwrap().to_string(), "Ctrl+Alt+Down");
    assert!(d.get(Action::RestNow).is_none());
}
#[test] fn assigning_a_used_combo_clears_the_old_action() {
    let mut d = Shortcuts::default();
    d.assign(Action::Quit, Some("Ctrl+Alt+End".parse().unwrap()));
    assert!(d.get(Action::Toggle).is_none());
    assert_eq!(d.get(Action::Quit).unwrap().to_string(), "Ctrl+Alt+End");
}
// config.rs
#[test] fn old_config_keeps_settings() {
    let c: Config = serde_json::from_str(r#"{"hotkeys":false,"transition_minutes":60,"night":{"kelvin":4400,"brightness":85}}"#).unwrap();
    assert_eq!(c.night, Setting { kelvin: 4400, brightness: 85 });
    assert_eq!(c.shortcuts, Shortcuts::default());
}
#[test] fn kelvin_nudge_stays_in_slider_range() {
    let mut c = Config::default();
    c.night.kelvin = 6300; c.nudge_kelvin(Phase::Night, 500);
    assert_eq!(c.night.kelvin, 6500);
    c.sleep.kelvin = 1900; c.nudge_kelvin(Phase::Sleep, -500);
    assert_eq!(c.sleep.kelvin, 1700);
}
#[test] fn mode_cycles() { assert_eq!(Mode::AlwaysNight.next(), Mode::Auto); }
```

- [ ] **Step 2: 运行，确认失败**：`cargo test --lib` → 编译失败。
- [ ] **Step 3: 实现**上述接口。`tray.rs` 里的 `change_brightness` 删掉，改调 `Config::nudge_brightness`（只为通过编译，接线在 Task 3）；`ui.rs` 里引用 `hotkeys` 的地方暂时删掉开关行（Task 3 换成列表）。
- [ ] **Step 4: 运行**：`cargo test --lib` 全过；Windows 交叉编译通过；clippy 无新增警告。
- [ ] **Step 5: 提交**：`git commit -m "Model customizable shortcuts and clamp nudges to slider ranges"`

### Task 3: 快捷键接线（托盘注册 + 设置界面录入）

**Files:**
- Modify: `src/tray.rs`、`src/ui.rs`

**Interfaces:**
- Consumes: Task 2 的 `Action`、`Shortcut`、`Shortcuts`、`Config::nudge_*`、`Mode::next`。
- Produces: `pub static HOTKEY_FAILED: Mutex<Vec<Action>>`（替换 `HOTKEY_CONFLICT`，注册失败的动作）；`pub fn pause_hotkeys(paused: bool)`（录入期间注销/恢复全部快捷键，内部投递 `WM_SYNC_HOTKEYS` 并带上标志）；
  热键 id = `Action` 在 `Action::ALL` 中的下标 + 1；`RestNow`、`ToggleRestTimer` 的处理留空函数 `on_rest_action(Action)`，Task 5 接上。

- [ ] **Step 1: 托盘**：`register_hotkeys` 遍历 `Action::ALL`，按配置注册，失败的记进 `HOTKEY_FAILED`；`WM_HOTKEY` 按 id 分发：Toggle、Brighter/Darker（±5）、Cooler/Warmer（±500）、CycleMode、Quit（调用现有 `quit()`）、RestNow/ToggleRestTimer（`on_rest_action`）。
- [ ] **Step 2: 设置界面**：「设置」区块里原开关行和说明换成快捷键列表（每行：`Action::label`、按钮显示组合键或「未设置」、✕ 清除）。点按钮进入录入：调用 `pause_hotkeys(true)`，下一次带 Ctrl/Alt/Shift 的按键事件转成 `Shortcut`（egui `Key` → `KEYS` 名字的对照写在 `ui.rs`），`shortcuts.assign` 后 `pause_hotkeys(false)`；Esc 取消。`HOTKEY_FAILED` 里的行显示「被其他程序占用」。`config.shortcuts != before.shortcuts` 时调用 `tray::sync_hotkeys()`。
- [ ] **Step 3: 验证**：交叉编译通过、clippy 无新增警告；在 Windows 测试机上用 `keybd_event` 依次触发默认快捷键（暂停、亮度 ±、色温 ±），检查 `config.json` 和屏幕颜色变化；在设置窗口录入一个新组合（如 Ctrl+Alt+K 给「切换 自动/白天/夜晚」），确认生效且旧组合被清掉。
- [ ] **Step 4: 提交**：`git commit -m "Register and record customizable shortcuts"`

### Task 4: 休息计时（纯逻辑）

**Files:**
- Create: `src/rest.rs`（`lib.rs` 里 `pub mod rest;`，不加 cfg）
- Modify: `src/config.rs`

**Interfaces:**
- Produces:
  - `#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)] #[serde(default)] pub struct RestConfig { pub enabled: bool, pub work_minutes: u32, pub rest_seconds: u32, pub postpone_minutes: u32 }`，默认 `false, 20, 20, 3`；`sanitized` 夹到 `5..=120`、`10..=900`、`1..=15`。`Config { rest: RestConfig, .. }`。
  - `pub const WARNING_SECONDS: u64 = 30; pub const AWAY_SECONDS: u64 = 300;`
  - `pub enum State { Off, Working { elapsed: u64 }, Warning { remaining: u64 }, Resting { remaining: u64, then_off: bool } }`
  - `pub struct Timer { pub state: State, pub paused: bool }`，`Timer::new(&RestConfig)`。
  - `pub struct Tick { pub seconds: u64, pub idle_seconds: u64, pub fullscreen: bool }`
  - `Timer::tick(&mut self, &RestConfig, Tick)`、`postpone(&mut self, &RestConfig)`、`skip(&mut self, &RestConfig)`、`rest_now(&mut self, &RestConfig)`、`toggle_pause(&mut self)`、`sync(&mut self, &RestConfig)`（开关变化时进出 `Off`）、`summary(&self, &RestConfig) -> Option<String>`（托盘提示用：「12 分钟后休息」「休息计时已暂停」「休息中」；`Off` 返回 None）。

- [ ] **Step 1: 写失败测试**

```rust
fn on() -> RestConfig { RestConfig { enabled: true, ..RestConfig::default() } }
fn t(seconds: u64) -> Tick { Tick { seconds, idle_seconds: 0, fullscreen: false } }

#[test] fn warns_30s_before_then_rests_then_restarts() {
    let c = on(); let mut x = Timer::new(&c);
    x.tick(&c, t(20 * 60 - 31)); assert!(matches!(x.state, State::Working { .. }));
    x.tick(&c, t(1)); assert_eq!(x.state, State::Warning { remaining: 30 });
    x.tick(&c, t(30)); assert_eq!(x.state, State::Resting { remaining: 20, then_off: false });
    x.tick(&c, t(20)); assert_eq!(x.state, State::Working { elapsed: 0 });
}
#[test] fn postpone_gives_back_postpone_minutes() {
    let c = on(); let mut x = Timer::new(&c);
    x.tick(&c, t(20 * 60 - 30)); x.postpone(&c);
    assert_eq!(x.state, State::Working { elapsed: 17 * 60 });
}
#[test] fn away_resets_and_long_gap_counts_as_rest() {
    let c = on(); let mut x = Timer::new(&c);
    x.tick(&c, t(15 * 60));
    x.tick(&c, Tick { seconds: 3600, idle_seconds: 3600, fullscreen: false });
    assert_eq!(x.state, State::Working { elapsed: 0 });
}
#[test] fn fullscreen_holds_the_break_until_it_ends() {
    let c = on(); let mut x = Timer::new(&c);
    x.tick(&c, Tick { seconds: 25 * 60, idle_seconds: 0, fullscreen: true });
    assert!(matches!(x.state, State::Working { .. }));
    x.tick(&c, t(1)); assert_eq!(x.state, State::Warning { remaining: 30 });
}
#[test] fn paused_timer_does_not_advance() {
    let c = on(); let mut x = Timer::new(&c);
    x.toggle_pause(); x.tick(&c, t(3600));
    assert_eq!(x.state, State::Working { elapsed: 0 });
}
#[test] fn rest_now_while_off_returns_to_off() {
    let c = RestConfig::default(); let mut x = Timer::new(&c);
    assert_eq!(x.state, State::Off);
    x.rest_now(&c); assert_eq!(x.state, State::Resting { remaining: 20, then_off: true });
    x.tick(&c, t(20)); assert_eq!(x.state, State::Off);
    x.rest_now(&c); x.skip(&c); assert_eq!(x.state, State::Off);
}
#[test] fn summary_text() {
    let c = on(); let mut x = Timer::new(&c);
    x.tick(&c, t(8 * 60));
    assert_eq!(x.summary(&c).as_deref(), Some("12 分钟后休息"));
    assert_eq!(Timer::new(&RestConfig::default()).summary(&RestConfig::default()), None);
}
```

- [ ] **Step 2: 运行，确认失败**：`cargo test --lib rest` → 编译失败。
- [ ] **Step 3: 实现**。`tick` 顺序：`paused` 或 `Off` 直接返回；`idle_seconds >= AWAY_SECONDS` 且处于 `Working`/`Warning` → `Working { 0 }`；`Working` 累加，到 `work − 30s` 时若 `fullscreen` 则停在原地，否则进 `Warning { 30 }`；`Warning`/`Resting` 倒计时，减到 0 进下一状态（超出的秒数不带入下一状态）。
- [ ] **Step 4: 运行**：`cargo test --lib` 全过。
- [ ] **Step 5: 提交**：`git commit -m "Add rest reminder timer"`

### Task 5: 休息画面与接线

**Files:**
- Create: `src/rest_window.rs`（`lib.rs` 里加 `#[cfg(windows)] pub mod rest_window;`）
- Modify: `src/win.rs`、`src/tray.rs`、`src/ui.rs`

**Interfaces:**
- Consumes: Task 4 的 `rest::*`；Task 3 的 `on_rest_action`。
- Produces:
  - `win::idle_seconds() -> u64`（`GetLastInputInfo` 与 `GetTickCount`）、`win::fullscreen_busy() -> bool`（`SHQueryUserNotificationState` 返回 `QUNS_BUSY`、`QUNS_RUNNING_D3D_FULL_SCREEN` 或 `QUNS_PRESENTATION_MODE` 时为 true；需要在 `Cargo.toml` 的 windows-sys features 里确认 `Win32_UI_Shell` 已含该函数）。
  - `rest_window::show(state: &rest::State, postpone_minutes: u32)`：按状态显示/更新/关闭两个窗口；`rest_window::Choice { Postpone, Skip }` 通过回调或托盘窗口消息 `WM_REST_CHOICE` 回给托盘线程。

- [ ] **Step 1: 计时驱动**：托盘线程持有 `rest::Timer`；新增 1 秒定时器（`SetTimer` id 2），每次用 `win::idle_seconds()`、`win::fullscreen_busy()` 组 `Tick { seconds: 1, .. }` 推进，配置的 `rest` 变化时调用 `sync`，然后 `rest_window::show`。托盘提示在原文字后加 `Timer::summary` 的一行；右键菜单在「暂停」后加「立即休息」。`on_rest_action` 接上 `rest_now` / `toggle_pause`。
- [ ] **Step 2: 画面**：预告小窗——右下角工作区内，约 320×110，`WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`，显示「N 秒后休息一下」和两个按钮「推迟 M 分钟」「跳过」，显示时用 `SW_SHOWNOACTIVATE`。休息画面——覆盖虚拟桌面（`SM_XVIRTUALSCREEN` 等），`WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`，`SetLayeredWindowAttributes` 透明度约 85%，深色底，居中「看看远处，休息一下」、倒计时 `m:ss`、两个按钮；显示时置前并抢焦点，Esc = 跳过。按钮用 GDI 画矩形 + 文字，命中测试在 `WM_LBUTTONUP`。
- [ ] **Step 3: 设置界面**：新区块「休息提醒」：开关、工作时长（5–120 分钟）、休息时长（10–900 秒，显示成「20 秒」/「2 分钟」）、推迟时长（1–15 分钟）；关闭时只显示开关和一句说明。
- [ ] **Step 4: 验证**：交叉编译通过、clippy 无新增警告；在 Windows 测试机上把工作时长设成 5 分钟（或临时把 `work_minutes` 写成 5），确认：4 分 30 秒出现预告且不抢焦点；推迟按钮回到工作；到点出现全屏休息、倒计时走完自动关闭、Esc 能跳过；休息期间和之后屏幕颜色仍是暖屏设定；全屏播放视频时不弹出；托盘提示显示剩余时间。
- [ ] **Step 5: 提交**：`git commit -m "Show rest warning and full-screen rest"`

### Task 6: 收尾与上线

**Files:**
- Modify: `README.md`

- [ ] **Step 1**：README「功能」加三项；快捷键表格改成说明「默认快捷键，可在 设置 里修改」并补上色温 ±。
- [ ] **Step 2**：全量检查：`cargo test --lib`、Windows 交叉编译、clippy。
- [ ] **Step 3**：提交 `git commit -m "Document shortcuts, transitions and rest reminders"` 并推送 main。
- [ ] **Step 4**：部署到用户 Windows：停掉运行中的暖屏，替换 `C:\nuanping-test\nuanping.exe`，把用户 `config.json` 写入 `day_transition`/`night_transition`/`sleep_transition` = 60，用 `--hidden` 启动；纯白窗口取色确认颜色仍是当前时段设定。
