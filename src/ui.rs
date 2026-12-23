//! 设置窗口。

use crate::color::{Setting, MIN_BRIGHTNESS};
use crate::config::{Config, DaySource, Method, Mode, CITIES, DAY_NIGHT_KELVIN, PRESETS, SLEEP_KELVIN};
use crate::engine::{Shared, Status};
use crate::schedule::{self, Daylight, Now, Phase};
use crate::shortcut::{Action, Shortcut};
use crate::{tray, win};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Layout, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

const BODY: Color32 = Color32::from_rgb(0xEE, 0xF1, 0xF4);
const RAISED: Color32 = Color32::WHITE;
const LINE: Color32 = Color32::from_rgb(0xD3, 0xD9, 0xE0);
const INK: Color32 = Color32::from_rgb(0x1B, 0x24, 0x33);
const MUTED: Color32 = Color32::from_rgb(0x5A, 0x66, 0x78);
const AMBER: Color32 = Color32::from_rgb(0xF0, 0x9A, 0x30);
const AMBER_SOFT: Color32 = Color32::from_rgb(0xFD, 0xEE, 0xD8);
const ON_DARK: Color32 = Color32::from_rgb(0xC3, 0xCC, 0xD8);
const WARNING: Color32 = Color32::from_rgb(0xA8, 0x3A, 0x1E);
const PAD: f32 = 28.0;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Simple,
    Advanced,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Color,
    Brightness,
    Sleep,
    Rest,
    Location,
    Settings,
}

struct App {
    shared: Arc<Shared>,
    tab: Tab,
    open: Option<Section>,
    autostart: bool,
    unsaved: bool,
    reveal: bool,
    /// 正在为这个动作录入快捷键。
    recording: Option<Action>,
}

/// 打开窗口，直到它被关闭才返回。
pub fn show(shared: Arc<Shared>) {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(tray::WINDOW_TITLE)
            .with_inner_size([480.0, 664.0])
            .with_min_inner_size([420.0, 420.0])
            .with_icon(icon()),
        centered: true,
        ..Default::default()
    };
    tray::WINDOW_OPEN.store(true, Ordering::SeqCst);
    let result = eframe::run_native(
        tray::WINDOW_TITLE,
        options,
        Box::new(|cc| {
            style(&cc.egui_ctx);
            Ok(Box::new(App {
                shared,
                tab: Tab::Simple,
                open: Some(Section::Color),
                autostart: win::autostart_enabled(),
                unsaved: false,
                reveal: false,
                recording: None,
            }))
        }),
    );
    win::finish_closing(tray::WINDOW_TITLE);
    tray::WINDOW_OPEN.store(false, Ordering::SeqCst);
    if let Err(e) = result {
        win::error_box(&format!("无法打开设置窗口：{e}\n\n托盘菜单仍然可以使用。"));
    }
}

fn icon() -> egui::IconData {
    // 与 assets/icon.ico 同一个图案：地平线上的半个太阳。
    let n = 64;
    let mut rgba = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let sun = (fx - 32.0).hypot(fy - 31.0) < 16.0 && fy < 37.0;
            let line =
                |top: f32, inset: f32| (top..top + 3.6).contains(&fy) && (inset..64.0 - inset).contains(&fx);
            let color = if sun {
                AMBER
            } else if line(40.6, 12.0) || line(48.1, 19.0) {
                BODY
            } else {
                INK
            };
            rgba.extend_from_slice(&color.to_array());
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}

