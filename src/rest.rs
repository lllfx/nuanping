//! 休息提醒计时。纯逻辑：时间、是否离开、是否全屏都由调用方传入。

use serde::{Deserialize, Serialize};

/// 休息前多少秒弹出预告。
pub const WARNING_SECONDS: u64 = 30;
/// 多久没有键盘鼠标输入算离开电脑（离开就算休息过了）。
pub const AWAY_SECONDS: u64 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestConfig {
    pub enabled: bool,
    pub work_minutes: u32,
    pub rest_seconds: u32,
    pub postpone_minutes: u32,
}

impl Default for RestConfig {
    fn default() -> Self {
        RestConfig { enabled: false, work_minutes: 20, rest_seconds: 20, postpone_minutes: 3 }
    }
}

impl RestConfig {
    pub fn sanitized(mut self) -> Self {
        self.work_minutes = self.work_minutes.clamp(5, 120);
        self.rest_seconds = self.rest_seconds.clamp(10, 900);
        self.postpone_minutes = self.postpone_minutes.clamp(1, 15);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// 休息提醒关闭。
    Off,
    Working {
        elapsed: u64,
    },
    Warning {
        remaining: u64,
    },
    /// `then_off`：提醒关闭时手动“立即休息”，结束后回到关闭。
    Resting {
        remaining: u64,
        then_off: bool,
    },
}

/// 一次推进：过了多少秒、多久没有输入、前台是否全屏。
#[derive(Clone, Copy, Debug)]
pub struct Tick {
    pub seconds: u64,
    pub idle_seconds: u64,
    pub fullscreen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer {
    pub state: State,
    pub paused: bool,
}

impl Timer {
    pub fn new(config: &RestConfig) -> Self {
        let state = if config.enabled { State::Working { elapsed: 0 } } else { State::Off };
        Timer { state, paused: false }
    }

    /// `tick.seconds` 是距上次推进的真实秒数；一次隔了很久（电脑睡眠）也算离开过。
    pub fn tick(&mut self, config: &RestConfig, tick: Tick) {
        // 暂停只冻结工作计时；已经出现的预告和休息照常倒数、照常结束。
        if self.paused && matches!(self.state, State::Working { .. }) {
            return;
        }
        let away = tick.idle_seconds >= AWAY_SECONDS || tick.seconds >= AWAY_SECONDS;
        let due = (config.work_minutes as u64 * 60).saturating_sub(WARNING_SECONDS);
        self.state = match self.state {
            State::Off => State::Off,
            State::Working { .. } | State::Warning { .. } if away => State::Working { elapsed: 0 },
            // 预告期间进入全屏：先不休息，全屏结束后重新预告。
            State::Warning { .. } if tick.fullscreen => State::Working { elapsed: due },
            State::Working { elapsed } => {
                let elapsed = elapsed + tick.seconds;
                if elapsed >= due && !tick.fullscreen {
                    State::Warning { remaining: WARNING_SECONDS }
                } else {
                    State::Working { elapsed }
                }
            }
            State::Warning { remaining } if tick.seconds >= remaining => {
                State::Resting { remaining: config.rest_seconds as u64, then_off: false }
            }
            State::Warning { remaining } => State::Warning { remaining: remaining - tick.seconds },
            State::Resting { remaining, then_off } if tick.seconds >= remaining => self.after_rest(then_off),
            State::Resting { remaining, then_off } => {
                State::Resting { remaining: remaining - tick.seconds, then_off }
            }
        };
    }

    fn after_rest(&self, then_off: bool) -> State {
        if then_off {
            State::Off
        } else {
            State::Working { elapsed: 0 }
        }
    }

    /// 推迟：回到工作，再过“推迟时长”就到点。
    pub fn postpone(&mut self, config: &RestConfig) {
        self.state = match self.state {
            State::Resting { then_off: true, .. } => State::Off,
            State::Off => State::Off,
            _ => {
                let work = config.work_minutes.saturating_sub(config.postpone_minutes) as u64 * 60;
                State::Working { elapsed: work }
            }
        };
    }

