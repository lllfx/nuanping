//! 全局快捷键：动作、组合键的解析和显示、默认表。纯逻辑，不碰系统接口。

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// 可以绑定快捷键的动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    Toggle,
    Brighter,
    Darker,
    /// 色温 +500K。
    Cooler,
    /// 色温 −500K。
    Warmer,
    CycleMode,
    RestNow,
    ToggleRestTimer,
    Quit,
}

impl Action {
    pub const ALL: [Action; 9] = [
        Action::Toggle,
        Action::Brighter,
        Action::Darker,
        Action::Cooler,
        Action::Warmer,
        Action::CycleMode,
        Action::RestNow,
        Action::ToggleRestTimer,
        Action::Quit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Action::Toggle => "暂停 / 恢复调色",
            Action::Brighter => "亮度 +5%",
            Action::Darker => "亮度 −5%",
            Action::Cooler => "色温 +500K",
            Action::Warmer => "色温 −500K",
            Action::CycleMode => "切换 自动/白天/夜晚",
            Action::RestNow => "立即休息",
            Action::ToggleRestTimer => "暂停 / 恢复休息计时",
            Action::Quit => "退出并恢复屏幕",
        }
    }

    /// 配置文件里的名字。
    fn key(self) -> &'static str {
        match self {
            Action::Toggle => "toggle",
            Action::Brighter => "brighter",
            Action::Darker => "darker",
            Action::Cooler => "cooler",
            Action::Warmer => "warmer",
            Action::CycleMode => "cycle_mode",
            Action::RestNow => "rest_now",
            Action::ToggleRestTimer => "toggle_rest_timer",
            Action::Quit => "quit",
        }
    }
}

/// 支持的按键名和 Windows 虚拟键码。
pub const KEYS: &[(&str, u16)] = &[
    ("A", 0x41),
    ("B", 0x42),
    ("C", 0x43),
    ("D", 0x44),
    ("E", 0x45),
    ("F", 0x46),
    ("G", 0x47),
    ("H", 0x48),
    ("I", 0x49),
    ("J", 0x4A),
    ("K", 0x4B),
    ("L", 0x4C),
    ("M", 0x4D),
    ("N", 0x4E),
    ("O", 0x4F),
    ("P", 0x50),
    ("Q", 0x51),
    ("R", 0x52),
    ("S", 0x53),
    ("T", 0x54),
    ("U", 0x55),
    ("V", 0x56),
    ("W", 0x57),
    ("X", 0x58),
    ("Y", 0x59),
    ("Z", 0x5A),
    ("0", 0x30),
    ("1", 0x31),
    ("2", 0x32),
    ("3", 0x33),
    ("4", 0x34),
    ("5", 0x35),
    ("6", 0x36),
    ("7", 0x37),
    ("8", 0x38),
    ("9", 0x39),
    ("F1", 0x70),
    ("F2", 0x71),
    ("F3", 0x72),
    ("F4", 0x73),
    ("F5", 0x74),
    ("F6", 0x75),
    ("F7", 0x76),
    ("F8", 0x77),
    ("F9", 0x78),
    ("F10", 0x79),
    ("F11", 0x7A),
    ("F12", 0x7B),
    ("F13", 0x7C),
    ("F14", 0x7D),
    ("F15", 0x7E),
    ("F16", 0x7F),
    ("F17", 0x80),
    ("F18", 0x81),
    ("F19", 0x82),
    ("F20", 0x83),
    ("F21", 0x84),
    ("F22", 0x85),
    ("F23", 0x86),
    ("F24", 0x87),
    ("Up", 0x26),
    ("Down", 0x28),
    ("Left", 0x25),
    ("Right", 0x27),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Home", 0x24),
    ("End", 0x23),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Space", 0x20),
];

/// 一个组合键，至少带 Ctrl、Alt、Shift 之一。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// `KEYS` 里的按键名。
    pub key: &'static str,
}

impl Shortcut {
    /// 由录入到的修饰键和按键名组成；没有修饰键或按键不受支持时返回 None。
    pub fn from_parts(ctrl: bool, alt: bool, shift: bool, key: &str) -> Option<Shortcut> {
        let key = KEYS.iter().find(|(name, _)| name.eq_ignore_ascii_case(key))?.0;
        (ctrl || alt || shift).then_some(Shortcut { ctrl, alt, shift, key })
    }

    pub fn vk(&self) -> u16 {
        KEYS.iter().find(|(name, _)| *name == self.key).map_or(0, |(_, vk)| *vk)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ParseError;

impl FromStr for Shortcut {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, ParseError> {
        let (mut ctrl, mut alt, mut shift, mut key) = (false, false, false, None);
        for part in text.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                _ if key.is_none() => key = Some(part),
                _ => return Err(ParseError),
            }
        }
        Shortcut::from_parts(ctrl, alt, shift, key.ok_or(ParseError)?).ok_or(ParseError)
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(self.key)
    }
}

