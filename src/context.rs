use crate::controls::{validate, Profile, Step};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub fn valid_mode(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 54
        && s != "unknown"
        && s.split('.').all(|v| {
            !v.is_empty()
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
}
pub fn mode_of(key: &str) -> &str {
    key.rsplit_once('.').map(|(m, _)| m).unwrap_or("")
}

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Timing {
    pub ms: u64,
    pub repeats: u64,
}
impl Timing {
    pub fn check(&self) -> Result<()> {
        ensure!(
            self.ms == 0 || (40..=1200).contains(&self.ms),
            "Длительность от 40 до 1200 мс"
        );
        ensure!(
            self.repeats <= 6 && (self.repeats <= 1 || self.ms > 0),
            "Для повтора укажи длительность и от 2 до 6 нажатий"
        );
        ensure!(
            self.ms * self.repeats.max(1) + self.repeats.saturating_sub(1) * 60 <= 1800,
            "Серия длиннее 1800 мс"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Action {
    pub button: String,
    #[serde(flatten)]
    pub timing: Timing,
    pub source: String,
    pub evidence: String,
}
impl Action {
    pub fn check(&self, key: &str) -> Result<()> {
        ensure!(
            valid_mode(mode_of(key)) && !key.ends_with('.'),
            "Используй режим.действие"
        );
        validate(&Profile::from([(key.to_owned(), self.button.clone())]))?;
        self.timing.check()
    }
}
#[derive(Default, Debug, Serialize)]
pub struct Layout {
    pub modes: Profile,
    pub actions: BTreeMap<String, Action>,
}
impl Layout {
    pub fn scope(&self, mode: &str) -> Self {
        Self {
            modes: self.modes.clone(),
            actions: self
                .actions
                .iter()
                .filter(|(k, _)| !mode.is_empty() && (mode_of(k) == mode || mode_of(k) == "global"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }
    }
    pub fn buttons(&self) -> Profile {
        self.actions
            .iter()
            .map(|(k, a)| {
                let mut v = a.button.clone();
                if a.timing.ms > 0 {
                    v.push_str(&format!(" {}ms x{}", a.timing.ms, a.timing.repeats.max(1)))
                }
                (k.clone(), v)
            })
            .collect()
    }
    // Resolve against the exact snapshot that the model saw. Never resolve inactive
    // aliases or upgrade a newly observed hint into input on the same frame.
    pub fn compile(&self, steps: &[Step]) -> Result<Vec<Step>> {
        ensure!(steps.len() <= 4, "Слишком много шагов");
        let mut result = Vec::new();
        for step in steps {
            let mut s = step.clone();
            let mut time = None;
            for key in &mut s.keys {
                let action = self
                    .actions
                    .get(key)
                    .ok_or_else(|| anyhow::anyhow!("Нет действия в этом режиме: {key}"))?;
                if action.timing.ms != 0 {
                    action.timing.check()?;
                    ensure!(
                        time.is_none() || time == Some(&action.timing),
                        "Разные длительности. Раздели действия"
                    );
                    time = Some(&action.timing);
                }
                *key = action.button.clone();
            }
            for (i, k) in ["l2", "r2"].iter().enumerate() {
                ensure!(
                    s.triggers[i] == 0.
                        || self
                            .actions
                            .values()
                            .any(|v| v.button == *k && v.timing.ms == 0),
                    "Триггер {k} не назначен в режиме"
                );
            }
            if let Some(t) = time {
                s.ms = t.ms
            }
            s.pad(&Profile::new())?;
            for i in 0..time.map(|t| t.repeats).unwrap_or(1).max(1) {
                if i > 0 {
                    result.push(Step {
                        ms: 60,
                        ..Step::default()
                    })
                }
                result.push(s.clone())
            }
        }
        ensure!(
            result.iter().map(|s| s.ms).sum::<u64>() <= 1800,
            "Сократи план до 1800 мс"
        );
        Ok(result)
    }
    pub fn single_action(&self, steps: &[Step]) -> Option<(String, Action)> {
        let [step] = steps else { return None };
        let [key] = step.keys.as_slice() else {
            return None;
        };
        self.actions.get(key).map(|a| (key.clone(), a.clone()))
    }
}
#[derive(Default, Debug)]
pub struct Pages {
    seen: BTreeSet<String>,
}
impl Pages {
    pub fn count(&self) -> usize {
        self.seen.len()
    }
    pub fn visit(&mut self, page: &str, next: &str, confidence: f32, saved: usize) -> Option<Step> {
        let page = page.trim().to_lowercase();
        if page.is_empty()
            || saved == 0
            || !(0.9..=1.).contains(&confidence)
            || !self.seen.insert(page)
            || self.count() >= 16
            || !matches!(next, "r1" | "right" | "down")
        {
            return None;
        }
        Some(Step {
            keys: vec![next.to_owned()],
            ms: 85,
            ..Default::default()
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Layout {
        let mut l = Layout::default();
        for (k, v) in [
            ("vehicle.accelerate", "r2"),
            ("combat.attack", "r2"),
            ("global.pause", "options"),
            ("minigame.fishing.cast", "r1+cross"),
        ] {
            l.actions.insert(
                k.into(),
                Action {
                    button: v.into(),
                    ..Default::default()
                },
            );
        }
        l
    }
    fn step(k: &str) -> Step {
        Step {
            keys: vec![k.into()],
            ms: 100,
            ..Step::default()
        }
    }
    #[test]
    fn aliases_are_scoped() {
        let l = sample().scope("vehicle");
        assert_eq!(l.buttons().len(), 2);
        assert!(l.compile(&[step("combat.attack")]).is_err());
        assert!(l.compile(&[step("r2")]).is_err());
        assert_eq!(
            l.compile(&[step("vehicle.accelerate")]).unwrap()[0].keys,
            ["r2"]
        );
        assert!(sample()
            .scope("minigame")
            .compile(&[step("minigame.fishing.cast")])
            .is_err());
        assert!(sample()
            .scope("foot")
            .compile(&[Step {
                ms: 100,
                triggers: [0., 1.],
                ..Default::default()
            }])
            .is_err());
    }
    #[test]
    fn timed_combo() {
        let mut l = sample().scope("minigame.fishing");
        let k = "minigame.fishing.cast";
        l.actions.get_mut(k).unwrap().timing = Timing {
            ms: 300,
            repeats: 3,
        };
        let seq = l.compile(&[step(k)]).unwrap();
        assert_eq!(
            seq.iter().map(|s| s.ms).collect::<Vec<_>>(),
            [300, 60, 300, 60, 300]
        );
        assert!(seq[1].keys.is_empty());
        assert!(l.compile(&[step(k), step(k)]).is_err());
        assert!(Timing {
            ms: 1000,
            repeats: 2
        }
        .check()
        .is_err());
    }
    #[test]
    fn bounded_pages() {
        let mut p = Pages::default();
        assert!(p.visit("foot", "r1", 0.95, 4).is_some());
        assert!(p.visit("Foot", "r1", 0.95, 4).is_none());
        assert!(p.visit("x", "cross", 1., 4).is_none());
        assert!(p.visit("a", "r1", 0.8, 4).is_none());
        assert!(p.visit("a", "r1", 1., 0).is_none());
        for i in 0..13 {
            assert!(p.visit(&i.to_string(), "down", 1., 2).is_some())
        }
        assert!(p.visit("last", "right", 1., 2).is_none());
    }
}
