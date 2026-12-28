use crate::config::{PadBackend, PadConfig};
use anyhow::Result;
use std::io::Write as StdWrite;
use std::net::{SocketAddr, TcpStream as StdTcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::sync::watch;
use tracing::{debug, info, warn};

/// Внутренние битовые маски кнопок PlayStation (используются в макросах;
/// при отправке через ViGEmBus автоматически маппятся в XInput для Chiaki-ng).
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

/// Универсальное состояние виртуального геймпада.
/// Соглашение по осям:
/// - `lx`, `rx`: `0` = влево, `128` = центр, `255` = вправо
/// - `ly`, `ry`: `0` = вверх (вперёд), `128` = центр, `255` = вниз (назад)
/// - `l2`, `r2`: `0..=255`
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

    /// 16-байтный GPAD-пакет (используется только если в `config.toml` выбран `backend = "ghostpad"`).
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

/// Enforced on the sender thread even if inference or the async runtime stalls.
#[derive(Clone, Copy)]
pub struct Lease {
    state: PadState,
    expires: Instant,
}
impl Lease {
    pub(crate) fn remaining_ms(&self) -> u64 {
        self.expires
            .saturating_duration_since(Instant::now())
            .as_millis() as u64
    }
    pub fn read(&self) -> PadState {
        if Instant::now() >= self.expires {
            PadState::neutral()
        } else {
            self.state
        }
    }
}

/// Потокобезопасный хендл для обновления состояния виртуального геймпада.
#[derive(Clone)]
pub struct PadHandle {
    tx: watch::Sender<Lease>,
    backend: PadBackend,
    ghostpad_addr: String,
    dry_run: bool,
}

impl PadHandle {
    pub fn set_state(&self, state: PadState) {
        self.set_for(state, Duration::from_millis(400));
    }
    pub fn set_for(&self, state: PadState, ttl: Duration) {
        self.tx.send_replace(Lease {
            state,
            expires: Instant::now() + ttl.min(Duration::from_millis(400)),
        });
    }

    pub fn release_all(&self) {
        self.set_for(PadState::neutral(), Duration::ZERO);
    }

    pub fn current_state(&self) -> PadState {
        self.tx.borrow().read()
    }

    /// Аварийный сброс кнопок при панике/выходе (вызывается из `Drop`).
    pub fn blocking_emergency_zero(&self) {
        self.release_all();
        if self.dry_run {
            return;
        }
        if self.backend == PadBackend::Ghostpad {
            if let Ok(addr) = self.ghostpad_addr.parse::<SocketAddr>() {
                if let Ok(mut stream) =
                    StdTcpStream::connect_timeout(&addr, Duration::from_millis(250))
                {
                    let _ = stream.set_nodelay(true);
                    let zero = PadState::neutral().to_gpad_packet();
                    let _ = stream.write_all(&zero);
                    let _ = stream.flush();
                }
            }
        }
    }
}

/// Создаёт пару `(PadHandle, watch::Receiver<Lease>)`.
pub fn create_pad_channel(cfg: &PadConfig) -> (PadHandle, watch::Receiver<Lease>) {
    let (tx, rx) = watch::channel(Lease {
        state: PadState::neutral(),
        expires: Instant::now(),
    });
    let handle = PadHandle {
        tx,
        backend: cfg.backend,
        ghostpad_addr: format!("{}:{}", cfg.ghostpad_host, cfg.ghostpad_port),
        dry_run: cfg.dry_run,
    };
    (handle, rx)
}

/// Единая точка запуска фонового цикла контроллера (`ViGEmBus` по умолчанию или `Ghostpad` TCP).
pub async fn run_pad_loop(
    cfg: PadConfig,
    rx: watch::Receiver<Lease>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    if cfg.dry_run {
        return run_dry_run_loop(cfg, rx, shutdown).await;
    }

    match cfg.backend {
        PadBackend::Vigem => run_vigem_loop(cfg, rx, shutdown).await,
        PadBackend::Ghostpad => run_ghostpad_loop(cfg, rx, shutdown).await,
    }
}

async fn run_dry_run_loop(
    cfg: PadConfig,
    rx: watch::Receiver<Lease>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let tick_ms = (1000 / cfg.tick_hz.max(1)).max(1);
    let mut ticker = tokio::time::interval(Duration::from_millis(tick_ms));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    info!(
        "Геймпад запущен в режиме DRY-RUN (backend={:?}, ввод отключён)",
        cfg.backend
    );
    let mut last = PadState::neutral();
    while !shutdown.load(Ordering::Relaxed) {
        ticker.tick().await;
        let state = rx.borrow().read();
        if state != last {
            debug!(?state, "[DRY-RUN] Состояние виртуального контроллера");
            last = state;
        }
    }
    Ok(())
}

/// Основной бэкенд: виртуальный контроллер Xbox 360 через драйвер ViGEmBus.
/// Chiaki-ng автоматически подхватывает его через SDL2 GameController и транслирует в DualSense на PS5.
/// Запускается в выделенном OS-потоке (`spawn_blocking`), чтобы безопасно владеть WinAPI HANDLE.
async fn run_vigem_loop(
    cfg: PadConfig,
    rx: watch::Receiver<Lease>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    #[cfg(windows)]
    {
        tokio::task::spawn_blocking(move || vigem_windows::run_blocking(cfg, rx, shutdown))
            .await
            .map_err(|e| anyhow::anyhow!("Ошибка потока ViGEmBus: {}", e))?
    }

    #[cfg(not(windows))]
    {
        let _ = (cfg, rx, shutdown);
        anyhow::bail!("Бэкенд ViGEmBus поддерживается только на Windows.");
    }
}

#[cfg(windows)]
pub(crate) mod vigem_windows {
    use super::*;
    use anyhow::{anyhow, Context};
    use vigem_client::{Client, TargetId, XButtons, XGamepad, Xbox360Wired};

    // Стандартные битовые флаги Microsoft XInput (XUSB_GAMEPAD_*)
    const XUSB_DPAD_UP: u16 = 0x0001;
    const XUSB_DPAD_DOWN: u16 = 0x0002;
    const XUSB_DPAD_LEFT: u16 = 0x0004;
    const XUSB_DPAD_RIGHT: u16 = 0x0008;
    const XUSB_START: u16 = 0x0010;
    const XUSB_BACK: u16 = 0x0020;
    const XUSB_LEFT_THUMB: u16 = 0x0040;
    const XUSB_RIGHT_THUMB: u16 = 0x0080;
    const XUSB_LEFT_SHOULDER: u16 = 0x0100;
    const XUSB_RIGHT_SHOULDER: u16 = 0x0200;
    const XUSB_A: u16 = 0x1000;
    const XUSB_B: u16 = 0x2000;
    const XUSB_X: u16 = 0x4000;
    const XUSB_Y: u16 = 0x8000;

    fn map_stick_x(val: u8) -> i16 {
        if val == STICK_CENTER {
            return 0;
        }
        (((val as f32) - 128.0) / 127.0 * 32767.0)
            .round()
            .clamp(-32768.0, 32767.0) as i16
    }

    /// В `PadState` `ly = 0` означает «вперёд/вверх», а в XInput «вверх» — это `+32767`.
    fn map_stick_y_inverted(val: u8) -> i16 {
        if val == STICK_CENTER {
            return 0;
        }
        ((128.0 - (val as f32)) / 127.0 * 32767.0)
            .round()
            .clamp(-32768.0, 32767.0) as i16
    }

    /// Маппинг PlayStation -> Xbox 360 (SDL2 в Chiaki-ng возвращает 1:1 обратно в DualSense).
    fn pad_state_to_xgamepad(s: PadState) -> XGamepad {
        let mut raw: u16 = 0;

        if s.buttons & buttons::UP != 0 {
            raw |= XUSB_DPAD_UP;
        }
        if s.buttons & buttons::DOWN != 0 {
            raw |= XUSB_DPAD_DOWN;
        }
        if s.buttons & buttons::LEFT != 0 {
            raw |= XUSB_DPAD_LEFT;
        }
        if s.buttons & buttons::RIGHT != 0 {
            raw |= XUSB_DPAD_RIGHT;
        }
        if s.buttons & buttons::OPTIONS != 0 {
            raw |= XUSB_START;
        }
        if s.buttons & buttons::TOUCH_PAD != 0 {
            raw |= XUSB_BACK;
        }
        if s.buttons & buttons::L3 != 0 {
            raw |= XUSB_LEFT_THUMB;
        }
        if s.buttons & buttons::R3 != 0 {
            raw |= XUSB_RIGHT_THUMB;
        }
        if s.buttons & buttons::L1 != 0 {
            raw |= XUSB_LEFT_SHOULDER;
        }
        if s.buttons & buttons::R1 != 0 {
            raw |= XUSB_RIGHT_SHOULDER;
        }
        if s.buttons & buttons::CROSS != 0 {
            raw |= XUSB_A;
        }
        if s.buttons & buttons::CIRCLE != 0 {
            raw |= XUSB_B;
        }
        if s.buttons & buttons::SQUARE != 0 {
            raw |= XUSB_X;
        }
        if s.buttons & buttons::TRIANGLE != 0 {
            raw |= XUSB_Y;
        }

        XGamepad {
            buttons: XButtons(raw),
            left_trigger: s.l2,
            right_trigger: s.r2,
            thumb_lx: map_stick_x(s.lx),
            thumb_ly: map_stick_y_inverted(s.ly),
            thumb_rx: map_stick_x(s.rx),
            thumb_ry: map_stick_y_inverted(s.ry),
        }
    }

    #[repr(C)]
    #[derive(Default)]
    struct XInput {
        seq: u32,
        buttons: u16,
        l: u8,
        r: u8,
        sticks: [i16; 4],
    }
    #[link(name = "xinput")]
    extern "system" {
        fn XInputGetState(slot: u32, state: *mut XInput) -> u32;
    }
    fn read(slot: u32) -> Option<XInput> {
        let mut state = XInput::default();
        // XInput writes the fixed 16-byte XINPUT_STATE structure synchronously.
        (unsafe { XInputGetState(slot, &mut state) } == 0).then_some(state)
    }

    pub fn physical_input() -> impl Fn() -> bool {
        let slots: Vec<_> = (0..4).filter(|i| read(*i).is_some()).collect();
        move || {
            slots.iter().filter_map(|i| read(*i)).any(|v| {
                v.buttons != 0
                    || v.l > 35
                    || v.r > 35
                    || v.sticks.iter().any(|x| x.unsigned_abs() > 9000)
            })
        }
    }

    pub fn run_blocking(
        cfg: PadConfig,
        rx: watch::Receiver<Lease>,
        shutdown: Arc<AtomicBool>,
    ) -> Result<()> {
        let client = Client::connect().map_err(|e| {
            anyhow!(
                "Не удалось подключиться к драйверу ViGEmBus ({:?}). Убедитесь, что ViGEmBus установлен в Windows.",
                e
            )
        })?;

        let physical = physical_input();
        let mut target = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
        target.plugin().map_err(|e| {
            anyhow!(
                "Не удалось подключить виртуальный контроллер ViGEm: {:?}",
                e
            )
        })?;
        target.wait_ready().map_err(|e| {
            anyhow!(
                "Виртуальный контроллер ViGEm не перешёл в статус ready: {:?}",
                e
            )
        })?;

        info!(
            "ViGEmBus готов: подключён виртуальный геймпад (Xbox 360 -> Chiaki-ng -> PS5, {} Гц).",
            cfg.tick_hz
        );
        info!("Подсказка: держите окно Chiaki-ng открытым (или включите в Chiaki приём геймпада в фоне).");

        let tick_duration = Duration::from_secs_f64(1.0 / (cfg.tick_hz.max(1) as f64));

        while !shutdown.load(Ordering::Relaxed) {
            if physical() {
                let _ = target.update(&XGamepad::default());
                let _ = target.unplug();
                anyhow::bail!("Ручной ввод XInput. Управление возвращено игроку");
            }
            let state = rx.borrow().read();
            let report = pad_state_to_xgamepad(state);
            if let Err(e) = target.update(&report) {
                anyhow::bail!("Ошибка отправки состояния в ViGEmBus: {:?}", e);
            }
            std::thread::sleep(tick_duration);
        }

        // Гарантированный сброс в нейтраль перед отключением устройства
        let neutral = XGamepad::default();
        for _ in 0..3 {
            let _ = target.update(&neutral);
            std::thread::sleep(Duration::from_millis(16));
        }

        target
            .unplug()
            .context("Не удалось корректно отключить виртуальный геймпад ViGEm")?;
        info!("Виртуальный контроллер ViGEmBus сброшен в NEUTRAL и отключён.");
        Ok(())
    }
}

/// Запасной бэкенд: прямая отправка 16-байтных пакетов GPAD по TCP на взломанную PS5.
async fn run_ghostpad_loop(
    cfg: PadConfig,
    rx: watch::Receiver<Lease>,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let addr = format!("{}:{}", cfg.ghostpad_host, cfg.ghostpad_port);
    let tick_ms = (1000 / cfg.tick_hz.max(1)).max(1);
    let mut ticker = tokio::time::interval(Duration::from_millis(tick_ms));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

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
                    warn!(
                        "Не удалось подключиться к Ghostpad ({}): {}. Повтор через {} мс...",
                        addr, e, cfg.reconnect_delay_ms
                    );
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
        let state = rx.borrow().read();
        let packet = state.to_gpad_packet();

        if let Some(ref mut s) = stream {
            if let Err(e) = s.write_all(&packet).await {
                warn!("Потеряно TCP-соединение с PS5 ({}): {}", addr, e);
                stream = None;
            }
        }
    }

    if let Some(mut s) = stream {
        let zero = PadState::neutral().to_gpad_packet();
        for _ in 0..3 {
            let _ = s.write_all(&zero).await;
            tokio::time::sleep(Duration::from_millis(16)).await;
        }
        let _ = s.flush().await;
        info!("На PS5 отправлен пакет полного сброса Ghostpad (NEUTRAL).");
    }

    Ok(())
}

