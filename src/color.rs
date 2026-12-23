//! 纯计算：色温 -> RGB 增益 -> gamma 查找表。不依赖任何系统接口。

pub const MIN_KELVIN: u32 = 1700;
pub const MAX_KELVIN: u32 = 10_000;
pub const NEUTRAL_KELVIN: u32 = 6500;
pub const MIN_BRIGHTNESS: u32 = 20;

/// Windows 默认大约只接受“比原始曲线低不超过一半”的 gamma 表。
/// 这是经验值而非文档承诺，所以留了一点余量，并且设置后总会读回验证。
const SAFE_GAIN: f64 = 0.51;

/// 用户想要的效果。
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Setting {
    pub kelvin: u32,
    /// 百分比，直接乘在 gamma 编码后的数值上。
    pub brightness: u32,
}

/// 一块显示器的 gamma 表，顺序是红、绿、蓝，与 SetDeviceGammaRamp 的内存布局一致。
#[repr(C)]
#[derive(Clone, PartialEq, Debug)]
pub struct Ramp(pub [[u16; 256]; 3]);

impl Ramp {
    pub fn identity() -> Self {
        let mut channel = [0u16; 256];
        for (i, v) in channel.iter_mut().enumerate() {
            *v = (i * 257) as u16;
        }
        Ramp([channel; 3])
    }

    /// 驱动可能会舍掉低位，所以比较时允许小误差。
    pub fn close_to(&self, other: &Ramp) -> bool {
        const TOLERANCE: u16 = 512;
        self.0.iter().flatten().zip(other.0.iter().flatten()).all(|(a, b)| a.abs_diff(*b) <= TOLERANCE)
    }

    /// 个别驱动会读出全零的表，这种表不能当作“原始状态”。
    pub fn looks_valid(&self) -> bool {
        self.0.iter().all(|c| c[255] >= 0x1000)
    }

    /// 先乘增益，再过一遍原来的曲线，这样已有的显示器校色不会丢。
    pub fn with_gains(&self, gains: [f64; 3]) -> Ramp {
        let mut out = self.clone();
        for ((dst, src), gain) in out.0.iter_mut().zip(&self.0).zip(gains) {
            for (i, v) in dst.iter_mut().enumerate() {
                let x = (i as f64 * gain).clamp(0.0, 255.0);
                let lo = x.floor() as usize;
                let hi = (lo + 1).min(255);
                let t = x - lo as f64;
                *v = (src[lo] as f64 * (1.0 - t) + src[hi] as f64 * t).round() as u16;
            }
        }
        out
    }
}

impl Setting {
    pub const NEUTRAL: Setting = Setting { kelvin: NEUTRAL_KELVIN, brightness: 100 };

    /// 三个通道的增益，范围 0..=1。
    pub fn gains(self) -> [f64; 3] {
        let b = self.brightness as f64 / 100.0;
        temperature_gains(self.kelvin).map(|g| g * b)
    }

    /// 系统拒绝原设定时的退路：先保住色温、提高亮度；
    /// 亮度到 100% 还不够，再把过低的通道抬到下限。
    pub fn safe_gains(self) -> [f64; 3] {
        let tint = temperature_gains(self.kelvin);
        let lowest = tint.iter().copied().fold(f64::INFINITY, f64::min);
        let wanted = self.brightness as f64 / 100.0;
        let b = wanted.max(SAFE_GAIN / lowest.max(1e-6)).min(1.0);
        tint.map(|g| (g * b).max(SAFE_GAIN))
    }
}

/// 以 6500K 为中性白，计算某个色温下 RGB 的相对增益（gamma 编码域）。
pub fn temperature_gains(kelvin: u32) -> [f64; 3] {
    let target = blackbody_linear_rgb(kelvin as f64);
    let neutral = blackbody_linear_rgb(NEUTRAL_KELVIN as f64);
    let ratio = [0, 1, 2].map(|i| target[i] / neutral[i]);
    let max = ratio.iter().copied().fold(f64::MIN, f64::max);
    // 显示器近似 2.2 次幂：在编码域乘 g^(1/2.2)，等于在线性光里乘 g。
    ratio.map(|r| (r / max).powf(1.0 / 2.2))
}