fn style(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    for file in ["msyh.ttc", "Deng.ttf", "simhei.ttf", "simsun.ttc", "msjh.ttc"] {
        if let Ok(bytes) = std::fs::read(format!(r"{dir}\Fonts\{file}")) {
            fonts.font_data.insert("cjk".into(), Arc::new(FontData::from_owned(bytes)));
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(family).or_default().insert(0, "cjk".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Light);
    ctx.style_mut(|s| {
        for font in s.text_styles.values_mut() {
            font.size = 15.0;
        }
        s.spacing.item_spacing = vec2(10.0, 10.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.slider_rail_height = 6.0;
        let v = &mut s.visuals;
        v.override_text_color = None;
        v.panel_fill = BODY;
        v.window_fill = RAISED;
        v.slider_trailing_fill = true;
        v.selection.bg_fill = AMBER;
        v.selection.stroke = stroke(1.0, INK);
        v.widgets.noninteractive.fg_stroke = stroke(1.0, INK);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open]
        {
            w.corner_radius = CornerRadius::same(6);
            w.fg_stroke = stroke(1.5, INK);
            w.expansion = 0.0;
        }
        v.widgets.inactive.bg_fill = LINE;
        v.widgets.hovered.bg_fill = AMBER_SOFT;
        v.widgets.active.bg_fill = AMBER_SOFT;
        v.widgets.inactive.weak_bg_fill = RAISED;
        v.widgets.inactive.bg_stroke = stroke(1.0, LINE);
        v.widgets.hovered.weak_bg_fill = AMBER_SOFT;
        v.widgets.hovered.bg_stroke = stroke(1.0, AMBER);
    });
}

fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// 某个设定下，白色大概会显示成什么颜色。
fn tint(setting: Setting) -> Color32 {
    let [r, g, b] = setting.gains().map(|v| (v * 255.0) as u8);
    Color32::from_rgb(r, g, b)
}

fn clock(minutes: f64) -> String {
    let m = (minutes.round() as u32) % 1440;
    format!("{:02}:{:02}", m / 60, m % 60)
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let (before, status) = {
            let state = self.shared.lock();
            (state.config.clone(), state.status.clone())
        };
        let mut config = before.clone();
        let now = win::now();
        let recorded = self.record_shortcut(ctx, &mut config);

        egui::TopBottomPanel::top("header")
            .frame(egui::Frame::NONE.fill(INK))
            .show_separator_line(false)
            .show(ctx, |ui| header(ui, &config, &status, now));
        egui::TopBottomPanel::bottom("footer")
            .frame(egui::Frame::NONE.fill(INK).inner_margin(egui::Margin::symmetric(PAD as i8, 16)))
            .show_separator_line(false)
            .show(ctx, |ui| footer(ui, &mut config));
        egui::TopBottomPanel::top("tabs")
            .frame(egui::Frame::NONE.fill(BODY))
            .show_separator_line(false)
            .show(ctx, |ui| self.tabs(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(BODY)).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                match self.tab {
                    Tab::Simple => simple(ui, &mut config),
                    Tab::Advanced => self.advanced(ui, &mut config, now),
                }
            });
        });

        if config != before {
            // 只写回窗口里真正改动过的内容，避免覆盖托盘同时做的修改。
            let mut state = self.shared.lock();
            if state.config == before {
                state.config = config.clone();
                self.unsaved = true;
            }
            drop(state);
            self.shared.notify();
        }
        if recorded {
            tray::pause_hotkeys(false);
        } else if config.shortcuts != before.shortcuts {
            tray::sync_hotkeys();
        }
        if self.unsaved && !ctx.input(|i| i.pointer.any_down()) {
            self.unsaved = false;
            self.save_config();
        }
        // 刷新当前数值；渐变时更频繁一些。
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.recording.take().is_some() {
            tray::pause_hotkeys(false);
        }
        self.save_config();
    }
}

