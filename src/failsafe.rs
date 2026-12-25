use crate::config::FailsafeConfig;
use crate::macros::MacroAction;
use crate::ps5_pad::PadHandle;
use std::time::{Duration, Instant};
use tracing::{info, warn};

/// Детектор стагнации по разнице яркости кадров (32x32 luma MAD).
/// Если персонаж жмёт «вперёд», но картинка почти не меняется (упёрся в стену/столб),
/// принудительно включает отход назад + разворот.
pub struct StagnationDetector {
    cfg: FailsafeConfig,
    prev_luma: Option<[u8; 1024]>,
    stuck_since: Option<Instant>,
    unstuck_until: Option<Instant>,
    turn_left_next: bool,
}

impl StagnationDetector {
    pub fn new(cfg: FailsafeConfig) -> Self {
        Self {
            cfg,
            prev_luma: None,
            stuck_since: None,
            unstuck_until: None,
            turn_left_next: true,
        }
    }

    /// Проверяет, активен ли сейчас принудительный манёвр выхода из тупика.
    pub fn active_override(&mut self, now: Instant) -> Option<MacroAction> {
        if let Some(until) = self.unstuck_until {
            if now < until {
                return Some(if self.turn_left_next {
                    MacroAction::UnstuckReverseLeft
                } else {
                    MacroAction::UnstuckReverseRight
                });
            } else {
                // Манёвр завершён — меняем сторону разворота на следующий раз
                self.unstuck_until = None;
                self.stuck_since = None;
                self.turn_left_next = !self.turn_left_next;
                info!("[FAILSAFE] Манёвр выхода из тупика завершён, управление возвращено ИИ.");
            }
        }
        None
    }

    /// Обновляет детектор свежим 32x32 слепком кадра и выбранным действием.
    /// Возвращает `Some(MacroAction)` если сработал анти-застреватель.
    pub fn update(
        &mut self,
        luma: &[u8; 1024],
        intended_action: MacroAction,
        now: Instant,
    ) -> Option<MacroAction> {
        if let Some(override_act) = self.active_override(now) {
            self.prev_luma = Some(*luma);
            return Some(override_act);
        }

        let diff = match self.prev_luma {
            Some(prev) => mean_abs_diff(&prev, luma),
            None => 255.0,
        };
        self.prev_luma = Some(*luma);

        if intended_action.is_forward_motion() && diff < self.cfg.pixel_diff_threshold {
            let since = *self.stuck_since.get_or_insert(now);
            if now.duration_since(since).as_secs_f32() >= self.cfg.stagnation_threshold_sec {
                warn!(
                    "[FAILSAFE] Обнаружено застревание (MAD={:.2} < {:.2} за {:.1}с)! Выполняю отход назад + разворот.",
                    diff, self.cfg.pixel_diff_threshold, self.cfg.stagnation_threshold_sec
                );
                let until = now + Duration::from_millis(self.cfg.unstuck_duration_ms);
                self.unstuck_until = Some(until);
                return self.active_override(now);
            }
        } else {
            self.stuck_since = None;
        }

        None
    }
}

fn mean_abs_diff(a: &[u8; 1024], b: &[u8; 1024]) -> f32 {
    let sum: u32 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| x.abs_diff(y) as u32)
        .sum();
    (sum as f32) / 1024.0
}

/// RAII-защитник: при панике или завершении программы гарантированно сбрасывает кнопки PS5 в 0.
pub struct EmergencyResetGuard {
    pad: PadHandle,
}

impl EmergencyResetGuard {
    pub fn new(pad: PadHandle) -> Self {
        Self { pad }
    }
}

impl Drop for EmergencyResetGuard {
    fn drop(&mut self) {
        self.pad.blocking_emergency_zero();
    }
}
