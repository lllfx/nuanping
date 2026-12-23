//! 命令行版本，直接用 gamma 表。图形界面版见 src/main.rs。

use nuanping::cli;
#[cfg(windows)]
use nuanping::{color, controller, store, win};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match cli::parse(&args) {
        Ok(cli::Command::Help) => {
            println!("{}", cli::USAGE);
            Ok(())
        }
        Ok(cli::Command::Version) => {
            println!("nuanping-cli {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Ok(command) => execute(command),
        Err(message) => Err(format!("{message}\n\n{}", cli::USAGE)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("错误：{message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn execute(_: cli::Command) -> Result<(), String> {
    Err("目前只支持 Windows".into())
}

#[cfg(windows)]
fn execute(command: cli::Command) -> Result<(), String> {
    match command {
        cli::Command::Run(setting) => run(setting),
        cli::Command::Off => off(),
        _ => list(),
    }
}

#[cfg(windows)]
fn run(setting: color::Setting) -> Result<(), String> {
    use controller::{Controller, Status};
    use std::time::Duration;

    let instance = win::Instance::acquire().map_err(|e| e.to_string())?.instance;
    instance.handle_console_close();
    let store = store::Store::default_location();
    let mut controller = Controller::new(win::Gdi, setting, store.load());

    println!("色温 {}K，亮度 {}%。按 Ctrl+C 恢复。", setting.kelvin, setting.brightness);
    let mut hinted = false;
    loop {
        let changes = controller.tick(|originals| {
            if let Err(e) = store.save(originals) {
                eprintln!("警告：无法保存原始曲线（{e}），被强制结束时可能需要手动恢复");
            }
        });
        for (name, status) in changes {
            match status {
                Status::Exact => println!("  {name}：已生效"),
                Status::Limited => {
                    println!("  {name}：Windows 不允许这么暖或这么暗，已改用允许范围内的最接近效果");
                    if !hinted {
                        println!("  （想解除限制，见 README 的“解除范围限制”）");
                        hinted = true;
                    }
                }
                Status::Failed => println!("  {name}：无法调节（驱动不支持，或处于远程桌面）"),
            }
        }
        // 每 2 秒检查一次：插拔显示器、改分辨率、睡眠唤醒都会重置曲线。
        if instance.wait_quit(Duration::from_secs(2)) {
            break;
        }
    }
    finish(controller.restore(), &store)
}

#[cfg(windows)]
fn off() -> Result<(), String> {
    let acquired = win::Instance::acquire().map_err(|e| e.to_string())?;
    let store = store::Store::default_location();
    // 正常退出的实例会恢复屏幕并删掉记录。
    if acquired.replaced && store.load().is_empty() {
        println!("已关闭，屏幕已恢复。");
        return Ok(());
    }
    // 没有实例在运行，或它没恢复成功：可能是被强杀留下的颜色，直接恢复。
    finish(controller::restore(&win::Gdi, &store.load()), &store)
}

#[cfg(windows)]
fn finish(failed: Vec<String>, store: &store::Store) -> Result<(), String> {
    if failed.is_empty() {
        store.clear();
        println!("屏幕已恢复。");
        Ok(())
    } else {
        Err(format!("这些显示器没能恢复：{}。可再试一次 nuanping-cli off", failed.join("、")))
    }
}

#[cfg(windows)]
fn list() -> Result<(), String> {
    use controller::Backend;
    let displays = win::Gdi.list();
    if displays.is_empty() {
        return Err("没有找到显示器".into());
    }
    for (name, adapter) in displays {
        let state = match win::Gdi.get(&name) {
            None => "不支持调节".to_string(),
            Some(r) if r.close_to(&color::Ramp::identity()) => "默认".to_string(),
            Some(r) => {
                let [red, green, blue] = [0, 1, 2].map(|c| r.0[c][255] as u32 * 100 / 65535);
                format!("已调整（红 {red}% 绿 {green}% 蓝 {blue}%）")
            }
        };
        println!("{name}  {adapter}  {state}");
    }
    Ok(())
}