impl App {
    /// 录入中：取第一个带 Ctrl/Alt/Shift 的按键，Esc 取消。录入结束时返回 true。
    fn record_shortcut(&mut self, ctx: &egui::Context, config: &mut Config) -> bool {
        let Some(action) = self.recording else { return false };
        let pressed = ctx.input_mut(|i| {
            let found = i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            });
            // 录入期间按键不交给其他控件。
            i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
            found
        });
        let Some((key, m)) = pressed else { return false };
        if key == egui::Key::Escape {
            self.recording = None;
            return true;
        }
        let Some(shortcut) = Shortcut::from_parts(m.ctrl, m.alt, m.shift, key.name()) else { return false };
        config.shortcuts.assign(action, Some(shortcut));
        self.recording = None;
        true
    }

    fn shortcut_rows(&mut self, ui: &mut Ui, c: &mut Config) {
        ui.label("快捷键");
        let failed = tray::HOTKEY_FAILED.lock().map(|f| f.clone()).unwrap_or_default();
        for action in Action::ALL {
            ui.horizontal(|ui| {
                ui.label(action.label());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let current = c.shortcuts.get(action);
                    if current.is_some() && ui.small_button("清除").clicked() {
                        c.shortcuts.assign(action, None);
                    }
                    let text = if self.recording == Some(action) {
                        "请按组合键…".to_string()
                    } else {
                        current.map_or_else(|| "未设置".to_string(), |s| s.to_string())
                    };
                    if ui.button(text).clicked() && self.recording.is_none() {
                        self.recording = Some(action);
                        tray::pause_hotkeys(true);
                    }
                });
            });
            if failed.contains(&action) {
                ui.label(RichText::new("被其他程序占用，没有生效").color(WARNING).size(13.0));
            }
        }
        note(ui, "点击后按下组合键，需包含 Ctrl、Alt 或 Shift；Esc 取消。");
    }

    fn save_config(&self) {
        let config = self.shared.lock().config.clone();
        let _ = config.save();
    }

    fn preview(&self, response: &Response, setting: Setting) {
        if response.dragged() || response.changed() {
            let until = Instant::now() + Duration::from_millis(1500);
            self.shared.lock().preview = Some((setting, until));
            self.shared.notify();
        }
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, stroke(1.0, LINE));
        let mut left = bar.left() + PAD;
        for (tab, text) in [(Tab::Simple, "简单"), (Tab::Advanced, "高级")] {
            let rect = Rect::from_min_size(pos2(left, bar.top()), vec2(64.0, bar.height()));
            let response = ui
                .interact(rect, ui.id().with(text), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, self.tab == tab, text)
            });
            if response.clicked() {
                self.tab = tab;
            }
            let selected = self.tab == tab;
            let color = if selected || response.hovered() { INK } else { MUTED };
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font(17.0), color);
            if selected {
                let mark = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.max);
                ui.painter().rect_filled(mark, 0.0, AMBER);
            }
            focus_ring(ui, &response, rect);
            left += 76.0;
        }
    }

    fn advanced(&mut self, ui: &mut Ui, c: &mut Config, now: Now) {
        let summary = format!("{}K / {}K", c.day.kelvin, c.night.kelvin);
        self.section(ui, Section::Color, "色温", &summary, |app, ui| {
            for (name, s) in [("白天", &mut c.day), ("夜晚", &mut c.night)] {
                let r = slider(ui, name, &mut s.kelvin, DAY_NIGHT_KELVIN, 50.0, |v| format!("{v:.0}K"));
                app.preview(&r, *s);
            }
            ui.horizontal(|ui| {
                for (mode, text) in
                    [(Mode::Auto, "自动切换"), (Mode::AlwaysDay, "一直白天"), (Mode::AlwaysNight, "一直夜晚")]
                {
                    ui.selectable_value(&mut c.mode, mode, text);
                }
            });
            note(ui, "数值越小越暖，蓝光越少。拖动时会临时预览。");
        });

        let summary = format!("{}% / {}%", c.day.brightness, c.night.brightness);
        self.section(ui, Section::Brightness, "亮度", &summary, |app, ui| {
            for (name, s) in [("白天", &mut c.day), ("夜晚", &mut c.night)] {
                let r =
                    slider(ui, name, &mut s.brightness, MIN_BRIGHTNESS..=100, 1.0, |v| format!("{v:.0}%"));
                app.preview(&r, *s);
            }
            note(
                ui,
                "只用软件调暗，不改变显示器背光。显示器低亮度时会闪烁的话，把硬件亮度调高，再用这里调暗。",
            );
        });

        let summary = if c.sleep_enabled {
            format!("{} – {}", clock(c.bedtime as f64), clock(c.wake as f64))
        } else {
            "关闭".into()
        };
        self.section(ui, Section::Sleep, "睡眠", &summary, |app, ui| {
            switch_row(ui, "睡前进一步变暖变暗", &mut c.sleep_enabled);
            ui.add_enabled_ui(c.sleep_enabled, |ui| {
                time_slider(ui, "睡觉", &mut c.bedtime);
                time_slider(ui, "起床", &mut c.wake);
                let r = slider(ui, "色温", &mut c.sleep.kelvin, SLEEP_KELVIN, 50.0, |v| format!("{v:.0}K"));
                app.preview(&r, c.sleep);
                let r = slider(ui, "亮度", &mut c.sleep.brightness, MIN_BRIGHTNESS..=100, 1.0, |v| {
                    format!("{v:.0}%")
                });
                app.preview(&r, c.sleep);
                slider(ui, "过渡", &mut c.sleep_transition, 5..=120, 5.0, |v| format!("{v:.0} 分钟"));
            });
        });

        let summary =
            if c.rest.enabled { format!("每 {} 分钟", c.rest.work_minutes) } else { "关闭".into() };
        self.section(ui, Section::Rest, "休息提醒", &summary, |_, ui| {
            switch_row(ui, "定时提醒休息", &mut c.rest.enabled);
            ui.add_enabled_ui(c.rest.enabled, |ui| {
                let r = &mut c.rest;
                slider(ui, "工作", &mut r.work_minutes, 5..=120, 5.0, |v| format!("{v:.0} 分钟"));
                slider(ui, "休息", &mut r.rest_seconds, 10..=900, 10.0, |v| seconds(v as u32));
                slider(ui, "推迟", &mut r.postpone_minutes, 1..=15, 1.0, |v| format!("{v:.0} 分钟"));
            });
            note(ui, "到点前 30 秒在右下角预告；离开电脑 5 分钟会重新计时；全屏游戏或视频时不打扰。");
        });

        let light = schedule::daylight(c, now);
        let summary = match light {
            Daylight::Normal { rise, set } => format!("{} – {}", clock(rise), clock(set)),
            Daylight::AlwaysUp => "极昼".into(),
            Daylight::AlwaysDown => "极夜".into(),
        };
        self.section(ui, Section::Location, "时间与位置", &summary, |_, ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut c.source, DaySource::Clock, "固定时间");
                ui.selectable_value(&mut c.source, DaySource::Sun, "跟随日出日落");
            });
            match c.source {
                DaySource::Clock => {
                    time_slider(ui, "白天", &mut c.day_start);
                    time_slider(ui, "夜晚", &mut c.night_start);
                }
                DaySource::Sun => {
                    location(ui, c);
                    note(ui, "位置只保存在本机，不会联网查询。");
                }
            }
            slider(ui, "白天过渡", &mut c.day_transition, 5..=120, 5.0, |v| format!("{v:.0} 分钟"));
            slider(ui, "夜晚过渡", &mut c.night_transition, 5..=120, 5.0, |v| format!("{v:.0} 分钟"));
        });

        let summary = if self.autostart { "开机启动" } else { "" };
        self.section(ui, Section::Settings, "设置", summary, |app, ui| {
            let mut on = app.autostart;
            if switch_row(ui, "开机时在托盘启动", &mut on) && win::set_autostart(on) {
                app.autostart = on;
            }
            app.shortcut_rows(ui, c);
            ui.label("调色方式");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut c.method, Method::Filter, "系统滤镜");
                ui.selectable_value(&mut c.method, Method::Gamma, "显卡 gamma");
            });
            note(
                ui,
                match c.method {
                    Method::Filter => "范围不受限，但截图和录屏也会变色。",
                    Method::Gamma => "截图不变色，但太暖或太暗时会被 Windows 限制，HDR 下可能无效。",
                },
            );
        });
    }

    fn section(
        &mut self,
        ui: &mut Ui,
        id: Section,
        title: &str,
        summary: &str,
        body: impl FnOnce(&mut Self, &mut Ui),
    ) {
        let open = self.open == Some(id);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, open, title)
        });
        if response.clicked() {
            self.open = if open { None } else { Some(id) };
        }
        let painter = ui.painter();
        if open || response.hovered() {
            painter.rect_filled(rect, 0.0, RAISED);
        }
        section_icon(painter, pos2(rect.left() + PAD + 13.0, rect.center().y), id);
        painter.text(
            pos2(rect.left() + PAD + 44.0, rect.center().y),
            Align2::LEFT_CENTER,
            title,
            font(18.0),
            INK,
        );
        let end = rect.right() - PAD;
        painter.text(pos2(end - 24.0, rect.center().y), Align2::RIGHT_CENTER, summary, font(14.0), MUTED);
        let (c, d) = (pos2(end - 5.0, rect.center().y), if open { -1.0 } else { 1.0 });
        let chevron = vec![c + vec2(-5.0, -2.5 * d), c + vec2(0.0, 2.5 * d), c + vec2(5.0, -2.5 * d)];
        painter.add(Shape::line(chevron, stroke(1.8, MUTED)));
        focus_ring(ui, &response, rect.shrink(2.0));
        if open {
            egui::Frame::NONE
                .fill(RAISED)
                .inner_margin(egui::Margin { left: 72, right: PAD as i8, top: 2, bottom: 20 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 10.0;
                    body(self, ui);
                });
        }
        let y = ui.cursor().top() - 0.5;
        ui.painter().hline(rect.x_range(), y, stroke(1.0, LINE));
        if response.clicked() && !open {
            self.reveal = true;
        } else if open && std::mem::take(&mut self.reveal) {
            // 刚展开的内容可能在窗口外，滚动到能看见的位置。
            ui.scroll_to_rect(Rect::from_min_max(rect.min, pos2(rect.right(), y)), None);
        }
    }
}

