// 不弹出黑色命令行窗口。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("目前只支持 Windows");
}

#[cfg(windows)]
fn main() {
    use nuanping::config::Config;
    use nuanping::engine::{self, Shared};
    use nuanping::tray::{self, Message};
    use nuanping::{ui, win};
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    let hidden = std::env::args().any(|a| a == "--hidden");
    if win::ShowSignal::notify_existing() {
        return;
    }
    let show = win::ShowSignal::create();
    let Ok(acquired) = win::Instance::acquire() else { return };
    let instance = Arc::new(acquired.instance);

    let shared = Shared::new(Config::load());
    let engine = engine::spawn(shared.clone());
    let (sender, receiver) = mpsc::channel();
    tray::spawn(shared.clone(), sender.clone());

    // 等待其他进程的信号：再次启动 -> 显示窗口；命令行版接管 -> 退出。
    let watched = instance.clone();
    std::thread::spawn(move || loop {
        if show.as_ref().is_some_and(|s| s.wait(Duration::from_millis(250))) {
            tray::open_window();
        }
        if watched.wait_quit(Duration::from_millis(250)) {
            tray::quit();
            return;
        }
    });

    if !hidden {
        let _ = sender.send(Message::Open);
    }
    // 窗口关掉后只剩托盘和后台线程；再次打开时重新创建窗口。
    while let Ok(Message::Open) = receiver.recv() {
        ui::show(shared.clone());
    }

    shared.quit();
    let _ = engine.join();
    tray::remove_icon();
}
