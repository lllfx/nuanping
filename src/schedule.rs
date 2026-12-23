//! 按时间算出此刻应该是什么色温和亮度。

use crate::color::Setting;
use crate::config::{Config, DaySource, Mode};
use std::f64::consts::PI;

const DAY: f64 = 1440.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Now {
    /// 1 月 1 日为 1。
    pub day_of_year: u32,
    /// 当地时间，0 点起的分钟数。
    pub minutes: f64,
    pub utc_offset_minutes: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Daylight {
    /// 当地时间的日出和日落。
    Normal {
        rise: f64,
        set: f64,
    },
    AlwaysUp,
    AlwaysDown,
}

/// NOAA 简化公式，误差通常在几分钟内。
pub fn sun(latitude: f64, longitude: f64, now: Now) -> Daylight {
    let g = 2.0 * PI / 365.0 * (now.day_of_year as f64 - 0.5);
    let equation = 229.18
        * (0.000075 + 0.001868 * g.cos()
            - 0.032077 * g.sin()
            - 0.014615 * (2.0 * g).cos()
            - 0.040849 * (2.0 * g).sin());
    let declination = 0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos()
        + 0.000907 * (2.0 * g).sin()
        - 0.002697 * (3.0 * g).cos()
        + 0.00148 * (3.0 * g).sin();
    let lat = latitude.clamp(-89.9, 89.9).to_radians();
    let cos_h =
        90.833f64.to_radians().cos() / (lat.cos() * declination.cos()) - lat.tan() * declination.tan();
    if cos_h <= -1.0 {
        return Daylight::AlwaysUp;
    }
    if cos_h >= 1.0 {
        return Daylight::AlwaysDown;
    }
    let half = 4.0 * cos_h.acos().to_degrees();
    let noon = 720.0 - 4.0 * longitude - equation + now.utc_offset_minutes;
    Daylight::Normal { rise: (noon - half).rem_euclid(DAY), set: (noon + half).rem_euclid(DAY) }
}

pub fn daylight(config: &Config, now: Now) -> Daylight {
    match config.source {
        DaySource::Clock => {
            Daylight::Normal { rise: config.day_start as f64, set: config.night_start as f64 }
        }
        DaySource::Sun => sun(config.latitude, config.longitude, now),
    }
}

/// 某一时刻处在 [start, end) 内的程度，0..=1，边界处平滑过渡。支持跨午夜。
/// 起点和终点各用自己的过渡时长，过渡以边界为中心。
fn inside(t: f64, start: f64, end: f64, start_transition: f64, end_transition: f64) -> f64 {
    let length = (end - start).rem_euclid(DAY);
    let x = (t - start).rem_euclid(DAY);
    let value = if x < length {
        (0.5 + x / start_transition).min(0.5 + (length - x) / end_transition)
    } else {
        (0.5 - (x - length) / end_transition).max(0.5 - (DAY - x) / start_transition)
    };
    value.clamp(0.0, 1.0)
}

/// 色温按倒数（mired）混合，人眼看起来更均匀。
fn mix(a: Setting, b: Setting, t: f64) -> Setting {
    let mired = (1.0 - t) / a.kelvin as f64 + t / b.kelvin as f64;
    Setting {
        kelvin: (1.0 / mired).round() as u32,
        brightness: (a.brightness as f64 * (1.0 - t) + b.brightness as f64 * t).round() as u32,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Day,
    Night,
    Sleep,
}

/// 此刻的目标设定，以及它主要属于哪个时段。不考虑总开关。
pub fn target(config: &Config, now: Now) -> (Setting, Phase) {
    let (day_transition, night_transition, sleep_transition) =
        (config.day_transition as f64, config.night_transition as f64, config.sleep_transition as f64);
    let day = match config.mode {
        Mode::AlwaysDay => return (config.day, Phase::Day),
        Mode::AlwaysNight => return (config.night, Phase::Night),
        Mode::Auto => match daylight(config, now) {
            Daylight::AlwaysUp => 1.0,
            Daylight::AlwaysDown => 0.0,
            Daylight::Normal { rise, set } => {
                inside(now.minutes, rise, set, day_transition, night_transition)
            }
        },
    };
    let base = mix(config.night, config.day, day);
    if config.sleep_enabled {
        let sleep = inside(
            now.minutes,
            config.bedtime as f64,
            config.wake as f64,
            sleep_transition,
            sleep_transition,
        );
        if sleep >= 0.5 {
            return (mix(base, config.sleep, sleep), Phase::Sleep);
        }
        let phase = if day >= 0.5 { Phase::Day } else { Phase::Night };
        return (mix(base, config.sleep, sleep), phase);
    }
    (base, if day >= 0.5 { Phase::Day } else { Phase::Night })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: f64) -> Now {
        Now { day_of_year: 172, minutes, utc_offset_minutes: -420.0 }
    }

    #[test]
    fn known_sun_times() {
        // 洛杉矶夏至：约 5:42 日出，20:08 日落（夏令时）。
        let Daylight::Normal { rise, set } = sun(34.05, -118.24, at(0.0)) else { panic!() };
        assert!((rise - 342.0).abs() < 4.0, "{rise}");
        assert!((set - 1208.0).abs() < 4.0, "{set}");
        // 赤道附近全年大约 12 小时出头。
        let n = Now { day_of_year: 80, minutes: 0.0, utc_offset_minutes: 480.0 };
        let Daylight::Normal { rise, set } = sun(1.35, 103.82, n) else { panic!() };
        assert!((set - rise - 727.0).abs() < 4.0);
    }

    #[test]
    fn polar_regions() {
        assert_eq!(sun(80.0, 0.0, at(0.0)), Daylight::AlwaysUp);
        assert_eq!(sun(-80.0, 0.0, at(0.0)), Daylight::AlwaysDown);
    }

    #[test]
    fn day_night_and_transition() {
        let c = Config::default();
        assert_eq!(target(&c, at(720.0)), (c.day, Phase::Day));
        assert_eq!(target(&c, at(60.0)), (c.night, Phase::Night));
        let (middle, _) = target(&c, at(c.night_start as f64));
        assert!(middle.kelvin > c.night.kelvin && middle.kelvin < c.day.kelvin);
    }

    #[test]
    fn sleep_spans_midnight() {
        let c = Config { sleep_enabled: true, ..Config::default() };
        for t in [23.5 * 60.0, 0.0, 180.0] {
            assert_eq!(target(&c, at(t)), (c.sleep, Phase::Sleep), "{t}");
        }
        assert_eq!(target(&c, at(21.0 * 60.0)).1, Phase::Night);
    }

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

    #[test]
    fn no_sudden_jumps_all_day() {
        let c = Config {
            sleep_enabled: true,
            day_transition: 20,
            night_transition: 120,
            sleep_transition: 60,
            ..Config::default()
        };
        let mut last = target(&c, at(0.0)).0;
        for m in 1..=1440 {
            let now = target(&c, at((m % 1440) as f64)).0;
            assert!(now.kelvin.abs_diff(last.kelvin) < 200, "{m}");
            assert!(now.brightness.abs_diff(last.brightness) <= 2, "{m}");
            last = now;
        }
    }
}