fn header(ui: &mut Ui, config: &Config, status: &Status, now: Now) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 164.0), Sense::hover());
    let p = ui.painter();
    let left = rect.left() + PAD;
    let right = rect.right() - PAD;
    let y = rect.top() + 46.0;
    logo(p, pos2(left + 22.0, y));
    p.text(pos2(left + 58.0, y), Align2::LEFT_CENTER, "暖屏", font(26.0), Color32::WHITE);

    let s = status.setting;
    p.text(
        pos2(right, y - 9.0),
        Align2::RIGHT_CENTER,
        format!("{}K / {}%", s.kelvin, s.brightness),
        font(22.0),
        Color32::WHITE,
    );
    let (text, color) = match (&status.problem, config.enabled) {
        (Some(problem), _) => (problem.as_str(), AMBER),
        (None, false) => ("已暂停", ON_DARK),
        (None, true) => (
            match status.phase {
                Phase::Day => "白天",
                Phase::Night => "夜晚",
                Phase::Sleep => "睡眠",
            },
            ON_DARK,
        ),
    };
    p.text(pos2(right, y + 15.0), Align2::RIGHT_CENTER, text, font(13.0), color);

    // 一天 24 小时的颜色变化，竖线是现在。
    let band = Rect::from_min_max(pos2(left, rect.top() + 92.0), pos2(right, rect.top() + 118.0));
    let steps = 144;
    let mut mesh = egui::Mesh::default();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let at = Now { minutes: t as f64 * 1440.0 % 1440.0, ..now };
        let color = tint(schedule::target(config, at).0);
        let color = if config.enabled { color } else { color.gamma_multiply(0.45) };
        let x = band.left() + band.width() * t;
        mesh.colored_vertex(pos2(x, band.top()), color);
        mesh.colored_vertex(pos2(x, band.bottom()), color);
        if i > 0 {
            let n = i * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1);
        }
    }
    p.add(Shape::mesh(mesh));
    for hour in [0, 6, 12, 18, 24] {
        let x = band.left() + band.width() * hour as f32 / 24.0;
        let align = match hour {
            0 => Align2::LEFT_TOP,
            24 => Align2::RIGHT_TOP,
            _ => Align2::CENTER_TOP,
        };
        p.text(pos2(x, band.bottom() + 7.0), align, format!("{hour}:00"), font(12.0), ON_DARK);
    }
    let x = band.left() + band.width() * (now.minutes / 1440.0) as f32;
    let marker = Rect::from_center_size(pos2(x, band.center().y), vec2(5.0, band.height() + 10.0));
    p.rect(marker, 2.5, AMBER, stroke(2.0, INK), StrokeKind::Outside);
}

