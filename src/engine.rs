//! 后台线程：按设置和时间驱动屏幕颜色，与窗口是否打开无关。

use crate::color::{Setting, NEUTRAL_KELVIN};
use crate::config::{Config, Method};
use crate::controller::{self, Controller};
use crate::schedule::{self, Phase};
use crate::store::Store;
use crate::win::{self, Filter, Gdi};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub setting: Setting,
    pub phase: Phase,
    pub problem: Option<String>,
}

pub struct State {
    pub config: Config,
    /// 拖动滑块时临时显示的效果。
    pub preview: Option<(Setting, Instant)>,
    pub status: Status,
    quit: bool,
}

pub struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    pub fn new(config: Config) -> Arc<Self> {
        let status = Status { setting: Setting::NEUTRAL, phase: Phase::Day, problem: None };
        Arc::new(Shared {
            state: Mutex::new(State { config, preview: None, status, quit: false }),
            wake: Condvar::new(),
        })
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 修改设置并保存，立即生效。
    pub fn update(&self, change: impl FnOnce(&mut Config)) {
        let config = {
            let mut state = self.lock();
            change(&mut state.config);
            state.config.clone()
        };
        self.wake.notify_all();
        let _ = config.save();
    }

    pub fn notify(&self) {
        self.wake.notify_all();
    }

    pub fn quit(&self) {
        self.lock().quit = true;
        self.wake.notify_all();
    }
}

/// 当前正在使用的调色方式。
enum Output {
    None,
    Filter(Filter),
    Gamma(Controller<Gdi>),
}

impl Output {
    fn open(method: Method, store: &Store) -> (Output, Option<String>) {
        let gamma = || Output::Gamma(Controller::new(Gdi, Setting::NEUTRAL, store.load()));
        match method {
            Method::Gamma => (gamma(), None),
            Method::Filter => match Filter::open() {
                Some(filter) => (Output::Filter(filter), None),
                None => (gamma(), Some("系统滤镜不可用，已改用显卡调色".into())),
            },
        }
    }

    fn apply(&mut self, setting: Setting, store: &Store) -> Option<String> {
        match self {
            Output::None => None,
            Output::Filter(filter) => (!filter.apply(setting.gains())).then(|| "系统拒绝了颜色滤镜".into()),
            Output::Gamma(controller) => {
                controller.set_setting(setting);
                controller.tick(|originals| {
                    let _ = store.save(originals);
                });
                (!controller.all_exact()).then(|| "显卡限制了范围，当前效果比设定的弱".into())
            }
        }
    }

    fn close(self, store: &Store) {
        // Filter 在释放时自动复原。
        if let Output::Gamma(controller) = self {
            if controller.restore().is_empty() {
                store.clear();
            }
        }
    }
}

pub fn spawn(shared: Arc<Shared>) -> JoinHandle<()> {
    thread::spawn(move || run(&shared))
}

fn run(shared: &Shared) {
    let store = Store::default_location();
    // 上次用 gamma 时被强杀，先把屏幕恢复干净。
    let leftovers = store.load();
    if !leftovers.is_empty() && controller::restore(&Gdi, &leftovers).is_empty() {
        store.clear();
    }

    let mut output = Output::None;
    let mut method = None;
    let mut fallback = None;
    // 当前显示的值：色温用 mired，变化看起来更均匀。
    let mut mired = 1e6 / NEUTRAL_KELVIN as f64;
    let mut brightness = 100.0;

    loop {
        let (config, preview, quit) = {
            let mut state = shared.lock();
            if state.preview.is_some_and(|(_, until)| until <= Instant::now()) {
                state.preview = None;
            }
            (state.config.clone(), state.preview, state.quit)
        };
        let (scheduled, phase) = schedule::target(&config, win::now());
        let active = config.enabled && !quit;
        let goal = match preview {
            Some((setting, _)) if !quit => setting,
            _ if active => scheduled,
            _ => Setting::NEUTRAL,
        };

        // 渐变，避免画面突然跳变。
        let (goal_mired, goal_brightness) = (1e6 / goal.kelvin as f64, goal.brightness as f64);
        let arrived = (goal_mired - mired).abs() < 0.5 && (goal_brightness - brightness).abs() < 0.5;
        if arrived {
            (mired, brightness) = (goal_mired, goal_brightness);
        } else {
            mired += (goal_mired - mired) * 0.25;
            brightness += (goal_brightness - brightness) * 0.25;
        }
        let shown = Setting { kelvin: (1e6 / mired).round() as u32, brightness: brightness.round() as u32 };

        let idle = arrived && !active && preview.is_none();
        if idle || method.is_some_and(|m| m != config.method) {
            std::mem::replace(&mut output, Output::None).close(&store);
            method = None;
            fallback = None;
        }
        if !idle && method.is_none() {
            (output, fallback) = Output::open(config.method, &store);
            method = Some(config.method);
        }
        let problem = output.apply(shown, &store).or_else(|| fallback.clone());

        let mut state = shared.lock();
        state.status = Status { setting: shown, phase, problem };
        if quit && idle {
            return;
        }
        // 渐变时约 30 帧；平时每 2 秒检查一次时间和显示器变化。
        let pause = Duration::from_millis(if arrived { 2000 } else { 33 });
        let until_preview_ends =
            state.preview.map(|(_, until)| until.saturating_duration_since(Instant::now())).unwrap_or(pause);
        // 上面计算期间如果设置又变了，不能睡过去。
        let changed = state.config != config || state.quit != quit || state.preview != preview;
        if !changed || !arrived {
            drop(shared.wake.wait_timeout(state, pause.min(until_preview_ends)));
        }
    }
}
