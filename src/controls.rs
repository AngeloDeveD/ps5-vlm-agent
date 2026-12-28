use crate::ps5_pad::{buttons::*, PadState};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub type Profile = BTreeMap<String, String>;

pub fn button(key: &str) -> Option<u32> {
    Some(match key {
        "cross" => CROSS,
        "circle" => CIRCLE,
        "square" => SQUARE,
        "triangle" => TRIANGLE,
        "l1" => L1,
        "l2" => L2,
        "l3" => L3,
        "r1" => R1,
        "r2" => R2,
        "r3" => R3,
        "up" => UP,
        "down" => DOWN,
        "left" => LEFT,
        "right" => RIGHT,
        "touchpad" => TOUCH_PAD,
        "options" => OPTIONS,
        _ => return None,
    })
}
fn stick(key: &str) -> Option<(usize, f32)> {
    let (base, dir) = key.split_once('_')?;
    let n = match base {
        "ls" => 0,
        "rs" => 2,
        _ => return None,
    };
    match dir {
        "up" => Some((n + 1, -1.)),
        "down" => Some((n + 1, 1.)),
        "left" => Some((n, -1.)),
        "right" => Some((n, 1.)),
        _ => None,
    }
}
pub fn validate(p: &Profile) -> Result<()> {
    ensure!(p.len() <= 150, "Слишком много назначений");
    for (key, val) in p {
        ensure!(
            key.len() <= 64
                && key.contains('.')
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)),
            "Неверное имя {key}"
        );
        ensure!(
            val.len() <= 60
                && val
                    .split('+')
                    .all(|k| button(k).is_some() || stick(k).is_some()),
            "Неизвестная комбинация {val}"
        );
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub keys: Vec<String>,
    pub axes: [f32; 4],
    pub triggers: [f32; 2],
    pub ms: u64,
}
fn axis(v: f32) -> u8 {
    (128. + v * 128.).round().clamp(0., 255.) as u8
}
impl Step {
    pub fn pad(&self, profile: &Profile) -> Result<PadState> {
        ensure!(
            (40..=1200).contains(&self.ms) && self.keys.len() <= 6,
            "Недопустимое действие"
        );
        ensure!(
            self.axes.iter().all(|x| (-1.0..=1.).contains(x))
                && self.triggers.iter().all(|v| (0.0..=1.).contains(v)),
            "Некорректная ось"
        );
        let mut s = PadState::neutral();
        let mut axes = self.axes;
        for key in &self.keys {
            let keys = profile.get(key).map(String::as_str).unwrap_or(key);
            for part in keys.split('+') {
                if let Some((i, value)) = stick(part) {
                    axes[i] = value;
                    continue;
                }
                s.buttons |= button(part).ok_or_else(|| anyhow::anyhow!("Не назначено {part}"))?;
            }
        }
        [s.lx, s.ly, s.rx, s.ry] = axes.map(axis);
        s.l2 = if s.buttons & L2 != 0 {
            255
        } else {
            (self.triggers[0] * 255.).round() as u8
        };
        s.r2 = if s.buttons & R2 != 0 {
            255
        } else {
            (self.triggers[1] * 255.).round() as u8
        };
        if s.l2 > 0 {
            s.buttons |= L2
        }
        if s.r2 > 0 {
            s.buttons |= R2
        }
        Ok(s)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chord_and_axis() {
        let p = Profile::from([("foot.run".to_string(), "l3+cross".into())]);
        let step = Step {
            keys: vec!["foot.run".into()],
            ms: 90,
            axes: [0., -1., 1., 0.],
            triggers: [0., 0.5],
        };
        let pad = step.pad(&p).unwrap();
        assert_eq!(
            (pad.buttons, pad.ly, pad.rx, pad.r2),
            (L3 | CROSS | R2, 0, 255, 128)
        );
        assert!(step.pad(&Profile::new()).is_err());
    }
}