fn footer(ui: &mut Ui, config: &mut Config) {
    ui.horizontal(|ui| {
        let button = egui::Button::new(RichText::new("保存并关闭").size(16.0).color(INK))
            .fill(AMBER)
            .stroke(Stroke::NONE)
            .min_size(vec2(124.0, 42.0));
        if ui.add(button).on_hover_text("窗口关闭后，暖屏继续在托盘运行").clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ui.add_space(12.0);
        switch(ui, &mut config.enabled, "开关");
        ui.label(RichText::new(if config.enabled { "已开启" } else { "已暂停" }).color(Color32::WHITE));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).size(12.0).color(ON_DARK));
        });
    });
}

fn simple(ui: &mut Ui, config: &mut Config) {
    let selected = config.preset();
    for (i, preset) in PRESETS.iter().enumerate() {
        let on = selected == Some(i);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::click());
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, preset.name));
        if response.clicked() {
            (config.day, config.night, config.enabled) = (preset.day, preset.night, true);
        }
        let p = ui.painter();
        if on || response.hovered() {
            p.rect_filled(rect, 0.0, if on { AMBER_SOFT } else { RAISED });
        }
        // 左白天、右夜晚的色块。
        let swatch =
            Rect::from_center_size(pos2(rect.left() + PAD + 22.0, rect.center().y), vec2(44.0, 32.0));
        let (day, night) = swatch.split_left_right_at_fraction(0.5);
        p.rect_filled(day, CornerRadius { nw: 5, sw: 5, ne: 0, se: 0 }, tint(preset.day));
        p.rect_filled(night, CornerRadius { ne: 5, se: 5, nw: 0, sw: 0 }, tint(preset.night));
        p.rect_stroke(swatch, 5.0, stroke(1.0, MUTED), StrokeKind::Outside);
        let x = swatch.right() + 18.0;
        p.text(pos2(x, rect.center().y - 11.0), Align2::LEFT_CENTER, preset.name, font(18.0), INK);
        p.text(pos2(x, rect.center().y + 13.0), Align2::LEFT_CENTER, preset.hint, font(13.0), MUTED);
        p.text(
            pos2(rect.right() - PAD, rect.center().y),
            Align2::RIGHT_CENTER,
            format!("{}K / {}K", preset.day.kelvin, preset.night.kelvin),
            font(14.0),
            if on { INK } else { MUTED },
        );
        p.hline(rect.x_range(), rect.bottom() - 0.5, stroke(1.0, LINE));
        focus_ring(ui, &response, rect.shrink(2.0));
    }
    if selected.is_none() {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(PAD as i8, 14)).show(ui, |ui| {
            note(ui, "当前使用的是你在“高级”里自定义的数值。");
        });
    }
}

