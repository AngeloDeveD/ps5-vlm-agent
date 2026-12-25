use crate::config::Ps5Config;
use anyhow::Result;
use std::io::Write as StdWrite;
use std::net::{SocketAddr, TcpStream as StdTcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::sync::watch;
use tracing::{debug, info, warn};

/// Битовые маски кнопок DualSense / ScePadData.buttons (Orbis / Prospero SDK, Ghostpad).
#[allow(dead_code)]
pub mod buttons {
    pub const L3: u32 = 0x0000_0002;
    pub const R3: u32 = 0x0000_0004;
    pub const OPTIONS: u32 = 0x0000_0008;
    pub const UP: u32 = 0x0000_0010;
    pub const RIGHT: u32 = 0x0000_0020;
    pub const DOWN: u32 = 0x0000_0040;
    pub const LEFT: u32 = 0x0000_0080;
    pub const L2: u32 = 0x0000_0100;
    pub const R2: u32 = 0x0000_0200;
    pub const L1: u32 = 0x0000_0400;
    pub const R1: u32 = 0x0000_0800;
    pub const TRIANGLE: u32 = 0x0000_1000;
    pub const CIRCLE: u32 = 0x0000_2000;
    pub const CROSS: u32 = 0x0000_4000;
    pub const SQUARE: u32 = 0x0000_8000;
    pub const TOUCH_PAD: u32 = 0x0010_0000;
}

pub const STICK_CENTER: u8 = 128;

/// Полное состояние виртуального DualSense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadState {
    pub buttons: u32,
    pub lx: u8,
    pub ly: u8,
    pub rx: u8,
    pub ry: u8,
    pub l2: u8,
    pub r2: u8,
}

impl Default for PadState {
    fn default() -> Self {
        Self::neutral()
    }
}

impl PadState {
    /// Нейтральное состояние: все кнопки отпущены, стики в центре (128), курки в 0.
    pub const fn neutral() -> Self {
        Self {
            buttons: 0,
            lx: STICK_CENTER,
            ly: STICK_CENTER,
            rx: STICK_CENTER,
            ry: STICK_CENTER,
            l2: 0,
            r2: 0,
        }
    }

    /// Сериализация в фиксированный 16-байтный GPAD-пакет Ghostpad (`!4sIBBBBBB2s`).
    ///
    /// - `[0..4]`  Magic header: `"GPAD"`
    /// - `[4..8]`  Big-endian `u32` битовая маска кнопок `ScePadData`
    /// - `[8..12]` Стики: `LX`, `LY`, `RX`, `RY` (центр = `128`)
    /// - `[12..14]` Аналоговые курки: `L2`, `R2` (`0..=255`)
    /// - `[14..16]` Зарезервировано (`0, 0`)
    pub fn to_gpad_packet(&self) -> [u8; 16] {
        let mut pkt = [0u8; 16];
        pkt[0..4].copy_from_slice(b"GPAD");
        pkt[4..8].copy_from_slice(&self.buttons.to_be_bytes());
        pkt[8] = self.lx;
        pkt[9] = self.ly;
        pkt[10] = self.rx;
        pkt[11] = self.ry;
        pkt[12] = self.l2;
        pkt[13] = self.r2;
        pkt[14] = 0;
        pkt[15] = 0;
        pkt
    }
}

/// Потокобезопасный хендл для обновления состояния виртуального геймпада.
#[derive(Clone)]
pub struct PadHandle {
    tx: watch::Sender<PadState>,
    target_addr: String,
    dry_run: bool,
}

impl PadHandle {
    pub fn set_state(&self, state: PadState) {
        let _ = self.tx.send(state);
    }

    pub fn release_all(&self) {
        let _ = self.tx.send(PadState::neutral());
    }

    pub fn current_state(&self) -> PadState {
        *self.tx.borrow()
    }

    /// Синхронная аварийная отправка нулевого пакета напрямую по TCP (используется в Drop).
    pub fn blocking_emergency_zero(&self) {
        self.release_all();
        if self.dry_run {
            return;
        }
        if let Ok(addr) = self.target_addr.parse::<SocketAddr>() {
            if let Ok(mut stream) = StdTcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
                let _ = stream.set_nodelay(true);
                let zero = PadState::neutral().to_gpad_packet();
                let _ = stream.write_all(&zero);
                let _ = stream.flush();
            }
        }
    }
}

