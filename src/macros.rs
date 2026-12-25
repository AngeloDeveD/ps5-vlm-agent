use crate::ps5_pad::{buttons, PadState, STICK_CENTER};
use std::fmt;

/// Режим управления персонажем (определяется контуром «Сознание»).
/// Разделение важно для GTA: в авто газ — это R2, а пешком R2 — удар/выстрел.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlMode {
    OnFoot,
    InVehicle,
}

impl Default for ControlMode {
    fn default() -> Self {
        Self::OnFoot
    }
}

/// Словарь базовых макросов (0..7 из ROADMAP) + служебный макрос выхода из тупика.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroAction {
    Idle = 0,
    WalkDriveForward = 1,
    SteerLeft = 2,
    SteerRight = 3,
    BrakeBack = 4,
    Interact = 5,
    Sprint = 6,
    AimShoot = 7,
    UnstuckReverseLeft = 100,
    UnstuckReverseRight = 101,
}

impl MacroAction {
    pub fn from_digit(c: char) -> Option<Self> {
        match c {
            '0' => Some(Self::Idle),
            '1' => Some(Self::WalkDriveForward),
            '2' => Some(Self::SteerLeft),
            '3' => Some(Self::SteerRight),
            '4' => Some(Self::BrakeBack),
            '5' => Some(Self::Interact),
            '6' => Some(Self::Sprint),
            '7' => Some(Self::AimShoot),
            _ => None,
        }
    }

    pub fn code_str(&self) -> &'static str {
        match self {
            Self::Idle => "0:IDLE",
            Self::WalkDriveForward => "1:FORWARD",
            Self::SteerLeft => "2:LEFT",
            Self::SteerRight => "3:RIGHT",
            Self::BrakeBack => "4:BACK",
            Self::Interact => "5:INTERACT",
            Self::Sprint => "6:SPRINT",
            Self::AimShoot => "7:AIM_SHOOT",
            Self::UnstuckReverseLeft => "FAILSAFE:UNSTUCK_LEFT",
            Self::UnstuckReverseRight => "FAILSAFE:UNSTUCK_RIGHT",
        }
    }

    pub fn is_forward_motion(&self) -> bool {
        matches!(
            self,
            Self::WalkDriveForward | Self::SteerLeft | Self::SteerRight | Self::Sprint
        )
    }

    /// Переводит код макроса и текущий режим (`OnFoot` / `InVehicle`) в состояние DualSense.
    pub fn to_pad_state(&self, mode: ControlMode) -> PadState {
        let mut s = PadState::neutral();
        match (self, mode) {
            (Self::Idle, _) => s,

            // 1: Идти / ехать прямо
            (Self::WalkDriveForward, ControlMode::OnFoot) => {
                s.ly = 10; // стик вперёд
                s
            }
            (Self::WalkDriveForward, ControlMode::InVehicle) => {
                s.r2 = 220; // плавный уверенный газ
                s.buttons |= buttons::R2;
                s
            }

            // 2: Плавный поворот влево + движение
            (Self::SteerLeft, ControlMode::OnFoot) => {
                s.lx = 55;
                s.ly = 25;
                s.rx = 88; // слегка доворачиваем камеру вслед за движением
                s
            }
            (Self::SteerLeft, ControlMode::InVehicle) => {
                s.lx = 48; // плавный руль влево без резкого заноса
                s.r2 = 185;
                s.buttons |= buttons::R2;
                s
            }

            // 3: Плавный поворот вправо + движение
            (Self::SteerRight, ControlMode::OnFoot) => {
                s.lx = 200;
                s.ly = 25;
                s.rx = 168;
                s
            }
            (Self::SteerRight, ControlMode::InVehicle) => {
                s.lx = 208;
                s.r2 = 185;
                s.buttons |= buttons::R2;
                s
            }

            // 4: Тормоз / шаг назад
            (Self::BrakeBack, ControlMode::OnFoot) => {
                s.ly = 245;
                s
            }
            (Self::BrakeBack, ControlMode::InVehicle) => {
                s.l2 = 230;
                s.buttons |= buttons::L2;
                s
            }

            // 5: Взаимодействие (сесть/выйти из машины — Треугольник)
            (Self::Interact, _) => {
                s.buttons |= buttons::TRIANGLE;
                s
            }

            // 6: Бег (Крестик + стик вперёд) / Полный газ в авто
            (Self::Sprint, ControlMode::OnFoot) => {
                s.ly = 0;
                s.buttons |= buttons::CROSS;
                s
            }
            (Self::Sprint, ControlMode::InVehicle) => {
                s.r2 = 255;
                s.buttons |= buttons::R2;
                s
            }

            // 7: Прицеливание (L2) + выстрел (R2)
            (Self::AimShoot, _) => {
                s.l2 = 255;
                s.r2 = 255;
                s.buttons |= buttons::L2 | buttons::R2;
                s
            }

            // Failsafe: отъезд назад + выворот руля / разворот
            (Self::UnstuckReverseLeft, ControlMode::OnFoot) => {
                s.ly = 245;
                s.lx = 20;
                s.rx = 40;
                s
            }
            (Self::UnstuckReverseLeft, ControlMode::InVehicle) => {
                s.l2 = 255;
                s.buttons |= buttons::L2;
                s.lx = 15;
                s
            }
            (Self::UnstuckReverseRight, ControlMode::OnFoot) => {
                s.ly = 245;
                s.lx = 235;
                s.rx = 215;
                s
            }
            (Self::UnstuckReverseRight, ControlMode::InVehicle) => {
                s.l2 = 255;
                s.buttons |= buttons::L2;
                s.lx = 240;
                s
            }
        }
    }
}

impl fmt::Display for MacroAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code_str())
    }
}

/// Плавная интерполяция аналоговых осей между текущим и целевым состоянием,
/// чтобы движения стика не выглядели «дёргаными».
pub fn blend_pad_state(current: PadState, target: PadState, alpha: f32) -> PadState {
    let a = alpha.clamp(0.0, 1.0);
    let lerp = |c: u8, t: u8| -> u8 {
        ((c as f32) + ((t as f32) - (c as f32)) * a).round().clamp(0.0, 255.0) as u8
    };

    // Если цель — полный нейтрал, сбрасываем мгновенно без инерции
    if target == PadState::neutral() {
        return target;
    }

    PadState {
        buttons: target.buttons,
        lx: lerp(current.lx, target.lx),
        ly: lerp(current.ly, target.ly),
        rx: lerp(current.rx, target.rx),
        ry: lerp(current.ry, target.ry),
        l2: lerp(current.l2, target.l2),
        r2: lerp(current.r2, target.r2),
    }
}

#[allow(dead_code)]
pub fn is_stick_centered(val: u8) -> bool {
    val.abs_diff(STICK_CENTER) <= 4
}