/// Тестовый прогон (Этап 3, Шаг 1): поочерёдное нажатие кнопок в главном меню PS5 через Chiaki-ng.
pub async fn run_pad_self_test(pad: PadHandle) {
    info!("=== Старт теста виртуального геймпада (переключитесь на окно Chiaki-ng в течение 3 секунд!) ===");
    tokio::time::sleep(Duration::from_secs(3)).await;

    let steps: &[(&str, PadState, u64)] = &[
        (
            "D-Pad ВПРАВО",
            PadState {
                buttons: buttons::RIGHT,
                ..PadState::neutral()
            },
            220,
        ),
        (
            "D-Pad ВПРАВО (ещё раз)",
            PadState {
                buttons: buttons::RIGHT,
                ..PadState::neutral()
            },
            220,
        ),
        (
            "D-Pad ВЛЕВО",
            PadState {
                buttons: buttons::LEFT,
                ..PadState::neutral()
            },
            220,
        ),
        (
            "D-Pad ВЛЕВО (возврат)",
            PadState {
                buttons: buttons::LEFT,
                ..PadState::neutral()
            },
            220,
        ),
        (
            "Левый стик ВПРАВО (LX=230)",
            PadState {
                lx: 230,
                ..PadState::neutral()
            },
            350,
        ),
        (
            "Левый стик ВЛЕВО (LX=25)",
            PadState {
                lx: 25,
                ..PadState::neutral()
            },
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