/// Создаёт пару `(PadHandle, watch::Receiver<PadState>)`.
pub fn create_pad_channel(cfg: &Ps5Config) -> (PadHandle, watch::Receiver<PadState>) {
    let (tx, rx) = watch::channel(PadState::neutral());
    let handle = PadHandle {
        tx,
        target_addr: format!("{}:{}", cfg.host, cfg.port),
        dry_run: cfg.dry_run,
    };
    (handle, rx)
}

/// Фоновый цикл 60 Гц: держит постоянный TCP-канал к Ghostpad и шлёт текущее состояние кнопок.
pub async fn run_pad_loop(
    cfg: Ps5Config,
    rx: watch::Receiver<PadState>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let addr = format!("{}:{}", cfg.host, cfg.port);
    let tick_ms = (1000 / cfg.tick_hz.max(1)).max(1);
    let mut ticker = tokio::time::interval(Duration::from_millis(tick_ms));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    if cfg.dry_run {
        info!("PS5 Pad запущен в режиме DRY-RUN (TCP-пакеты на {} не отправляются)", addr);
        let mut last = PadState::neutral();
        while !shutdown.load(Ordering::Relaxed) {
            ticker.tick().await;
            let state = *rx.borrow();
            if state != last {
                debug!(?state, "[DRY-RUN] Обновление состояния DualSense");
                last = state;
            }
        }
        return Ok(());
    }

    let mut stream: Option<TcpStream> = None;

    while !shutdown.load(Ordering::Relaxed) {
        if stream.is_none() {
            match tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(&addr)).await {
                Ok(Ok(s)) => {
                    let _ = s.set_nodelay(true);
                    info!("Подключено к PS5 Ghostpad по TCP: {}", addr);
                    stream = Some(s);
                }
                Ok(Err(e)) => {
                    warn!("Не удалось подключиться к Ghostpad ({}): {}. Повтор через {} мс...", addr, e, cfg.reconnect_delay_ms);
                    tokio::time::sleep(Duration::from_millis(cfg.reconnect_delay_ms)).await;
                    continue;
                }
                Err(_) => {
                    warn!("Таймаут подключения к Ghostpad ({}). Повтор...", addr);
                    tokio::time::sleep(Duration::from_millis(cfg.reconnect_delay_ms)).await;
                    continue;
                }
            }
        }

        ticker.tick().await;
        let state = *rx.borrow();
        let packet = state.to_gpad_packet();

        if let Some(ref mut s) = stream {
            if let Err(e) = s.write_all(&packet).await {
                warn!("Потеряно TCP-соединение с PS5 ({}): {}", addr, e);
                stream = None;
            }
        }
    }

    // Гарантированный сброс всех кнопок и стиков при завершении работы
    if let Some(mut s) = stream {
        let zero = PadState::neutral().to_gpad_packet();
        for _ in 0..3 {
            let _ = s.write_all(&zero).await;
            tokio::time::sleep(Duration::from_millis(16)).await;
        }
        let _ = s.flush().await;
        info!("На PS5 отправлен пакет полного сброса DualSense (NEUTRAL).");
    }

    Ok(())
}

/// Тестовый прогон (Этап 3, Шаг 1): поочерёдное нажатие кнопок в главном меню PS5.
pub async fn run_pad_self_test(pad: PadHandle) {
    info!("=== Старт теста геймпада (проверка в главном меню PS5) ===");
    let steps: &[(&str, PadState, u64)] = &[
        (
            "D-Pad ВПРАВО",
            PadState { buttons: buttons::RIGHT, ..PadState::neutral() },
            250,
        ),
        (
            "D-Pad ВПРАВО (ещё раз)",
            PadState { buttons: buttons::RIGHT, ..PadState::neutral() },
            250,
        ),
        (
            "D-Pad ВЛЕВО",
            PadState { buttons: buttons::LEFT, ..PadState::neutral() },
            250,
        ),
        (
            "D-Pad ВЛЕВО (возврат)",
            PadState { buttons: buttons::LEFT, ..PadState::neutral() },
            250,
        ),
        (
            "Левый стик ВПРАВО (LX=230)",
            PadState { lx: 230, ..PadState::neutral() },
            350,
        ),
        (
            "Левый стик ВЛЕВО (LX=25)",
            PadState { lx: 25, ..PadState::neutral() },
            350,
        ),
    ];

    for (label, state, hold_ms) in steps {
        info!("Тест: {}", label);
        pad.set_state(*state);
        tokio::time::sleep(Duration::from_millis(*hold_ms)).await;
        pad.release_all();
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    pad.release_all();
    info!("=== Тест геймпада завершён, все кнопки отпущены ===");
}
