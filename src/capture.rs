use crate::config::CaptureConfig;
use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tracing::{error, info, warn};

/// Сырой кадр RGBA, полученный из окна Chiaki-ng.
#[derive(Debug)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub captured_at: Instant,
}

pub type FrameReceiver = watch::Receiver<Option<Arc<RawFrame>>>;

/// Запускает фоновый поток захвата окна Chiaki-ng через Windows Graphics Capture API.
/// Использует `tokio::sync::watch` — хранится только самый свежий кадр без очереди.
pub fn spawn_capture(cfg: CaptureConfig, shutdown: Arc<AtomicBool>) -> Result<FrameReceiver> {
    let (tx, rx) = watch::channel(None);

    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("wgc-chiaki-capture".to_string())
            .spawn(move || {
                if let Err(e) = windows_impl::run_capture_blocking(cfg, tx, shutdown) {
                    error!("Критическая ошибка захвата окна Chiaki: {:#}", e);
                }
            })?;
    }

    #[cfg(not(windows))]
    {
        let _ = (cfg, tx, shutdown);
        warn!(
            "Модуль windows-capture активен только на Windows. Сборка выполнена в режиме заглушки."
        );
    }

    Ok(rx)
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use anyhow::anyhow;
    use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
    use windows_capture::frame::Frame;
    use windows_capture::graphics_capture_api::InternalCaptureControl;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DrawBorderSettings, Settings,
    };
    use windows_capture::window::Window;

    struct CaptureFlags {
        tx: watch::Sender<Option<Arc<RawFrame>>>,
        shutdown: Arc<AtomicBool>,
        min_frame_interval: Duration,
    }

    struct ChiakiCaptureHandler {
        tx: watch::Sender<Option<Arc<RawFrame>>>,
        shutdown: Arc<AtomicBool>,
        min_frame_interval: Duration,
        last_sent: Instant,
    }

    impl GraphicsCaptureApiHandler for ChiakiCaptureHandler {
        type Flags = CaptureFlags;
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn new(ctx: Context<Self::Flags>) -> std::result::Result<Self, Self::Error> {
            Ok(Self {
                tx: ctx.flags.tx,
                shutdown: ctx.flags.shutdown,
                min_frame_interval: ctx.flags.min_frame_interval,
                last_sent: Instant::now() - Duration::from_secs(1),
            })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame,
            capture_control: InternalCaptureControl,
        ) -> std::result::Result<(), Self::Error> {
            if self.shutdown.load(Ordering::Relaxed) {
                capture_control.stop();
                return Ok(());
            }

            let now = Instant::now();
            if now.duration_since(self.last_sent) < self.min_frame_interval {
                return Ok(());
            }

            let width = frame.width();
            let height = frame.height();
            if width == 0 || height == 0 {
                return Ok(());
            }

            let mut fb = frame.buffer()?;
            let raw = fb.as_raw_buffer();

            // Корректно снимаем возможное DX11-выравнивание строк (row pitch / padding)
            let row_bytes = (width as usize) * 4;
            let total_rows = height as usize;
            let expected_compact = row_bytes * total_rows;

            let rgba = if raw.len() == expected_compact {
                raw.to_vec()
            } else {
                let stride = raw.len() / total_rows;
                let mut unpadded = Vec::with_capacity(expected_compact);
                for y in 0..total_rows {
                    let start = y * stride;
                    let end = start + row_bytes;
                    if end <= raw.len() {
                        unpadded.extend_from_slice(&raw[start..end]);
                    }
                }
                unpadded
            };

            if rgba.len() == expected_compact {
                let raw_frame = Arc::new(RawFrame {
                    width,
                    height,
                    rgba,
                    captured_at: now,
                });
                let _ = self.tx.send(Some(raw_frame));
                self.last_sent = now;
            }

            Ok(())
        }

        fn on_closed(&mut self) -> std::result::Result<(), Self::Error> {
            let _ = self.tx.send(None);
            warn!("Окно Chiaki-ng закрыто — сессия захвата завершена.");
            Ok(())
        }
    }

    pub fn run_capture_blocking(
        cfg: CaptureConfig,
        tx: watch::Sender<Option<Arc<RawFrame>>>,
        shutdown: Arc<AtomicBool>,
    ) -> Result<()> {
        info!(
            "Поиск окна с заголовком, содержащим \"{}\"...",
            cfg.window_title
        );

        let window = loop {
            if shutdown.load(Ordering::Relaxed) {
                return Ok(());
            }
            match Window::from_contains_name(&cfg.window_title) {
                Ok(w) => {
                    let title = w.title().unwrap_or_else(|_| cfg.window_title.clone());
                    info!("Найдено окно для захвата: \"{}\"", title);
                    break w;
                }
                Err(_) => {
                    warn!(
                        "Окно \"{}\" не найдено. Откройте Chiaki-ng — повтор через 2 сек...",
                        cfg.window_title
                    );
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        };

        let fps = cfg.max_capture_fps.max(1);
        let flags = CaptureFlags {
            tx,
            shutdown,
            min_frame_interval: Duration::from_secs_f64(1.0 / (fps as f64)),
        };

        let settings = Settings::new(
            window,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            ColorFormat::Rgba8,
            flags,
        );

        ChiakiCaptureHandler::start(settings)
            .map_err(|e| anyhow!("Windows Graphics Capture error: {:?}", e))?;

        Ok(())
    }
}
