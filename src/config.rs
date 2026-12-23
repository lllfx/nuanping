//! 用户设置，保存为 JSON。

use crate::color::{Setting, MAX_KELVIN, MIN_BRIGHTNESS, MIN_KELVIN};
use crate::rest::RestConfig;
use crate::schedule::Phase;
use crate::shortcut::Shortcuts;
use crate::store::data_dir;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use std::{fs, io};

/// 设置窗口色温滑块的范围；快捷键调色温也不越过它，否则打开设置窗口时会被滑块改回去。
pub const DAY_NIGHT_KELVIN: RangeInclusive<u32> = 2000..=6500;
pub const SLEEP_KELVIN: RangeInclusive<u32> = 1700..=4500;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    Auto,
    AlwaysDay,
    AlwaysNight,
}

impl Mode {
    /// 自动 → 始终白天 → 始终夜晚 → 自动。
    pub fn next(self) -> Mode {
        match self {
            Mode::Auto => Mode::AlwaysDay,
            Mode::AlwaysDay => Mode::AlwaysNight,
            Mode::AlwaysNight => Mode::Auto,
        }
    }
}

/// 白天和夜晚怎么划分。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum DaySource {
    Clock,
    Sun,
}

/// 用什么方式改变屏幕颜色。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Method {
    /// 系统全屏颜色效果（Magnification API）：范围不受限。
    Filter,
    /// 显卡 gamma 表：截图不变色，但范围受限。
    Gamma,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub mode: Mode,
    pub day: Setting,
    pub night: Setting,
    pub sleep_enabled: bool,
    pub sleep: Setting,
    /// 以下时间都是当天 0 点起的分钟数。
    pub bedtime: u32,
    pub wake: u32,
    pub source: DaySource,
    pub day_start: u32,
    pub night_start: u32,
    pub latitude: f64,
    pub longitude: f64,
    /// 过渡时长（分钟）：白天用在白天开始，夜晚用在夜晚开始，睡眠用在入睡和起床。
    pub day_transition: u32,
    pub night_transition: u32,
    pub sleep_transition: u32,
    pub method: Method,
    pub shortcuts: Shortcuts,
    pub rest: RestConfig,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: true,
            mode: Mode::Auto,
            day: PRESETS[0].day,
            night: PRESETS[0].night,
            sleep_enabled: false,
            sleep: Setting { kelvin: 2700, brightness: 60 },
            bedtime: 23 * 60,
            wake: 6 * 60 + 30,
            source: DaySource::Clock,
            day_start: 7 * 60,
            night_start: 19 * 60,
            latitude: CITIES[0].1,
            longitude: CITIES[0].2,
            day_transition: 40,
            night_transition: 40,
            sleep_transition: 40,
            method: Method::Filter,
            shortcuts: Shortcuts::default(),
            rest: RestConfig::default(),
        }
    }
}

pub struct Preset {
    pub name: &'static str,
    pub hint: &'static str,
    pub day: Setting,
    pub night: Setting,
}

const fn s(kelvin: u32, brightness: u32) -> Setting {
    Setting { kelvin, brightness }
}

pub const PRESETS: [Preset; 5] = [
    Preset {
        name: "日常", hint: "白天接近原色，晚上变暖", day: s(6000, 95), night: s(4000, 85)
    },
    Preset { name: "阅读", hint: "全天偏暖，像纸张", day: s(5000, 90), night: s(3600, 80) },
    Preset { name: "写代码", hint: "略暗，长时间盯屏", day: s(5500, 85), night: s(3800, 75) },
    Preset { name: "看电影", hint: "尽量保留原本的颜色", day: s(6500, 100), night: s(5000, 90) },
    Preset { name: "深夜", hint: "很暖很暗，准备休息", day: s(4000, 80), night: s(2700, 60) },
];

/// 城市名、纬度、经度。
pub const CITIES: [(&str, f64, f64); 14] = [
    ("洛杉矶", 34.05, -118.24),
    ("旧金山", 37.77, -122.42),
    ("西雅图", 47.61, -122.33),
    ("芝加哥", 41.88, -87.63),
    ("纽约", 40.71, -74.01),
    ("北京", 39.90, 116.41),
    ("上海", 31.23, 121.47),
    ("深圳", 22.54, 114.06),
    ("香港", 22.32, 114.17),
    ("台北", 25.03, 121.57),
    ("东京", 35.68, 139.69),
    ("新加坡", 1.35, 103.82),
    ("伦敦", 51.51, -0.13),
    ("悉尼", -33.87, 151.21),
];

