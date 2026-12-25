mod brain;
mod capture;
mod config;
mod driver;
mod failsafe;
mod llm_client;
mod macros;
mod ps5_pad;
mod vision;

use crate::brain::{run_brain, LoadedPrompts};
use crate::capture::spawn_capture;
use crate::config::AppConfig;
use crate::driver::ensure_vigem_driver;
use crate::failsafe::EmergencyResetGuard;
use crate::llm_client::LlmClient;
use crate::ps5_pad::{create_pad_channel, run_pad_loop, run_pad_self_test};
use crate::vision::{prepare_frame, VisionMode};
use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "ps5-vlm-agent",
    about = "Автономный ИИ-агент для PS5 (Rust + Qwen3-VL + Chiaki-ng + ViGEmBus)"
)]
struct Cli {
    /// Путь к файлу конфигурации
    #[arg(short, long, default_value = "config.toml")]
    config: PathBuf,

    /// Принудительный режим без отправки нажатий геймпада
    #[arg(long)]
    dry_run: bool,

    /// Тест Шага 1: поочерёдно нажать кнопки через ViGEmBus в окне Chiaki-ng и выйти
    #[arg(long)]
    test_pad: bool,

    /// Тест Шага 2: замерить время захвата Chiaki + ресайза 336x336 + JPEG/Base64 (30 кадров)
    #[arg(long)]
    bench_vision: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .compact()
        .init();

    let cli = Cli::parse();
    let mut cfg = AppConfig::load(&cli.config)?;
    if cli.dry_run {
        cfg.pad.dry_run = true;
    }

    info!(
        "Запуск ps5-vlm-agent | backend={:?} | LLM={}",
        cfg.pad.backend, cfg.llm.base_url
    );

    // Автопроверка драйвера ViGEmBus (кроме бенчмарка зрения, где геймпад не используется)
    if !cli.bench_vision {
        ensure_vigem_driver(&cfg.pad).await?;
    }

    let shutdown = Arc::new(AtomicBool::new(false));
    let (pad_handle, pad_rx) = create_pad_channel(&cfg.pad);

    // RAII-защита: при завершении/панике сбросит кнопки геймпада в нейтраль
    let _emergency_guard = EmergencyResetGuard::new(pad_handle.clone());

    // Перехват Ctrl+C для корректного сброса кнопок и отключения виртуального контроллера
    {
        let shutdown_sig = shutdown.clone();
        let pad_sig = pad_handle.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                warn!("Получен Ctrl+C — останавливаю агента и отключаю виртуальный геймпад...");
                pad_sig.release_all();
                shutdown_sig.store(true, Ordering::SeqCst);
            }
        });
    }

    // Режим тестирования Шага 1 (проверка ViGEmBus -> Chiaki-ng -> PS5)
    if cli.test_pad {
        let pad_task = tokio::spawn(run_pad_loop(cfg.pad.clone(), pad_rx, shutdown.clone()));
        tokio::time::sleep(Duration::from_millis(600)).await;
        run_pad_self_test(pad_handle.clone()).await;
        shutdown.store(true, Ordering::SeqCst);
        let _ = pad_task.await;
        return Ok(());
    }

    // Запускаем захват окна Chiaki-ng
    let frame_rx = spawn_capture(cfg.capture.clone(), shutdown.clone())?;

    // Режим тестирования Шага 2 (бенчмарк зрения, цель < 5 мс)
    if cli.bench_vision {
        info!("=== Бенчмарк захвата и подготовки кадров (30 итераций) ===");
        let mut collected = 0u32;
        let mut total_ms = 0.0f64;

        while collected < 30 && !shutdown.load(Ordering::Relaxed) {
            if let Some(raw) = frame_rx.borrow().clone() {
                match prepare_frame(&raw, &cfg.vision, VisionMode::Standard, false) {
                    Ok(prep) => {
                        let ms = prep.process_time.as_secs_f64() * 1000.0;
                        total_ms += ms;
                        collected += 1;
                        info!(
                            "Кадр #{:02}: {}x{} -> 336x336 JPEG ({} Б) за {:.2} мс",
                            collected, raw.width, raw.height, prep.jpeg_bytes, ms
                        );
                    }
                    Err(e) => error!("Ошибка обработки кадра: {:#}", e),
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        if collected > 0 {
            info!(
                "Среднее время vision-пайплайна: {:.2} мс",
                total_ms / collected as f64
            );
        }
        shutdown.store(true, Ordering::SeqCst);
        return Ok(());
    }

    // Полный запуск агента
    let prompts = LoadedPrompts::load(&cfg)?;
    let llm = LlmClient::new(cfg.llm.clone())?;

    let pad_task = tokio::spawn(run_pad_loop(cfg.pad.clone(), pad_rx, shutdown.clone()));

    let brain_result = run_brain(
        cfg,
        prompts,
        llm,
        frame_rx,
        pad_handle.clone(),
        shutdown.clone(),
    )
    .await;

    shutdown.store(true, Ordering::SeqCst);
    pad_handle.release_all();

    if let Ok(Err(e)) = pad_task.await {
        error!("Фоновый цикл геймпада завершился с ошибкой: {:#}", e);
    }

    brain_result
}