fn location(ui: &mut Ui, c: &mut Config) {
    let current = CITIES
        .iter()
        .find(|(_, lat, lon)| (lat - c.latitude).abs() < 0.01 && (lon - c.longitude).abs() < 0.01)
        .map_or("自定义", |(name, ..)| name);
    ui.horizontal(|ui| {
        ui.label("城市");
        egui::ComboBox::from_id_salt("city").width(140.0).selected_text(current).show_ui(ui, |ui| {
            for (name, lat, lon) in CITIES {
                if ui.selectable_label(name == current, name).clicked() {
                    (c.latitude, c.longitude) = (lat, lon);
                }
            }
        });
    });
    ui.horizontal(|ui| {
        ui.label("纬度");
        ui.add(egui::DragValue::new(&mut c.latitude).range(-90.0..=90.0).speed(0.1).max_decimals(2));
        ui.add_space(8.0);
        ui.label("经度");
        ui.add(egui::DragValue::new(&mut c.longitude).range(-180.0..=180.0).speed(0.1).max_decimals(2));
    });
}

fn slider(
    ui: &mut Ui,
    name: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    step: f64,
    show: impl Fn(f64) -> String,
) -> Response {
    ui.horizontal(|ui| {
        ui.label(name);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.allocate_ui_with_layout(vec2(72.0, 30.0), Layout::right_to_left(Align::Center), |ui| {
                ui.set_min_width(72.0);
                ui.label(show(*value as f64));
            });
            ui.spacing_mut().slider_width = ui.available_width();
            ui.add(egui::Slider::new(value, range).step_by(step).show_value(false))
        })
        .inner
    })
    .inner
}

fn time_slider(ui: &mut Ui, name: &str, minutes: &mut u32) {
    slider(ui, name, minutes, 0..=1430, 10.0, clock);
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(13.0).color(MUTED)).wrap());
}

/// 休息时长：整分钟显示“N 分钟”，否则“N 秒”或“M 分 S 秒”。
fn seconds(v: u32) -> String {
    match (v / 60, v % 60) {
        (0, s) => format!("{s} 秒"),
        (m, 0) => format!("{m} 分钟"),
        (m, s) => format!("{m} 分 {s} 秒"),
    }
}