    pub fn skip(&mut self, _config: &RestConfig) {
        self.state = match self.state {
            State::Resting { then_off, .. } => self.after_rest(then_off),
            State::Off => State::Off,
            _ => State::Working { elapsed: 0 },
        };
    }

    /// 立即休息；提醒关闭时也可以用，结束后回到关闭。
    pub fn rest_now(&mut self, config: &RestConfig) {
        let then_off = matches!(self.state, State::Off | State::Resting { then_off: true, .. });
        self.state = State::Resting { remaining: config.rest_seconds as u64, then_off };
        self.paused = false;
    }

    /// 暂停或恢复计时；提醒关闭时什么也不做。
    pub fn toggle_pause(&mut self) {
        if !matches!(self.state, State::Off | State::Resting { then_off: true, .. }) {
            self.paused = !self.paused;
        }
    }

    /// 休息提醒开关变化时调用。
    pub fn sync(&mut self, config: &RestConfig) {
        match (config.enabled, self.state) {
            (true, State::Off) => self.state = State::Working { elapsed: 0 },
            (true, State::Resting { remaining, then_off: true }) => {
                self.state = State::Resting { remaining, then_off: false }
            }
            (false, State::Resting { then_off: true, .. }) | (false, State::Off) => {}
            (false, _) => {
                self.state = State::Off;
                self.paused = false;
            }
            _ => {}
        }
    }

