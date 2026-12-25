use anyhow::{Context, Result};
use serde::Deserialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct AppConfig {
    pub ps5: Ps5Config,
    pub capture: CaptureConfig,
    pub vision: VisionConfig,
    pub llm: LlmConfig,
    pub prompts: PromptsConfig,
    pub failsafe: FailsafeConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Ps5Config {
    pub host: String,
    pub port: u16,
    pub tick_hz: u64,
    pub reconnect_delay_ms: u64,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaptureConfig {
    pub window_title: String,
    pub max_capture_fps: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VisionConfig {
    pub output_size: u32,
    pub jpeg_quality: u8,
    pub inset_size: u32,
    pub minimap_crop: NormRect,
    pub hud_crop: NormRect,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LlmConfig {
    pub base_url: String,
    pub model: String,
    pub motor_fps: u32,
    pub consciousness_interval_ms: u64,
    pub motor_timeout_ms: u64,
    pub consciousness_timeout_ms: u64,
    pub motor_temperature: f32,
    pub consciousness_temperature: f32,
    pub motor_max_tokens: u32,
    pub consciousness_max_tokens: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PromptsConfig {
    pub persona_path: String,
    pub motor_skill_path: String,
    pub map_points_path: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FailsafeConfig {
    pub stagnation_threshold_sec: f32,
    pub pixel_diff_threshold: f32,
    pub unstuck_duration_ms: u64,
    pub frame_stale_timeout_ms: u64,
}

impl AppConfig {
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self> {
        let content = fs::read_to_string(path.as_ref())
            .with_context(|| format!("Не удалось прочитать файл конфигурации {:?}", path.as_ref()))?;
        let cfg: AppConfig = toml::from_str(&content)
            .with_context(|| "Ошибка парсинга config.toml")?;
        Ok(cfg)
    }
}
