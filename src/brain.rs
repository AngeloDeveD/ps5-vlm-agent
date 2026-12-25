use crate::capture::FrameReceiver;
use crate::config::AppConfig;
use crate::failsafe::StagnationDetector;
use crate::llm_client::LlmClient;
use crate::macros::{blend_pad_state, ControlMode, MacroAction};
use crate::ps5_pad::PadHandle;
use crate::vision::{prepare_frame, VisionMode};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::VecDeque;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tracing::{debug, info, warn};

/// Точка интереса с интерактивной карты (Этап 4: data/map_points.json).
#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct MapPoint {
    pub id: String,
    pub name: String,
    pub category: String,
    pub x: f32,
    pub y: f32,
    pub description: String,
}

/// Общая оперативная память между контурами «Сознание» и «Моторика».
pub struct AgentMemory {
    pub current_goal: String,
    pub diary: VecDeque<String>,
    pub last_actions: VecDeque<MacroAction>,
    pub control_mode: ControlMode,
    pub vision_mode: VisionMode,
    pub map_points: Vec<MapPoint>,
    pub active_map_idx: usize,
}

impl AgentMemory {
    pub fn new(map_points: Vec<MapPoint>) -> Self {
        Self {
            current_goal: "осмотреться и спокойно двигаться вперёд".to_string(),
            diary: VecDeque::with_capacity(6),
            last_actions: VecDeque::with_capacity(4),
            control_mode: ControlMode::OnFoot,
            vision_mode: VisionMode::Standard,
            map_points,
            active_map_idx: 0,
        }
    }

    pub fn push_thought(&mut self, thought: String) {
        if self.diary.len() >= 5 {
            self.diary.pop_front();
        }
        self.diary.push_back(thought);
    }

    pub fn push_action(&mut self, action: MacroAction) {
        if self.last_actions.len() >= 3 {
            self.last_actions.pop_front();
        }
        self.last_actions.push_back(action);
    }

    pub fn current_map_hint(&self) -> Option<String> {
        let pt = self.map_points.get(self.active_map_idx)?;
        Some(format!(
            "Ориентир «{}» ({}): {}",
            pt.name, pt.category, pt.description
        ))
    }
}

pub struct LoadedPrompts {
    pub persona_ru: String,
    pub motor_skill: String,
    pub map_points: Vec<MapPoint>,
}

