//! 与平台无关的控制逻辑：应用、读回验证、被重置后重新应用、退出时恢复。

use crate::color::{Ramp, Setting};
use std::collections::BTreeMap;

pub trait Backend {
    fn displays(&self) -> Vec<String>;
    fn get(&self, display: &str) -> Option<Ramp>;
    /// 返回值不可信（Windows 会静默失败），调用方必须读回验证。
    fn set(&self, display: &str, ramp: &Ramp);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    /// 完全按设定生效。
    Exact,
    /// 系统拒绝了原设定，改用了更温和的版本。
    Limited,
    /// 这块显示器调不了。
    Failed,
}

pub type Originals = BTreeMap<String, Ramp>;

pub struct Controller<B: Backend> {
    backend: B,
    setting: Setting,
    originals: Originals,
    active: BTreeMap<String, (Status, Option<Ramp>)>,
}

impl<B: Backend> Controller<B> {
    /// `originals` 是上次异常退出时留下的原始曲线，正常情况下为空。
    pub fn new(backend: B, setting: Setting, originals: Originals) -> Self {
        Self { backend, setting, originals, active: BTreeMap::new() }
    }

    /// 换一个设定，下次 tick 时生效。
    pub fn set_setting(&mut self, setting: Setting) {
        if setting != self.setting {
            self.setting = setting;
            for (_, target) in self.active.values_mut() {
                *target = None;
            }
        }
    }

    /// 是否所有显示器都完全按设定生效。
    pub fn all_exact(&self) -> bool {
        !self.active.is_empty() && self.active.values().all(|(s, _)| *s == Status::Exact)
    }

    /// 检查所有显示器，必要时（重新）应用。返回状态有变化的显示器。
    /// `save` 会在改动新显示器之前被调用，用来把原始曲线落盘。
    pub fn tick(&mut self, mut save: impl FnMut(&Originals)) -> Vec<(String, Status)> {
        let mut changes = Vec::new();
        for name in self.backend.displays() {
            let current = self.backend.get(&name);
            if let (Some(now), Some((_, Some(target)))) = (&current, self.active.get(&name)) {
                if now.close_to(target) {
                    continue;
                }
            }
            let (status, target) = match current {
                None => (Status::Failed, None),
                Some(now) => {
                    if !self.originals.contains_key(&name) {
                        let original = if now.looks_valid() { now } else { Ramp::identity() };
                        self.originals.insert(name.clone(), original);
                        save(&self.originals);
                    }
                    self.apply(&name)
                }
            };
            let old = self.active.insert(name.clone(), (status, target));
            if old.map(|(s, _)| s) != Some(status) {
                changes.push((name, status));
            }
        }
        changes
    }

    fn apply(&self, name: &str) -> (Status, Option<Ramp>) {
        let original = &self.originals[name];
        for (gains, status) in
            [(self.setting.gains(), Status::Exact), (self.setting.safe_gains(), Status::Limited)]
        {
            let ramp = original.with_gains(gains);
            if set_verified(&self.backend, name, &ramp) {
                return (status, Some(ramp));
            }
        }
        (Status::Failed, None)
    }

    /// 恢复所有当前连接的显示器。返回没能恢复的显示器。
    pub fn restore(&self) -> Vec<String> {
        restore(&self.backend, &self.originals)
    }
}

/// 有记录就恢复成记录的曲线，没有记录就恢复成系统默认的直线。
pub fn restore(backend: &impl Backend, originals: &Originals) -> Vec<String> {
    let identity = Ramp::identity();
    backend
        .displays()
        .into_iter()
        // 读不出曲线的显示器从来没被改动过，不算恢复失败。
        .filter(|name| backend.get(name).is_some())
        .filter(|name| {
            let original = originals.get(name).unwrap_or(&identity);
            !set_verified(backend, name, original) && !set_verified(backend, name, &identity)
        })
        .collect()
}

