//! 把显示器的原始曲线存到磁盘，万一进程被强杀，下次还能恢复。
//! 格式：每行 `显示器名<TAB>768 个 u16 的十六进制`。

use crate::color::Ramp;
use crate::controller::Originals;
use std::{fs, io, path::PathBuf};

pub struct Store(PathBuf);

/// 配置和恢复数据都放在 %LOCALAPPDATA%\nuanping。
pub fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("nuanping")
}

impl Store {
    pub fn default_location() -> Self {
        Store(data_dir().join("original-ramps.txt"))
    }

    pub fn load(&self) -> Originals {
        fs::read_to_string(&self.0).map(|s| decode(&s)).unwrap_or_default()
    }

    pub fn save(&self, originals: &Originals) -> io::Result<()> {
        if let Some(dir) = self.0.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&self.0, encode(originals))
    }

    pub fn clear(&self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn encode(originals: &Originals) -> String {
    let mut out = String::new();
    for (name, ramp) in originals {
        out.push_str(name);
        out.push('\t');
        for v in ramp.0.iter().flatten() {
            out.push_str(&format!("{v:04x}"));
        }
        out.push('\n');
    }
    out
}

/// 损坏的行直接忽略。
fn decode(text: &str) -> Originals {
    text.lines()
        .filter_map(|line| {
            let (name, hex) = line.split_once('\t')?;
            if hex.len() != 768 * 4 || !hex.is_ascii() {
                return None;
            }
            let mut ramp = Ramp::identity();
            for (i, v) in ramp.0.iter_mut().flatten().enumerate() {
                *v = u16::from_str_radix(&hex[i * 4..i * 4 + 4], 16).ok()?;
            }
            ramp.looks_valid().then(|| (name.to_string(), ramp))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_ignore_garbage() {
        let mut o = Originals::new();
        o.insert(r"\\.\DISPLAY1".into(), Ramp::identity());
        o.insert(r"\\.\DISPLAY2".into(), Ramp::identity().with_gains([1.0, 0.9, 0.8]));
        let text = format!("坏行\nX\t12zz\n{}", encode(&o));
        assert_eq!(decode(&text), o);
    }
}
