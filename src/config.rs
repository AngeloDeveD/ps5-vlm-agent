use anyhow::{Context, Result};
use serde::Deserialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct AppConfig {
    pub pad: PadConfig,
    pub capture: CaptureConfig,
    pub vision: VisionConfig,
    pub llm: LlmConfig,
    pub failsafe: FailsafeConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PadBackend {
    Vigem,
    Ghostpad,
}

impl Default for PadBackend {
    fn default() -> Self {
        Self::Vigem
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct PadConfig {
    #[serde(default)]
    pub backend: PadBackend,
    pub tick_hz: u64,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default = "default_ghostpad_host")]
    pub ghostpad_host: String,
    #[serde(default = "default_ghostpad_port")]
    pub ghostpad_port: u16,
    #[serde(default = "default_reconnect_delay_ms")]
    pub reconnect_delay_ms: u64,
}

fn default_ghostpad_host() -> String {
    "192.168.1.50".to_string()
}

fn default_ghostpad_port() -> u16 {
    6967
}

fn default_reconnect_delay_ms() -> u64 {
    1000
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
    #[serde(default = "default_true")]
    pub subtitles_enabled: bool,
    #[serde(default = "default_sub_quality")]
    pub subtitles_jpeg_quality: u8,
    #[serde(default = "default_sub_contrast")]
    pub subtitles_min_contrast: f32,
    pub subtitles_crop: NormRect,
}

fn default_true() -> bool {
    true
}

fn default_sub_quality() -> u8 {
    85
}

fn default_sub_contrast() -> f32 {
    14.0
}

#[derive(Debug, Clone, Deserialize)]
pub struct LlmConfig {
    pub base_url: String,
    pub model: String,
    pub motor_fps: u32,
    pub motor_timeout_ms: u64,
    pub consciousness_timeout_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FailsafeConfig {
    pub frame_stale_timeout_ms: u64,
}

impl AppConfig {
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self> {
        let content = fs::read_to_string(path.as_ref()).with_context(|| {
            format!("Не удалось прочитать файл конфигурации {:?}", path.as_ref())
        })?;
        let cfg: AppConfig =
            toml::from_str(&content).with_context(|| "Ошибка парсинга config.toml")?;
        Ok(cfg)
    }
}