fn set_verified(backend: &impl Backend, name: &str, ramp: &Ramp) -> bool {
    backend.set(name, ramp);
    backend.get(name).is_some_and(|now| now.close_to(ramp))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// 模拟 Windows：曲线太低时静默拒绝。
    struct Fake {
        ramps: RefCell<BTreeMap<String, Ramp>>,
        strict: bool,
        broken: bool,
        writes: Cell<usize>,
    }

    impl Fake {
        fn new(names: &[&str], strict: bool) -> Self {
            let ramps = names.iter().map(|n| (n.to_string(), Ramp::identity())).collect();
            Fake { ramps: RefCell::new(ramps), strict, broken: false, writes: Cell::new(0) }
        }
        fn plug(&self, name: &str) {
            self.ramps.borrow_mut().insert(name.into(), Ramp::identity());
        }
    }

    impl Backend for &Fake {
        fn displays(&self) -> Vec<String> {
            self.ramps.borrow().keys().cloned().collect()
        }
        fn get(&self, d: &str) -> Option<Ramp> {
            self.ramps.borrow().get(d).cloned()
        }
        fn set(&self, d: &str, ramp: &Ramp) {
            self.writes.set(self.writes.get() + 1);
            let too_low = ramp
                .0
                .iter()
                .any(|c| c.iter().enumerate().any(|(i, v)| (*v as i64) < i as i64 * 257 - 32768));
            if self.broken || (self.strict && too_low) {
                return;
            }
            self.ramps.borrow_mut().insert(d.into(), ramp.clone());
        }
    }

    const WARM: Setting = Setting { kelvin: 4500, brightness: 80 };
    const EXTREME: Setting = Setting { kelvin: 2000, brightness: 30 };

    #[test]
    fn applies_then_stays_quiet_then_restores() {
        let fake = Fake::new(&["A", "B"], true);
        let mut c = Controller::new(&fake, WARM, Originals::new());
        assert_eq!(c.tick(|_| ()).len(), 2);
        let writes = fake.writes.get();
        assert!(c.tick(|_| ()).is_empty());
        assert_eq!(fake.writes.get(), writes, "没有变化时不应重复写入");
        assert!(c.restore().is_empty());
        assert!(fake.ramps.borrow().values().all(|r| *r == Ramp::identity()));
    }

    #[test]
    fn changing_setting_does_not_stack() {
        let fake = Fake::new(&["A"], false);
        let mut c = Controller::new(&fake, EXTREME, Originals::new());
        c.tick(|_| ());
        c.set_setting(WARM);
        c.tick(|_| ());
        let expected = Ramp::identity().with_gains(WARM.gains());
        assert_eq!(fake.ramps.borrow()["A"], expected);
        assert!(c.all_exact());
    }

    #[test]
    fn silent_rejection_falls_back() {
        let fake = Fake::new(&["A"], true);
        let mut c = Controller::new(&fake, EXTREME, Originals::new());
        assert_eq!(c.tick(|_| ()), vec![("A".to_string(), Status::Limited)]);
        assert!(!fake.ramps.borrow()["A"].close_to(&Ramp::identity()));
    }

    #[test]
    fn extreme_setting_is_exact_when_unlocked() {
        let fake = Fake::new(&["A"], false);
        let mut c = Controller::new(&fake, EXTREME, Originals::new());
        assert_eq!(c.tick(|_| ()), vec![("A".to_string(), Status::Exact)]);
    }

    #[test]
    fn reapplies_after_reset_and_handles_hotplug() {
        let fake = Fake::new(&["A"], true);
        let mut c = Controller::new(&fake, WARM, Originals::new());
        c.tick(|_| ());
        let warm = fake.ramps.borrow()["A"].clone();
        fake.plug("A"); // 系统把曲线重置了
        fake.plug("B"); // 又插上一块显示器
        assert_eq!(c.tick(|_| ()), vec![("B".to_string(), Status::Exact)]);
        assert!(fake.ramps.borrow().values().all(|r| r.close_to(&warm)));
    }

    #[test]
    fn originals_are_saved_before_any_write() {
        let fake = Fake::new(&["A"], true);
        let mut c = Controller::new(&fake, WARM, Originals::new());
        let mut saved = false;
        c.tick(|o| {
            assert_eq!(fake.writes.get(), 0);
            assert_eq!(o["A"], Ramp::identity());
            saved = true;
        });
        assert!(saved);
    }

    #[test]
    fn crash_recovery_does_not_stack_tint() {
        let fake = Fake::new(&["A"], true);
        let mut originals = Originals::new();
        Controller::new(&fake, WARM, Originals::new()).tick(|o| originals = o.clone());
        let once = fake.ramps.borrow()["A"].clone();
        // 进程被强杀，屏幕还是暖色；新进程带着落盘的原始曲线启动。
        let mut c = Controller::new(&fake, WARM, originals);
        c.tick(|_| ());
        assert!(fake.ramps.borrow()["A"].close_to(&once));
        c.restore();
        assert_eq!(fake.ramps.borrow()["A"], Ramp::identity());
    }

    #[test]
    fn unreadable_display_is_not_a_restore_failure() {
        struct Unreadable;
        impl Backend for Unreadable {
            fn displays(&self) -> Vec<String> {
                vec!["A".into()]
            }
            fn get(&self, _: &str) -> Option<Ramp> {
                None
            }
            fn set(&self, _: &str, _: &Ramp) {}
        }
        let mut c = Controller::new(Unreadable, WARM, Originals::new());
        assert_eq!(c.tick(|_| ()), vec![("A".to_string(), Status::Failed)]);
        assert!(c.restore().is_empty());
    }

    #[test]
    fn unsupported_display_is_reported_once() {
        let mut fake = Fake::new(&["A"], true);
        fake.broken = true;
        let mut c = Controller::new(&fake, WARM, Originals::new());
        assert_eq!(c.tick(|_| ()), vec![("A".to_string(), Status::Failed)]);
        assert!(c.tick(|_| ()).is_empty());
    }
}