impl Config {
    pub fn load() -> Self {
        fs::read_to_string(data_dir().join("config.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Config>(&text).ok())
            .unwrap_or_default()
            .sanitized()
    }

    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(data_dir())?;
        // 先写临时文件再改名，断电也不会留下半个配置。
        let tmp = data_dir().join("config.json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        fs::rename(tmp, data_dir().join("config.json"))
    }

    /// 手改配置文件也不能让屏幕黑到看不见。
    pub fn sanitized(mut self) -> Self {
        for v in [&mut self.day, &mut self.night, &mut self.sleep] {
            v.kelvin = v.kelvin.clamp(MIN_KELVIN, MAX_KELVIN);
            v.brightness = v.brightness.clamp(MIN_BRIGHTNESS, 100);
        }
        for t in [&mut self.bedtime, &mut self.wake, &mut self.day_start, &mut self.night_start] {
            *t = (*t).min(1439);
        }
        self.rest = self.rest.sanitized();
        self.latitude = self.latitude.clamp(-90.0, 90.0);
        self.longitude = self.longitude.clamp(-180.0, 180.0);
        for t in [&mut self.day_transition, &mut self.night_transition, &mut self.sleep_transition] {
            *t = (*t).clamp(1, 180);
        }
        self
    }

    fn phase_setting(&mut self, phase: Phase) -> &mut Setting {
        match phase {
            Phase::Day => &mut self.day,
            Phase::Night => &mut self.night,
            Phase::Sleep => &mut self.sleep,
        }
    }

    /// 调整当前时段的亮度。
    pub fn nudge_brightness(&mut self, phase: Phase, delta: i32) {
        let s = self.phase_setting(phase);
        s.brightness = (s.brightness as i32 + delta).clamp(MIN_BRIGHTNESS as i32, 100) as u32;
    }

    /// 调整当前时段的色温，夹在该时段滑块的范围内。
    pub fn nudge_kelvin(&mut self, phase: Phase, delta: i32) {
        let range = if phase == Phase::Sleep { SLEEP_KELVIN } else { DAY_NIGHT_KELVIN };
        let s = self.phase_setting(phase);
        s.kelvin = (s.kelvin as i32 + delta).clamp(*range.start() as i32, *range.end() as i32) as u32;
    }

    pub fn preset(&self) -> Option<usize> {
        PRESETS.iter().position(|p| p.day == self.day && p.night == self.night)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_or_partial_files_still_load() {
        let c: Config = serde_json::from_str(r#"{"enabled":false,"unknown":1}"#).unwrap();
        assert!(!c.enabled);
        assert_eq!(c.day, Config::default().day);
        let text = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), c);
    }

    #[test]
    fn old_config_keeps_settings() {
        let text = r#"{"hotkeys":false,"transition_minutes":60,"night":{"kelvin":4400,"brightness":85}}"#;
        let c: Config = serde_json::from_str(text).unwrap();
        assert_eq!(c.night, Setting { kelvin: 4400, brightness: 85 });
        assert_eq!(c.shortcuts, Shortcuts::default());
    }

    #[test]
    fn kelvin_nudge_stays_in_slider_range() {
        let mut c = Config::default();
        c.night.kelvin = 6300;
        c.nudge_kelvin(Phase::Night, 500);
        assert_eq!(c.night.kelvin, 6500);
        c.sleep.kelvin = 1900;
        c.nudge_kelvin(Phase::Sleep, -500);
        assert_eq!(c.sleep.kelvin, 1700);
        c.day.kelvin = 2200;
        c.nudge_kelvin(Phase::Day, -500);
        assert_eq!(c.day.kelvin, 2000);
    }

    #[test]
    fn brightness_nudge_stays_in_range() {
        let mut c = Config::default();
        c.day.brightness = 98;
        c.nudge_brightness(Phase::Day, 5);
        assert_eq!(c.day.brightness, 100);
        c.sleep.brightness = MIN_BRIGHTNESS + 2;
        c.nudge_brightness(Phase::Sleep, -5);
        assert_eq!(c.sleep.brightness, MIN_BRIGHTNESS);
    }

    #[test]
    fn mode_cycles() {
        assert_eq!(Mode::Auto.next(), Mode::AlwaysDay);
        assert_eq!(Mode::AlwaysDay.next(), Mode::AlwaysNight);
        assert_eq!(Mode::AlwaysNight.next(), Mode::Auto);
    }

    #[test]
    fn unsafe_values_are_clamped() {
        let mut c = Config::default();
        c.night = Setting { kelvin: 1, brightness: 0 };
        let c = c.sanitized();
        assert_eq!(c.night, Setting { kelvin: MIN_KELVIN, brightness: MIN_BRIGHTNESS });
    }
}
