# nuanping（暖屏）

Windows 上的屏幕色温和亮度调节工具，用 Rust 编写。单个 exe，不联网，不需要安装。

## 功能

- 五个预设：日常、阅读、写代码、看电影、深夜
- 白天和夜晚分别设置色温、亮度，到点平滑过渡；白天、夜晚、睡眠的过渡时长分开设置
- 按固定时间切换，或根据所在城市的日出日落切换（本地计算）
- 睡眠时段进一步变暖变暗
- 休息提醒：工作满设定时长后，先在右下角预告 30 秒，再全屏休息；可推迟或跳过，
  离开电脑 5 分钟会重新计时，全屏游戏或视频时不打扰（默认关闭，在“高级 → 休息提醒”里打开）
- 托盘运行、开机启动、全局快捷键（可在“高级 → 设置”里修改）

| 默认快捷键 | 作用 |
|---|---|
| Ctrl+Alt+PageUp / PageDown | 当前时段亮度 +5% / -5% |
| Ctrl+Alt+↑ / ↓ | 当前时段色温 +500K / -500K |
| Ctrl+Alt+End | 暂停或恢复 |

另外可以给“切换 自动/白天/夜晚”“立即休息”“暂停 / 恢复休息计时”“退出并恢复屏幕”绑定快捷键，默认未设置。

关闭窗口后程序留在托盘。要彻底退出，请右键托盘图标，选“退出并恢复屏幕”。

## 两种调色方式

| | 系统滤镜（默认） | 显卡 gamma |
|---|---|---|
| 接口 | Magnification API | SetDeviceGammaRamp |
| 范围 | 不受限 | 太暖或太暗会被 Windows 拒绝 |
| 截图和录屏 | 也会变色 | 不变色 |
| 程序意外退出 | 系统自动恢复 | 下次启动时恢复 |

需要截图保持原色时，在“高级 → 设置”里切换到显卡 gamma。
想让 gamma 方式也能用完整范围，以管理员身份执行下面的命令并重启：

```
reg add "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ICM" /v GdiIcmGammaRange /t REG_DWORD /d 256 /f
```

撤销：

```
reg delete "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ICM" /v GdiIcmGammaRange /f
```

## 已知限制

- 不要和 f.lux、Iris、LightBulb 或 Windows 夜间模式同时开，效果会叠加或互相覆盖。
- 系统滤镜对所有显示器一起生效，不能单独设置某一块。
- 独占全屏的游戏可能不受影响。
- 软件调暗会减少可用色阶，对比度也会下降。
- 设置窗口需要 OpenGL 2.0 以上。窗口打不开时，托盘菜单仍可使用。

## 命令行版

`nuanping-cli.exe` 使用 gamma 方式，适合写脚本：

```
nuanping-cli 4500 85     色温 4500K，亮度 85%，按 Ctrl+C 恢复
nuanping-cli off         关闭正在运行的暖屏（包括图形界面版）并恢复屏幕
nuanping-cli list        查看显示器状态
```

## 代码结构

| 文件 | 内容 |
|---|---|
| `src/color.rs` | 色温和 gamma 计算 |
| `src/schedule.rs` | 日出日落、时段和过渡 |
| `src/config.rs` | 设置和预设，存于 `%LOCALAPPDATA%\nuanping` |
| `src/engine.rs` | 后台线程，驱动屏幕颜色 |
| `src/controller.rs` | gamma 方式的应用、验证和恢复 |
| `src/ui.rs` | 设置窗口（egui） |
| `src/shortcut.rs` | 快捷键的动作、组合键解析和默认表 |
| `src/rest.rs` | 休息提醒的计时规则 |
| `src/rest_window.rs` | 休息预告小窗和全屏休息画面（Win32） |
| `src/tray.rs` | 托盘、快捷键注册和休息计时驱动 |
| `src/win.rs` | 其他 Windows API |

## 编译

```
cargo build --release
cargo test --lib
```

测试只覆盖纯逻辑，不碰真实屏幕。

## 许可证

MIT