/// 黑体轨迹的三次近似（Kim 等人，适用 1667K–25000K），再转到线性 sRGB。
fn blackbody_linear_rgb(t: f64) -> [f64; 3] {
    let (t2, t3) = (t * t, t * t * t);
    let x = if t <= 4000.0 {
        -0.2661239e9 / t3 - 0.2343589e6 / t2 + 0.8776956e3 / t + 0.179910
    } else {
        -3.0258469e9 / t3 + 2.1070379e6 / t2 + 0.2226347e3 / t + 0.240390
    };
    let (x2, x3) = (x * x, x * x * x);
    let y = if t <= 2222.0 {
        -1.1063814 * x3 - 1.34811020 * x2 + 2.18555832 * x - 0.20219683
    } else if t <= 4000.0 {
        -0.9549476 * x3 - 1.37418593 * x2 + 2.09137015 * x - 0.16748867
    } else {
        3.0817580 * x3 - 5.87338670 * x2 + 3.75112997 * x - 0.37001483
    };
    let (cx, cy, cz) = (x / y, 1.0, (1.0 - x - y) / y);
    [
        3.2404542 * cx - 1.5371385 * cy - 0.4985314 * cz,
        -0.9692660 * cx + 1.8760108 * cy + 0.0415560 * cz,
        0.0556434 * cx - 0.2040259 * cy + 1.0572252 * cz,
    ]
    .map(|v| v.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_full_brightness_changes_nothing() {
        let s = Setting { kelvin: 6500, brightness: 100 };
        assert_eq!(Ramp::identity().with_gains(s.gains()), Ramp::identity());
    }

    #[test]
    fn lower_temperature_means_less_blue() {
        let mut previous = 1.1;
        for k in (MIN_KELVIN..=NEUTRAL_KELVIN).rev().step_by(100) {
            let [r, g, b] = temperature_gains(k);
            assert!((r - 1.0).abs() < 1e-9, "{k}K red {r}");
            assert!(g >= b, "{k}K 应该偏暖");
            assert!(b <= previous, "{k}K 蓝光应单调下降");
            previous = b;
        }
    }

    #[test]
    fn higher_temperature_means_less_red() {
        let [r, _, b] = temperature_gains(9000);
        assert!(r < 1.0 && (b - 1.0).abs() < 1e-9);
    }

    #[test]
    fn ramps_never_decrease() {
        for kelvin in [1700, 2222, 3400, 4000, 6500, 10_000] {
            for brightness in [20, 70, 100] {
                let ramp = Ramp::identity().with_gains(Setting { kelvin, brightness }.gains());
                for c in &ramp.0 {
                    assert!(c.windows(2).all(|w| w[0] <= w[1]));
                }
            }
        }
    }

    #[test]
    fn safe_gains_stay_above_floor_and_keep_tint() {
        for kelvin in (MIN_KELVIN..=MAX_KELVIN).step_by(100) {
            for brightness in MIN_BRIGHTNESS..=100 {
                let g = Setting { kelvin, brightness }.safe_gains();
                assert!(g.iter().all(|v| (SAFE_GAIN - 1e-9..=1.0).contains(v)));
            }
        }
        let [r, _, b] = Setting { kelvin: 3400, brightness: 20 }.safe_gains();
        assert!(r > b * 1.2, "退路仍应偏暖");
    }

    #[test]
    fn existing_calibration_is_kept() {
        let mut calibrated = Ramp::identity();
        for v in calibrated.0[1].iter_mut() {
            *v = (*v as f64 * 0.9) as u16;
        }
        let out = calibrated.with_gains([1.0, 1.0, 0.8]);
        assert_eq!(out.0[1], calibrated.0[1]);
    }
}