/// 每个动作绑定的组合键，`None` 表示未设置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcuts(BTreeMap<Action, Option<Shortcut>>);

impl Default for Shortcuts {
    fn default() -> Self {
        let parse = |text: &str| text.parse().ok();
        let mut map: BTreeMap<_, _> = Action::ALL.iter().map(|a| (*a, None)).collect();
        map.insert(Action::Toggle, parse("Ctrl+Alt+End"));
        map.insert(Action::Brighter, parse("Ctrl+Alt+PageUp"));
        map.insert(Action::Darker, parse("Ctrl+Alt+PageDown"));
        map.insert(Action::Cooler, parse("Ctrl+Alt+Up"));
        map.insert(Action::Warmer, parse("Ctrl+Alt+Down"));
        Shortcuts(map)
    }
}

impl Shortcuts {
    pub fn get(&self, action: Action) -> Option<Shortcut> {
        self.0.get(&action).copied().flatten()
    }

    /// 绑定后，其他动作里相同的组合键会被清掉。
    pub fn assign(&mut self, action: Action, shortcut: Option<Shortcut>) {
        if let Some(s) = shortcut {
            for v in self.0.values_mut() {
                if *v == Some(s) {
                    *v = None;
                }
            }
        }
        self.0.insert(action, shortcut);
    }
}

impl Serialize for Shortcuts {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let map: BTreeMap<&str, Option<String>> =
            Action::ALL.iter().map(|a| (a.key(), self.get(*a).map(|s| s.to_string()))).collect();
        map.serialize(serializer)
    }
}

/// 读不懂的动作名或组合键当作未设置，不让整个配置读取失败。
impl<'de> Deserialize<'de> for Shortcuts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let saved = BTreeMap::<String, Option<String>>::deserialize(deserializer)?;
        let map = Action::ALL
            .iter()
            .map(|a| (*a, saved.get(a.key()).cloned().flatten().and_then(|text| text.parse().ok())))
            .collect();
        Ok(Shortcuts(map))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints_round_trip() {
        let s: Shortcut = "alt+ctrl+pageup".parse().unwrap();
        assert_eq!(s.to_string(), "Ctrl+Alt+PageUp");
        assert_eq!(s.vk(), 0x21);
    }

    #[test]
    fn rejects_bare_keys_and_unknown_names() {
        assert!("PageUp".parse::<Shortcut>().is_err());
        assert!("Ctrl+Alt+Banana".parse::<Shortcut>().is_err());
    }

    #[test]
    fn builds_from_recorded_parts() {
        let s = Shortcut::from_parts(true, false, true, "pagedown").unwrap();
        assert_eq!(s.to_string(), "Ctrl+Shift+PageDown");
        assert!(Shortcut::from_parts(false, false, false, "K").is_none());
        assert!(Shortcut::from_parts(true, true, false, "Escape").is_none());
    }

    #[test]
    fn defaults_match_spec() {
        let d = Shortcuts::default();
        assert_eq!(d.get(Action::Toggle).unwrap().to_string(), "Ctrl+Alt+End");
        assert_eq!(d.get(Action::Brighter).unwrap().to_string(), "Ctrl+Alt+PageUp");
        assert_eq!(d.get(Action::Darker).unwrap().to_string(), "Ctrl+Alt+PageDown");
        assert_eq!(d.get(Action::Cooler).unwrap().to_string(), "Ctrl+Alt+Up");
        assert_eq!(d.get(Action::Warmer).unwrap().to_string(), "Ctrl+Alt+Down");
        for a in [Action::CycleMode, Action::RestNow, Action::ToggleRestTimer, Action::Quit] {
            assert!(d.get(a).is_none(), "{a:?}");
        }
    }

    #[test]
    fn assigning_a_used_combo_clears_the_old_action() {
        let mut d = Shortcuts::default();
        d.assign(Action::Quit, Some("Ctrl+Alt+End".parse().unwrap()));
        assert!(d.get(Action::Toggle).is_none());
        assert_eq!(d.get(Action::Quit).unwrap().to_string(), "Ctrl+Alt+End");
    }

    #[test]
    fn saves_as_readable_strings() {
        let text = serde_json::to_string(&Shortcuts::default()).unwrap();
        assert!(text.contains(r#""toggle":"Ctrl+Alt+End""#), "{text}");
        assert!(text.contains(r#""quit":null"#), "{text}");
        assert_eq!(serde_json::from_str::<Shortcuts>(&text).unwrap(), Shortcuts::default());
    }
}
