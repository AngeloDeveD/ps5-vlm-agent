use crate::config::{PadBackend, PadConfig};
use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use std::io::Write as StdWrite;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tracing::{info, warn};

/// Проверяет наличие драйвера ViGEmBus в Windows.
/// Если драйвер не установлен — пишет в терминал, скачивает официальный установщик с прогрессом
/// и (если включено `auto_launch_installer`) запускает установку с запросом UAC.
pub async fn ensure_vigem_driver(cfg: &PadConfig) -> Result<()> {
    if cfg.dry_run || cfg.backend != PadBackend::Vigem {
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        return Ok(());
    }

    #[cfg(windows)]
    {
        if is_vigem_installed().await {
            info!("Драйвер ViGEmBus обнаружен и готов к работе.");
            return Ok(());
        }

        warn!("Драйвер ViGEmBus не найден в системе!");

        if !cfg.auto_download_driver {
            return Err(anyhow!(
                "Драйвер ViGEmBus не установлен (auto_download_driver = false). Скачайте его вручную: {}",
                cfg.vigem_installer_url
            ));
        }

        let file_name = cfg
            .vigem_installer_url
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty() && s.ends_with(".exe"))
            .unwrap_or("ViGEmBus_1.22.0_x64_x86_arm64.exe");

        let drivers_dir = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("drivers");
        let dest_path = drivers_dir.join(file_name);

        if dest_path.exists()
            && std::fs::metadata(&dest_path)
                .map(|m| m.len() > 1_000_000)
                .unwrap_or(false)
        {
            info!(
                "Установщик драйвера уже скачан локально: {}",
                dest_path.display()
            );
        } else {
            info!(
                "Качаю драйвер ViGEmBus ({}) -> {}",
                cfg.vigem_installer_url,
                dest_path.display()
            );
            download_with_progress(&cfg.vigem_installer_url, &dest_path).await?;
            info!("Драйвер ViGEmBus успешно скачан: {}", dest_path.display());
        }

        if !cfg.auto_launch_installer {
            return Err(anyhow!(
                "Установщик скачан в {}. Запустите его для установки ViGEmBus, затем перезапустите ps5-vlm-agent.",
                dest_path.display()
            ));
        }

        info!("Запускаю установщик ViGEmBus (подтвердите окно UAC и пройдите мастер установки)...");
        launch_installer_elevated(&dest_path).await?;

        // Даём Windows пару секунд на инициализацию системной шины драйвера
        tokio::time::sleep(Duration::from_secs(2)).await;

        if is_vigem_installed().await {
            info!("Драйвер ViGEmBus успешно установлен и отвечает! Продолжаю запуск агента...");
            Ok(())
        } else {
            Err(anyhow!(
                "Установщик закрыт, но драйвер ViGEmBus пока не отвечает. Если установка прошла успешно — перезагрузите ПК и запустите ps5-vlm-agent снова. Файл установщика: {}",
                dest_path.display()
            ))
        }
    }
}

#[cfg(windows)]
async fn is_vigem_installed() -> bool {
    tokio::task::spawn_blocking(|| vigem_client::Client::connect().is_ok())
        .await
        .unwrap_or(false)
}

#[cfg(windows)]
async fn download_with_progress(url: &str, dest_path: &Path) -> Result<()> {
    if let Some(parent) = dest_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("Не удалось создать папку {:?}", parent))?;
    }

    let client = Client::builder()
        .user_agent("ps5-vlm-agent/0.2")
        .timeout(Duration::from_secs(120))
        .build()
        .context("Не удалось создать HTTP-клиент для загрузки драйвера")?;

    let mut resp = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("Ошибка подключения при скачивании {}", url))?;

    if !resp.status().is_success() {
        return Err(anyhow!(
            "Сервер вернул ошибку HTTP {} при скачивании драйвера ({})",
            resp.status(),
            url
        ));
    }

    let total_size = resp.content_length();
    let part_path = dest_path.with_extension("exe.part");
    let mut file = tokio::fs::File::create(&part_path)
        .await
        .with_context(|| format!("Не удалось создать временный файл {:?}", part_path))?;

    let mut downloaded: u64 = 0;

    while let Some(chunk) = resp
        .chunk()
        .await
        .context("Ошибка при чтении потока загрузки драйвера")?
    {
        file.write_all(&chunk)
            .await
            .context("Ошибка записи файла драйвера на диск")?;
        downloaded += chunk.len() as u64;

        let mb_done = downloaded as f64 / (1024.0 * 1024.0);
        if let Some(total) = total_size {
            let mb_total = total as f64 / (1024.0 * 1024.0);
            let pct = (downloaded as f64 / total.max(1) as f64) * 100.0;
            print!(
                "\r  Скачивание ViGEmBus: {:.2} / {:.2} МБ ({:.0}%)   ",
                mb_done, mb_total, pct
            );
        } else {
            print!("\r  Скачивание ViGEmBus: {:.2} МБ   ", mb_done);
        }
        let _ = std::io::stdout().flush();
    }
    println!();

    file.flush().await?;
    drop(file);

    if downloaded < 100_000 {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(anyhow!(
            "Скачанный файл слишком мал ({} байт) — возможно, ссылка недоступна.",
            downloaded
        ));
    }

    if dest_path.exists() {
        let _ = tokio::fs::remove_file(dest_path).await;
    }
    tokio::fs::rename(&part_path, dest_path)
        .await
        .with_context(|| format!("Не удалось переименовать {:?} в {:?}", part_path, dest_path))?;

    Ok(())
}

#[cfg(windows)]
async fn launch_installer_elevated(installer_path: &Path) -> Result<()> {
    let escaped = installer_path.to_string_lossy().replace('\'', "''");
    let ps_cmd = format!(
        "Start-Process -FilePath '{}' -Verb RunAs -Wait",
        escaped
    );

    let status = tokio::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_cmd])
        .status()
        .await
        .context("Не удалось запустить установщик драйвера через PowerShell (UAC)")?;

    if !status.success() {
        warn!(
            "PowerShell завершил запуск установщика с кодом {:?} (возможно, отменён UAC).",
            status.code()
        );
    }

    Ok(())
}