fn switch_row(ui: &mut Ui, text: &str, on: &mut bool) -> bool {
    ui.horizontal(|ui| {
        ui.label(text);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| switch(ui, on, text)).inner
    })
    .inner
}

fn switch(ui: &mut Ui, on: &mut bool, name: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(46.0, 26.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *on = !*on;
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, name));
    let t = ui.ctx().animate_bool(response.id, *on);
    let x = egui::lerp(rect.left() + 13.0..=rect.right() - 13.0, t);
    let fill = if *on { AMBER } else { Color32::from_rgb(0x8A, 0x95, 0xA5) };
    ui.painter().rect_filled(rect, 13.0, fill);
    ui.painter().circle_filled(pos2(x, rect.center().y), 9.5, Color32::WHITE);
    focus_ring(ui, &response, rect.expand(3.0));
    response.clicked()
}

fn focus_ring(ui: &Ui, response: &Response, rect: Rect) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 6.0, stroke(2.0, AMBER), StrokeKind::Inside);
    }
}

/// 地平线上的半个太阳。
fn logo(p: &Painter, c: Pos2) {
    let clip = Rect::from_min_max(pos2(c.x - 30.0, c.y - 30.0), pos2(c.x + 30.0, c.y + 6.0));
    p.with_clip_rect(clip).circle_filled(c - vec2(0.0, 1.0), 15.0, AMBER);
    p.hline(c.x - 21.0..=c.x + 21.0, c.y + 10.5, stroke(3.0, BODY));
    p.hline(c.x - 13.0..=c.x + 13.0, c.y + 17.5, stroke(3.0, BODY));
}

fn section_icon(p: &Painter, c: Pos2, id: Section) {
    let line = stroke(1.8, INK);
    match id {
        Section::Color => {
            // 冷暖两半的圆。
            p.circle_filled(c, 11.0, tint(Setting { kelvin: 2700, brightness: 100 }));
            let right = Rect::from_min_max(pos2(c.x, c.y - 12.0), c + vec2(12.0, 12.0));
            p.with_clip_rect(right.intersect(p.clip_rect())).circle_filled(c, 11.0, Color32::WHITE);
            p.circle_stroke(c, 11.0, line);
            p.vline(c.x, c.y - 11.0..=c.y + 11.0, line);
        }
        Section::Brightness => {
            p.circle_stroke(c, 5.0, line);
            for i in 0..8 {
                let d = egui::Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                p.line_segment([c + d * 8.5, c + d * 12.0], line);
            }
        }
        Section::Sleep => {
            // 月牙：大圆减去右上方的小圆，沿两段圆弧描边。
            let arc = |center: Pos2, radius: f32, from: f32, to: f32| {
                (0..=24).map(move |i| {
                    let degrees = egui::lerp(from..=to, i as f32 / 24.0);
                    center + egui::Vec2::angled(degrees.to_radians()) * radius
                })
            };
            let offset = vec2(6.0, -4.0);
            let axis = offset.angle().to_degrees();
            // 分两段画：闭合折线会在尖角处画出长刺。
            p.add(Shape::line(arc(c, 11.0, axis + 54.5, axis + 305.5).collect(), line));
            p.add(Shape::line(arc(c + offset, 9.0, axis - 95.3, axis - 264.7).collect(), line));
        }
        Section::Rest => {
            // 钟面。
            p.circle_stroke(c, 11.0, line);
            p.line_segment([c, c + vec2(0.0, -7.0)], line);
            p.line_segment([c, c + vec2(5.0, 0.0)], line);
        }
        Section::Location => {
            let top = c - vec2(0.0, 3.0);
            let mut points: Vec<Pos2> = (0..=24)
                .map(|i| top + egui::Vec2::angled((150.0 + i as f32 * 10.0f32).to_radians()) * 8.5)
                .collect();
            points.push(c + vec2(0.0, 12.0));
            p.add(Shape::closed_line(points, line));
            p.circle_stroke(top, 3.0, line);
        }
        Section::Settings => {
            for (y, knob) in [(-7.0, 4.0), (0.0, -4.0), (7.0, 2.0)] {
                p.hline(c.x - 11.0..=c.x + 11.0, c.y + y, line);
                p.circle(c + vec2(knob, y), 3.0, BODY, line);
            }
        }
    }
}

fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}