impl LoadedPrompts {
    pub fn load(cfg: &AppConfig) -> Result<Self> {
        let persona_ru = fs::read_to_string(&cfg.prompts.persona_path)
            .with_context(|| format!("Не удалось загрузить {}", cfg.prompts.persona_path))?;
        let motor_skill = fs::read_to_string(&cfg.prompts.motor_skill_path)
            .with_context(|| format!("Не удалось загрузить {}", cfg.prompts.motor_skill_path))?;

        let map_points = match fs::read_to_string(&cfg.prompts.map_points_path) {
            Ok(raw) => serde_json::from_str::<Vec<MapPoint>>(&raw).unwrap_or_else(|e| {
                warn!("Не удалось разобрать {}: {}", cfg.prompts.map_points_path, e);
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };

        Ok(Self {
            persona_ru,
            motor_skill,
            map_points,
        })
    }
}

/// Запускает оба параллельных контура мозга: «Сознание» (раз в 2-3с) и «Моторика» (15-20 Гц).
pub async fn run_brain(
    cfg: AppConfig,
    prompts: LoadedPrompts,
    llm: LlmClient,
    frame_rx: FrameReceiver,
    pad: PadHandle,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let memory = Arc::new(RwLock::new(AgentMemory::new(prompts.map_points)));

    let consciousness_task = tokio::spawn(run_consciousness_loop(
        cfg.clone(),
        prompts.persona_ru,
        llm.clone(),
        frame_rx.clone(),
        memory.clone(),
        shutdown.clone(),
    ));

    let motor_task = tokio::spawn(run_motor_loop(
        cfg,
        prompts.motor_skill,
        llm,
        frame_rx,
        pad,
        memory,
        shutdown,
    ));

    let (c_res, m_res) = tokio::join!(consciousness_task, motor_task);
    if let Err(e) = c_res {
        warn!("Задача Сознания завершилась с ошибкой join: {}", e);
    }
    if let Err(e) = m_res {
        warn!("Задача Моторики завершилась с ошибкой join: {}", e);
    }

    Ok(())
}

/// Медленный контур «Сознание»: формирует внутренний монолог, читает субтитры/SFX и обновляет цель.
async fn run_consciousness_loop(
    cfg: AppConfig,
    persona_prompt: String,
    llm: LlmClient,
    frame_rx: FrameReceiver,
    memory: Arc<RwLock<AgentMemory>>,
    shutdown: Arc<AtomicBool>,
) {
    let interval = Duration::from_millis(cfg.llm.consciousness_interval_ms.max(500));

    while !shutdown.load(Ordering::Relaxed) {
        let cycle_start = Instant::now();

        let maybe_frame = frame_rx.borrow().clone();
        if let Some(raw_frame) = maybe_frame {
            let vision_mode = memory.read().await.vision_mode;
            match prepare_frame(&raw_frame, &cfg.vision, vision_mode, true) {
                Ok(prepared) => {
                    let (diary_snapshot, map_hint) = {
                        let mem = memory.read().await;
                        (
                            mem.diary.iter().cloned().collect::<Vec<_>>(),
                            mem.current_map_hint(),
                        )
                    };

                    let has_subs = prepared.subtitles_base64_jpeg.is_some();

                    match llm
                        .query_consciousness(
                            &persona_prompt,
                            &diary_snapshot,
                            map_hint.as_deref(),
                            &prepared.base64_jpeg,
                            prepared.subtitles_base64_jpeg.as_deref(),
                        )
                        .await
                    {
                        Ok(out) => {
                            let mut mem = memory.write().await;
                            mem.push_thought(out.thought.clone());
                            mem.current_goal = out.goal.clone();
                            if let Some(cm) = out.control_mode {
                                mem.control_mode = cm;
                            }
                            if let Some(vm) = out.vision_mode {
                                mem.vision_mode = vm;
                            }

                            info!(
                                "🧠 [СОЗНАНИЕ | {} мс | {:?}/{:?} | subs={}]\n    Мысль: {}\n    Цель:  {}",
                                out.latency.as_millis(),
                                mem.control_mode,
                                mem.vision_mode,
                                if has_subs { "on" } else { "off" },
                                out.thought,
                                out.goal
                            );
                        }
                        Err(e) => {
                            warn!("[СОЗНАНИЕ] Ошибка запроса к VLM: {:#}", e);
                        }
                    }
                }
                Err(e) => {
                    warn!("[СОЗНАНИЕ] Ошибка подготовки кадра: {:#}", e);
                }
            }
        } else {
            debug!("[СОЗНАНИЕ] Ожидание первого кадра от Chiaki-ng...");
        }

        let elapsed = cycle_start.elapsed();
        if elapsed < interval {
            tokio::time::sleep(interval - elapsed).await;
        }
    }
}

/// Быстрый контур «Моторика»: кадр -> 1 токен действия (0..7) -> плавное нажатие через ViGEmBus.
async fn run_motor_loop(
    cfg: AppConfig,
    motor_prompt: String,
    llm: LlmClient,
    frame_rx: FrameReceiver,
    pad: PadHandle,
    memory: Arc<RwLock<AgentMemory>>,
    shutdown: Arc<AtomicBool>,
) {
    let target_period = Duration::from_secs_f64(1.0 / (cfg.llm.motor_fps.max(1) as f64));
    let stale_limit = Duration::from_millis(cfg.failsafe.frame_stale_timeout_ms);
    let mut detector = StagnationDetector::new(cfg.failsafe.clone());

    while !shutdown.load(Ordering::Relaxed) {
        let cycle_start = Instant::now();

        let maybe_frame = frame_rx.borrow().clone();
        let Some(raw_frame) = maybe_frame else {
            pad.release_all();
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };

        // Защита от зависания видеопотока Chiaki
        if raw_frame.captured_at.elapsed() > stale_limit {
            warn!(
                "[FAILSAFE] Кадр Chiaki устарел ({} мс) — отпускаю все кнопки!",
                raw_frame.captured_at.elapsed().as_millis()
            );
            pad.release_all();
            tokio::time::sleep(Duration::from_millis(150)).await;
            continue;
        }

        let (goal, last_actions, control_mode, vision_mode) = {
            let mem = memory.read().await;
            (
                mem.current_goal.clone(),
                mem.last_actions.iter().copied().collect::<Vec<_>>(),
                mem.control_mode,
                mem.vision_mode,
            )
        };

        // Быстрому контуру субтитры не нужны — экономим время и токены
        let prepared = match prepare_frame(&raw_frame, &cfg.vision, vision_mode, false) {
            Ok(p) => p,
            Err(e) => {
                warn!("[МОТОРИКА] Ошибка обработки кадра: {:#}", e);
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };

        let now = Instant::now();
        let chosen_action = if let Some(override_act) = detector.active_override(now) {
            override_act
        } else {
            match llm
                .query_motor(&motor_prompt, &goal, &last_actions, &prepared.base64_jpeg)
                .await
            {
                Ok(dec) => {
                    let final_act = detector
                        .update(&prepared.luma_32x32, dec.action, Instant::now())
                        .unwrap_or(dec.action);

                    info!(
                        "🎮 [МОТОРИКА] act={} (tok='{}') | vision={:.1}мс | llm={}мс | total={}мс",
                        final_act,
                        dec.raw_token,
                        prepared.process_time.as_secs_f32() * 1000.0,
                        dec.latency.as_millis(),
                        cycle_start.elapsed().as_millis()
                    );
                    final_act
                }
                Err(e) => {
                    warn!("[МОТОРИКА] Ошибка LLM (сброс в IDLE): {:#}", e);
                    MacroAction::Idle
                }
            }
        };

        let target_pad = chosen_action.to_pad_state(control_mode);
        let blended = blend_pad_state(pad.current_state(), target_pad, 0.72);
        pad.set_state(blended);

        {
            let mut mem = memory.write().await;
            mem.push_action(chosen_action);
        }

        let elapsed = cycle_start.elapsed();
        if elapsed < target_period {
            tokio::time::sleep(target_period - elapsed).await;
        }
    }

    pad.release_all();
}
