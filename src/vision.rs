use crate::capture::RawFrame;
use crate::config::{NormRect, VisionConfig};
use anyhow::{anyhow, Result};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::RgbImage;
use std::time::{Duration, Instant};

/// Режим подготовки зрения:
/// - `Standard`: общий кадр 448x256 с сохранением пропорций.
/// - `HuntZoom`: вырезка центра исходного кадра 1:1 без масштабирования (Этап 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisionMode {
    Standard,
    HuntZoom,
}

impl Default for VisionMode {
    fn default() -> Self {
        Self::Standard
    }
}

/// Готовый кадр для отправки в VLM + компактный слепок яркости для детектора застревания
/// + опциональный чёткий кроп субтитров / SFX (режим для глухих) для контура «Сознание».
pub struct PreparedFrame {
    pub base64_jpeg: String,
    pub subtitles_base64_jpeg: Option<String>,
    pub luma_32x32: [u8; 1024],
    pub process_time: Duration,
    pub jpeg_bytes: usize,
}

/// Преобразует сырой RGBA-кадр в 448x256 JPEG+Base64 с сохранением пропорций.
/// Если `include_subtitles == true` и в нижней полосе обнаружен контрастный текст субтитров,
/// дополнительно вырезает эту полосу 1:1 без потери резкости.
pub fn prepare_frame(
    raw: &RawFrame,
    cfg: &VisionConfig,
    mode: VisionMode,
    include_subtitles: bool,
) -> Result<PreparedFrame> {
    let start = Instant::now();

    if raw.width == 0 || raw.height == 0 {
        return Err(anyhow!("Пустой кадр (0x0)"));
    }

    // Быстрое преобразование RGBA -> RGB за один проход
    let pixel_count = (raw.width as usize) * (raw.height as usize);
    let mut rgb_buf = Vec::with_capacity(pixel_count * 3);
    for chunk in raw.rgba.chunks_exact(4) {
        rgb_buf.push(chunk[0]);
        rgb_buf.push(chunk[1]);
        rgb_buf.push(chunk[2]);
    }

    let full_img = RgbImage::from_raw(raw.width, raw.height, rgb_buf).ok_or_else(|| {
        anyhow!(
            "Несовпадение размера буфера кадра {}x{}",
            raw.width,
            raw.height
        )
    })?;

    let out_size = cfg.output_size.clamp(160, 960);
    let (w, h) = (out_size, (out_size * 9 / 16).next_multiple_of(16));
    let mut canvas = RgbImage::new(w, h);
    let scale = (w as f32 / raw.width as f32).min(h as f32 / raw.height as f32);
    let sw = ((raw.width as f32 * scale).round() as u32).clamp(1, w);
    let sh = ((raw.height as f32 * scale).round() as u32).clamp(1, h);
    let scaled = imageops::resize(&full_img, sw, sh, FilterType::Triangle);
    imageops::replace(
        &mut canvas,
        &scaled,
        ((w - sw) / 2).into(),
        ((h - sh) / 2).into(),
    );
    if mode == VisionMode::HuntZoom {
        let cw = raw.width / 2;
        let ch = raw.height / 2;
        if cw > 0 && ch > 0 {
            let center = imageops::crop_imm(&full_img, cw / 2, ch / 2, cw, ch).to_image();
            let zoom = imageops::resize(&center, sw, sh, FilterType::Triangle);
            imageops::replace(
                &mut canvas,
                &zoom,
                ((w - sw) / 2).into(),
                ((h - sh) / 2).into(),
            );
        }
    }
    // Опциональный чёткий кроп полосы субтитров / SFX (режим для глухих) для «Сознания»
    let subtitles_base64_jpeg = if include_subtitles && cfg.subtitles_enabled {
        let sub_crop = crop_norm(&full_img, &cfg.subtitles_crop);
        if estimate_luma_stddev(&sub_crop) >= cfg.subtitles_min_contrast {
            let mut sub_buf = Vec::with_capacity(16 * 1024);
            let mut sub_enc =
                JpegEncoder::new_with_quality(&mut sub_buf, cfg.subtitles_jpeg_quality);
            sub_enc.encode_image(&sub_crop)?;
            Some(BASE64.encode(&sub_buf))
        } else {
            None
        }
    } else {
        None
    };

    // Считаем 32x32 отпечаток яркости (luma) для failsafe-детектора застревания
    let luma_32x32 = compute_luma_fingerprint(&canvas);

    // Кодируем основной кадр в JPEG
    let mut jpeg_buf = Vec::with_capacity(24 * 1024);
    let mut encoder = JpegEncoder::new_with_quality(&mut jpeg_buf, cfg.jpeg_quality);
    encoder.encode_image(&canvas)?;

    let jpeg_bytes = jpeg_buf.len();
    let base64_jpeg = BASE64.encode(&jpeg_buf);

    Ok(PreparedFrame {
        base64_jpeg,
        subtitles_base64_jpeg,
        luma_32x32,
        process_time: start.elapsed(),
        jpeg_bytes,
    })
}

fn crop_norm(img: &RgbImage, rect: &NormRect) -> RgbImage {
    let w = img.width() as f32;
    let h = img.height() as f32;

    let x = (rect.x.clamp(0.0, 0.99) * w).round() as u32;
    let y = (rect.y.clamp(0.0, 0.99) * h).round() as u32;
    let cw = ((rect.w.clamp(0.01, 1.0) * w).round() as u32)
        .max(1)
        .min(img.width().saturating_sub(x).max(1));
    let ch = ((rect.h.clamp(0.01, 1.0) * h).round() as u32)
        .max(1)
        .min(img.height().saturating_sub(y).max(1));

    imageops::crop_imm(img, x, y, cw, ch).to_image()
}

/// Быстрая оценка стандартного отклонения яркости по сетке (шаг 4px) —
/// помогает отсеивать пустую однотонную область субтитров без лишних токенов.
fn estimate_luma_stddev(img: &RgbImage) -> f32 {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return 0.0;
    }

    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut count = 0u64;

    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x < w {
            let p = img.get_pixel(x, y);
            let luma =
                ((77u32 * p[0] as u32 + 150u32 * p[1] as u32 + 29u32 * p[2] as u32) >> 8) as f64;
            sum += luma;
            sum_sq += luma * luma;
            count += 1;
            x += 4;
        }
        y += 4;
    }

    if count == 0 {
        return 0.0;
    }
    let mean = sum / (count as f64);
    let var = (sum_sq / (count as f64) - mean * mean).max(0.0);
    var.sqrt() as f32
}

/// Быстрая субдискретизация в 32x32 оттенков серого (BT.601 luma) для failsafe.
fn compute_luma_fingerprint(img: &RgbImage) -> [u8; 1024] {
    let mut out = [0u8; 1024];
    let w = img.width().max(1);
    let h = img.height().max(1);

    for gy in 0..32u32 {
        let sy = (gy * h) / 32;
        for gx in 0..32u32 {
            let sx = (gx * w) / 32;
            let p = img.get_pixel(sx, sy);
            let luma =
                ((77u32 * p[0] as u32 + 150u32 * p[1] as u32 + 29u32 * p[2] as u32) >> 8) as u8;
            out[(gy * 32 + gx) as usize] = luma;
        }
    }
    out
}