    /// 托盘提示里的一行；提醒关闭时没有。
    pub fn summary(&self, config: &RestConfig) -> Option<String> {
        if !config.enabled {
            return None;
        }
        if self.paused {
            return Some("休息计时已暂停".into());
        }
        Some(match self.state {
            State::Off => return None,
            State::Working { elapsed } => {
                let left = (config.work_minutes as u64 * 60).saturating_sub(elapsed);
                format!("{} 分钟后休息", left.div_ceil(60))
            }
            State::Warning { .. } => "即将休息".into(),
            State::Resting { .. } => "休息中".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> RestConfig {
        RestConfig { enabled: true, ..RestConfig::default() }
    }

    fn t(seconds: u64) -> Tick {
        Tick { seconds, idle_seconds: 0, fullscreen: false }
    }

    /// 像托盘线程一样每秒推进一次。
    fn run(x: &mut Timer, c: &RestConfig, seconds: u64, fullscreen: bool) {
        for _ in 0..seconds {
            x.tick(c, Tick { seconds: 1, idle_seconds: 0, fullscreen });
        }
    }

    #[test]
    fn warns_30s_before_then_rests_then_restarts() {
        let c = on();
        let mut x = Timer::new(&c);
        run(&mut x, &c, 20 * 60 - 31, false);
        assert!(matches!(x.state, State::Working { .. }));
        x.tick(&c, t(1));
        assert_eq!(x.state, State::Warning { remaining: 30 });
        run(&mut x, &c, 30, false);
        assert_eq!(x.state, State::Resting { remaining: 20, then_off: false });
        run(&mut x, &c, 20, false);
        assert_eq!(x.state, State::Working { elapsed: 0 });
    }

    #[test]
    fn postpone_gives_back_postpone_minutes() {
        let c = on();
        let mut x = Timer::new(&c);
        run(&mut x, &c, 20 * 60 - 30, false);
        x.postpone(&c);
        assert_eq!(x.state, State::Working { elapsed: 17 * 60 });
    }

    #[test]
    fn skip_starts_a_new_work_period() {
        let c = on();
        let mut x = Timer::new(&c);
        run(&mut x, &c, 20 * 60, false);
        x.skip(&c);
        assert_eq!(x.state, State::Working { elapsed: 0 });
    }

    #[test]
    fn away_resets_and_long_gap_counts_as_rest() {
        let c = on();
        let mut x = Timer::new(&c);
        run(&mut x, &c, 15 * 60, false);
        x.tick(&c, Tick { seconds: 3600, idle_seconds: 3600, fullscreen: false });
        assert_eq!(x.state, State::Working { elapsed: 0 });
    }

    #[test]
    fn fullscreen_holds_the_break_until_it_ends() {
        let c = on();
        let mut x = Timer::new(&c);
        run(&mut x, &c, 25 * 60, true);
        assert!(matches!(x.state, State::Working { .. }));
        x.tick(&c, t(1));
        assert_eq!(x.state, State::Warning { remaining: 30 });
    }

    #[test]
    fn paused_timer_does_not_advance() {
        let c = on();
        let mut x = Timer::new(&c);
        x.toggle_pause();
        run(&mut x, &c, 3600, false);
        assert_eq!(x.state, State::Working { elapsed: 0 });
        x.toggle_pause();
        run(&mut x, &c, 60, false);
        assert_eq!(x.state, State::Working { elapsed: 60 });
    }

    #[test]
    fn pause_freezes_only_work_time() {
        let c = on();
        let mut x = Timer::new(&c);
        run(&mut x, &c, 20 * 60 - 30, false);
        x.toggle_pause();
        run(&mut x, &c, 30, false);
        assert_eq!(x.state, State::Resting { remaining: 20, then_off: false });
        run(&mut x, &c, 20, false);
        assert_eq!(x.state, State::Working { elapsed: 0 });
    }

    #[test]
    fn rest_now_clears_pause_and_closes_on_time() {
        let c = on();
        let mut x = Timer::new(&c);
        x.toggle_pause();
        x.rest_now(&c);
        assert!(!x.paused);
        run(&mut x, &c, 20, false);
        assert_eq!(x.state, State::Working { elapsed: 0 });
    }

    #[test]
    fn pause_does_nothing_for_a_manual_rest_while_off() {
        let c = RestConfig::default();
        let mut x = Timer::new(&c);
        x.rest_now(&c);
        x.toggle_pause();
        assert!(!x.paused);
        run(&mut x, &c, 20, false);
        assert_eq!(x.state, State::Off);
    }

    #[test]
    fn a_long_gap_without_idle_still_counts_as_away() {
        let c = on();
        let mut x = Timer::new(&c);
        run(&mut x, &c, 19 * 60, false);
        x.tick(&c, t(8 * 3600));
        assert_eq!(x.state, State::Working { elapsed: 0 });
    }

    #[test]
    fn going_fullscreen_during_the_warning_holds_the_break() {
        let c = on();
        let mut x = Timer::new(&c);
        run(&mut x, &c, 20 * 60 - 30, false);
        assert_eq!(x.state, State::Warning { remaining: 30 });
        x.tick(&c, Tick { seconds: 1, idle_seconds: 0, fullscreen: true });
        assert!(matches!(x.state, State::Working { .. }));
        x.tick(&c, t(1));
        assert_eq!(x.state, State::Warning { remaining: 30 });
    }

    #[test]
    fn rest_now_while_off_returns_to_off() {
        let c = RestConfig::default();
        let mut x = Timer::new(&c);
        assert_eq!(x.state, State::Off);
        x.rest_now(&c);
        assert_eq!(x.state, State::Resting { remaining: 20, then_off: true });
        run(&mut x, &c, 20, false);
        assert_eq!(x.state, State::Off);
        x.rest_now(&c);
        x.skip(&c);
        assert_eq!(x.state, State::Off);
    }

    #[test]
    fn sync_follows_the_switch() {
        let mut x = Timer::new(&RestConfig::default());
        x.sync(&on());
        assert_eq!(x.state, State::Working { elapsed: 0 });
        x.sync(&RestConfig::default());
        assert_eq!(x.state, State::Off);
    }

    #[test]
    fn summary_text() {
        let c = on();
        let mut x = Timer::new(&c);
        run(&mut x, &c, 8 * 60, false);
        assert_eq!(x.summary(&c).as_deref(), Some("12 分钟后休息"));
        x.toggle_pause();
        assert_eq!(x.summary(&c).as_deref(), Some("休息计时已暂停"));
        assert_eq!(Timer::new(&RestConfig::default()).summary(&RestConfig::default()), None);
    }

    #[test]
    fn config_clamps_and_defaults() {
        let c: RestConfig =
            serde_json::from_str(r#"{"enabled":true,"work_minutes":1,"rest_seconds":5000}"#).unwrap();
        let c = c.sanitized();
        assert_eq!((c.work_minutes, c.rest_seconds, c.postpone_minutes), (5, 900, 3));
    }
}
