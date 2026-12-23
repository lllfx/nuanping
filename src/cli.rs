//! 命令行参数解析。

use crate::color::{Setting, MAX_KELVIN, MIN_BRIGHTNESS, MIN_KELVIN};

pub const USAGE: &str = "\
nuanping-cli - 调节屏幕色温和亮度

用法：
  nuanping-cli <色温> [亮度]   应用设置并保持，按 Ctrl+C 恢复原状
  nuanping-cli off             关闭正在运行的 nuanping，恢复屏幕
  nuanping-cli list            列出显示器及当前状态

例子：
  nuanping-cli 4500 85         色温 4500K，亮度 85%
  nuanping-cli 4500            只调色温

色温 1700-10000（6500 为正常，越小越暖），亮度 20-100（默认 100）。
运行中再执行一次新的数值，会自动替换旧的。";

#[derive(Debug, PartialEq)]
pub enum Command {
    Run(Setting),
    Off,
    List,
    Help,
    Version,
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["-h" | "--help" | "help"] => Ok(Command::Help),
        ["-V" | "--version"] => Ok(Command::Version),
        ["off"] => Ok(Command::Off),
        ["list"] => Ok(Command::List),
        [kelvin] => run(kelvin, "100"),
        [kelvin, brightness] => run(kelvin, brightness),
        _ => Err("参数太多".into()),
    }
}

fn run(kelvin: &str, brightness: &str) -> Result<Command, String> {
    let kelvin = number(kelvin.trim_end_matches(['k', 'K']), "色温", MIN_KELVIN, MAX_KELVIN)?;
    let brightness = number(brightness.trim_end_matches('%'), "亮度", MIN_BRIGHTNESS, 100)?;
    Ok(Command::Run(Setting { kelvin, brightness }))
}

fn number(text: &str, what: &str, min: u32, max: u32) -> Result<u32, String> {
    text.parse()
        .ok()
        .filter(|v| (min..=max).contains(v))
        .ok_or_else(|| format!("{what}应为 {min}-{max} 的整数，收到的是“{text}”"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(line: &str) -> Result<Command, String> {
        parse(&line.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn accepts_valid_input() {
        let warm = Command::Run(Setting { kelvin: 3400, brightness: 70 });
        assert_eq!(p("3400 70").unwrap(), warm);
        assert_eq!(p("3400K 70%").unwrap(), warm);
        assert_eq!(p("4500").unwrap(), Command::Run(Setting { kelvin: 4500, brightness: 100 }));
        assert_eq!(p("off").unwrap(), Command::Off);
        assert_eq!(p("").unwrap(), Command::Help);
    }

    #[test]
    fn rejects_dangerous_or_bad_input() {
        for bad in ["3400 0", "3400 19", "3400 101", "100", "abc", "3400 70 1", "-5"] {
            assert!(p(bad).is_err(), "{bad}");
        }
    }
}
