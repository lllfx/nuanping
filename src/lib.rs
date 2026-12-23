//! 屏幕色温与亮度调节。纯逻辑部分可以在任何系统上编译和测试。

pub mod cli;
pub mod color;
pub mod config;
pub mod controller;
pub mod rest;
pub mod schedule;
pub mod shortcut;
pub mod store;

#[cfg(windows)]
pub mod engine;
#[cfg(windows)]
pub mod rest_window;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod ui;
#[cfg(windows)]
pub mod win;
