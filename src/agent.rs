#[cfg(test)]
use crate::ps5_pad::PadState;
use crate::{
    capture::{spawn_capture, FrameReceiver, RawFrame},
    config::AppConfig,
    controls::Step,
    llm_client::Client,
    memory::{game_name, Memory},
    ps5_pad::{self, PadHandle},
    tracking::Tracker,
    vision::{prepare_frame, VisionMode},
};
use anyhow::{ensure, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::time::sleep;

#[derive(Clone, Serialize, Deserialize)]
pub struct Request {
    pub game: String,
    pub goal: String,
    pub mode: String,
    pub delay: u64,
}
#[derive(Default, Clone, Serialize)]
pub struct Report {
    pub status: String,
    pub goal: String,
    pub scene: String,
    pub result: String,
    pub latency: u64,
    pub decisions: u64,
    pub target: Option<[f32; 2]>,
    pub fps: u32,
}
pub struct Session {
    pub request: Request,
    pub db: Arc<Memory>,
    pub stop: Arc<AtomicBool>,
    pub report: Mutex<Report>,
    pub frame: Option<FrameReceiver>,
    pub pad: PadHandle,
    pub cfg: AppConfig,
    pub paused: AtomicBool,
    task: Mutex<String>,
    epoch: AtomicU64,
    gate: Mutex<()>,
    pub vision: Mutex<Vec<u8>>,
}
pub fn default_config() -> AppConfig {
    toml::from_str(include_str!("../config.toml")).expect("embedded config")
}

impl Session {
    pub fn start(mut cfg: AppConfig, db: Arc<Memory>, req: Request) -> Result<Arc<Self>> {
        game_name(&req.game)?;
        ensure!(
            matches!(req.mode.as_str(), "demo" | "observe" | "play" | "learn"),
            "Неизвестный режим"
        );
        ensure!(req.goal.len() <= 1024, "Слишком длинное задание");
        let demo = req.mode == "demo";
        if req.mode != "play" {
            cfg.pad.dry_run = true
        }
        let stop = Arc::new(AtomicBool::new(false));
        let frame = if demo {
            None
        } else {
            Some(spawn_capture(cfg.capture.clone(), stop.clone())?)
        };
        let (pad, rx) = ps5_pad::create_pad_channel(&cfg.pad);
        let me = Arc::new(Self {
            db,
            cfg,
            frame,
            pad,
            stop,
            task: Mutex::new(req.goal.trim().to_owned()),
            request: req,
            report: Mutex::new(Report::default()),
            paused: AtomicBool::new(false),
            epoch: AtomicU64::new(0),
            gate: Mutex::new(()),
            vision: Mutex::new(vec![]),
        });
        let s = me.clone();
        if !me.cfg.pad.dry_run {
            tokio::spawn(async move {
                let r = ps5_pad::run_pad_loop(s.cfg.pad.clone(), rx, s.stop.clone()).await;
                if let Err(e) = r {
                    s.message("Ошибка", &format!("Геймпад: {e:#}"));
                }
                s.halt();
            });
        }
        let s = me.clone();
        tokio::spawn(async move { s.monitor().await });
        let s = me.clone();
        tokio::spawn(async move {
            let result = if demo {
                s.demo().await;
                Ok(())
            } else {
                s.play().await
            };
            if let Err(e) = result {
                s.message("Ошибка", &format!("{e:#}"))
            }
            s.halt();
        });
        Ok(me)
    }
    pub fn halt(&self) {
        let _lock = self.gate.lock().unwrap();
        self.stop.store(true, SeqCst);
        self.epoch.fetch_add(1, SeqCst);
        self.pad.release_all();
    }
    pub fn pause(&self) {
        let _lock = self.gate.lock().unwrap();
        self.pause_locked(!self.paused.load(SeqCst));
    }
    pub fn set_paused(&self, paused: bool) {
        let _lock = self.gate.lock().unwrap();
        if self.paused.load(SeqCst) != paused {
            self.pause_locked(paused);
        }
    }
    pub fn task(&self) -> String {
        self.task.lock().unwrap().clone()
    }
    pub fn retarget(&self, goal: &str) -> Result<()> {
        let _lock = self.gate.lock().unwrap();
        ensure!(
            !self.stop.load(SeqCst) && matches!(self.request.mode.as_str(), "play" | "demo"),
            "Начните игровую сессию"
        );
        let goal = goal.trim();
        ensure!(
            goal.chars().count() <= 300 && goal.len() <= 1024,
            "Слишком длинная цель"
        );
        *self.task.lock().unwrap() = goal.to_owned();
        self.epoch.fetch_add(1, SeqCst);
        self.pad.release_all();
        let mut r = self.report.lock().unwrap();
        r.goal = goal.to_owned();
        r.target = None;
        r.result.clear();
        Ok(())
    }
    fn pause_locked(&self, paused: bool) {
        self.paused.store(paused, SeqCst);
        self.epoch.fetch_add(1, SeqCst);
        self.pad.release_all();
    }
    pub fn message(&self, kind: &str, text: &str) {
        tracing::info!("{kind} · {text}");
        if let Err(e) = self.db.note(&self.request.game, kind, text) {
            tracing::warn!("{e}")
        }
        self.report.lock().unwrap().status = text.into();
    }
    pub fn latest(&self) -> Option<Arc<RawFrame>> {
        self.frame
            .as_ref()?
            .borrow()
            .clone()
            .filter(|f| f.captured_at.elapsed() < self.limit())
    }
    fn limit(&self) -> Duration {
        Duration::from_millis(self.cfg.failsafe.frame_stale_timeout_ms.clamp(100, 500))
    }
    fn allowed(&self, epoch: u64) -> bool {
        !self.stop.load(SeqCst) && !self.paused.load(SeqCst) && self.epoch.load(SeqCst) == epoch
    }
    async fn monitor(&self) {
        let mut last = None;
        let mut count = 0;
        let mut start = Instant::now();
        let mut stale = true;
        while !self.stop.load(SeqCst) {
            if let Some(f) = self.latest() {
                if Some(f.captured_at) != last {
                    count += 1;
                    last = Some(f.captured_at)
                }
                if stale {
                    self.message("Видео", "Изображение Chiaki получено");
                    stale = false;
                }
            } else if self.frame.is_some() {
                if !stale {
                    {
                        let _g = self.gate.lock().unwrap();
                        self.epoch.fetch_add(1, SeqCst);
                        self.pad.release_all();
                    }
                    self.message("Видео", "Нет свежих кадров. Ввод остановлен");
                    stale = true;
                }
                if self.frame.as_ref().unwrap().has_changed().is_err() {
                    self.message("Видео", "Захват завершён");
                    self.halt();
                    break;
                }
            }
            if start.elapsed().as_secs() >= 1 {
                self.report.lock().unwrap().fps = count;
                count = 0;
                start = Instant::now();
            }
            sleep(Duration::from_millis(8)).await;
        }
    }
    async fn execute(
        &self,
        steps: &[Step],
        epoch: u64,
        mut tracker: Option<Tracker>,
    ) -> Result<()> {
        let (profile, _) = self.db.bindings(&self.request.game)?;
        let moves = steps
            .iter()
            .map(|s| s.pad(&profile))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            steps.iter().map(|s| s.ms).sum::<u64>() <= 1800,
            "Превышено время плана"
        );
        for (step, pad) in steps.iter().zip(moves) {
            if !self.allowed(epoch) {
                break;
            }
            let start = Instant::now();
            let length = Duration::from_millis(step.ms);
            let mut previous = None;
            let mut aim = None;
            while start.elapsed() < length {
                let mut state = pad;
                if self.frame.is_some() {
                    let Some(frame) = self.latest() else { break };
                    if let Some(t) = tracker.as_mut() {
                        if previous != Some(frame.captured_at) {
                            previous = Some(frame.captured_at);
                            aim = t.locate(&frame);
                            self.report.lock().unwrap().target = aim;
                        }
                        if let Some([x, y]) = aim {
                            if pad.rx == 128 {
                                state.rx = (128. + (x - 0.5) * 125.) as u8;
                            }
                            if pad.ry == 128 {
                                state.ry = (128. + (y - 0.5) * 90.) as u8;
                            }
                        } else {
                            self.pad.release_all();
                            return Ok(());
                        }
                    }
                }
                {
                    let _guard = self.gate.lock().unwrap();
                    if !self.allowed(epoch) {
                        break;
                    }
                    self.pad.set_for(
                        state,
                        length
                            .saturating_sub(start.elapsed())
                            .min(Duration::from_millis(85)),
                    );
                }
                sleep(Duration::from_millis(15)).await;
            }
            self.pad.release_all();
        }
        self.report.lock().unwrap().target = None;
        Ok(())
    }
    async fn demo(&self) {
        let scenes = [
            (
                "Тропа ведёт к воде",
                "Осмотреть берег",
                "Двигаюсь к мосту",
                vec![],
                [0.2, -0.85, 0.15, 0.],
            ),
            (
                "Справа видна смотровая площадка",
                "Повернуть камеру",
                "Осматриваюсь справа",
                vec!["r1".into()],
                [0., 0., 0.75, -0.2],
            ),
            (
                "Передо мной невысокая ограда",
                "Перебраться через ограду",
                "Прыжок с разбега",
                vec!["cross".into(), "l3".into()],
                [0., -1., 0., 0.],
            ),
            (
                "На берегу видна лодка",
                "Осмотреть лодку",
                "Взаимодействие",
                vec!["triangle".into()],
                [0., 0., 0., 0.],
            ),
        ];
        let mut i = 0;
        while !self.stop.load(SeqCst) {
            if self.paused.load(SeqCst) {
                sleep(Duration::from_millis(50)).await;
                continue;
            }
            let epoch = self.epoch.load(SeqCst);
            let (scene, goal, action, keys, axes) = &scenes[i % scenes.len()];
            self.message("Наблюдение", scene);
            sleep(Duration::from_millis(self.request.delay.clamp(150, 3000))).await;
            if !self.allowed(epoch) {
                continue;
            }
            {
                let mut r = self.report.lock().unwrap();
                r.scene = scene.to_string();
                r.goal = goal.to_string();
                r.decisions += 1;
            }
            self.message("Решение", goal);
            self.message("Действие", action);
            let _ = self
                .execute(
                    &[Step {
                        keys: keys.clone(),
                        axes: *axes,
                        ms: 1100,
                        triggers: if i % 4 == 1 { [0.6, 0.] } else { [0., 0.] },
                    }],
                    epoch,
                    None,
                )
                .await;
            i += 1;
            sleep(Duration::from_millis(700)).await;
        }
    }
    async fn play(&self) -> Result<()> {
        let req = &self.request;
        let learn = req.mode == "learn";
        let llm = Client::new(self.cfg.llm.clone())?;
        self.message("Сессия", "Ожидание окна Chiaki");
        let mut last = None;
        let mut errors = 0;
        let mut prev: Option<[u8; 1024]> = None;
        let mut stuck = 0;
        let mut generation = 0;
        while !self.stop.load(SeqCst) {
            sleep(Duration::from_millis(20)).await;
            if self.paused.load(SeqCst) {
                continue;
            }
            let epoch = self.epoch.load(SeqCst);
            let Some(frame) = self.latest() else { continue };
            if last == Some(frame.captured_at) {
                continue;
            }
            last = Some(frame.captured_at);
            let mut vis = self.cfg.vision.clone();
            if learn {
                vis.output_size = 960;
            }
            let prep = prepare_frame(&frame, &vis, VisionMode::Standard, !learn)?;
            *self.vision.lock().unwrap() =
                base64::engine::general_purpose::STANDARD.decode(&prep.base64_jpeg)?;
            if req.mode == "observe" {
                sleep(Duration::from_millis(100)).await;
                continue;
            }
            let (binds, _) = self.db.bindings(&req.game)?;
            let history = self
                .db
                .history(&req.game, 10)?
                .into_iter()
                .rev()
                .map(|n| format!("{} {}", n.kind, n.text))
                .collect::<Vec<_>>()
                .join("\n");
            if generation != epoch {
                generation = epoch;
                stuck = 0;
                prev = None;
                errors = 0;
            }
            let goal = self.task();
            let task = if learn {
                "Прочитай привязки на текущей странице управления. Только learned, steps пусто."
            } else if goal.is_empty() {
                "Свободная игра"
            } else {
                goal.as_str()
            };
            let prompt = format!(
                "Игра {}. Задание: {}. История:\n{}\nКадр почти неизменен {} шагов.",
                req.game, task, history, stuck
            );
            let now = Instant::now();
            let res = llm
                .plan(
                    prompt,
                    &prep.base64_jpeg,
                    prep.subtitles_base64_jpeg.as_deref(),
                    &binds,
                )
                .await;
            if !self.allowed(epoch) {
                continue;
            }
            let Some(fresh) = self.latest() else { continue };
            let max_age = if learn {
                10000
            } else {
                self.cfg.llm.motor_timeout_ms.clamp(200, 2500)
            };
            if frame.captured_at.elapsed().as_millis() > max_age as u128 {
                self.message("Пропуск", "Ответ устарел, ввод отменён");
                continue;
            }
            let out = match res {
                Ok(data) => {
                    errors = 0;
                    data
                }
                Err(e) => {
                    self.pad.release_all();
                    self.message("Ошибка", &e.to_string());
                    errors += 1;
                    if errors >= 3 {
                        anyhow::bail!("Три ошибки модели подряд")
                    }
                    sleep(Duration::from_millis(600)).await;
                    continue;
                }
            };
            let newest = prepare_frame(&fresh, &vis, VisionMode::Standard, false)?;
            let diff = |a: &[u8; 1024], b: &[u8; 1024]| {
                a.iter()
                    .zip(b)
                    .map(|(a, b)| a.abs_diff(*b) as u32)
                    .sum::<u32>()
                    / 1024
            };
            if diff(&prep.luma_32x32, &newest.luma_32x32) > 36 {
                self.message("Пропуск", "Сцена изменилась");
                continue;
            }
            stuck = if prev
                .as_ref()
                .is_some_and(|old| diff(old, &prep.luma_32x32) < 4)
            {
                stuck + 1
            } else {
                0
            };
            prev = Some(prep.luma_32x32);
            {
                let _lock = self.gate.lock().unwrap();
                if !self.allowed(epoch) {
                    continue;
                }
                let mut r = self.report.lock().unwrap();
                r.latency = now.elapsed().as_millis() as u64;
                r.scene = out.scene.clone();
                r.result = out.result.clone();
                r.goal = out.goal.clone();
                r.decisions += 1;
            }
            self.message("Наблюдение", &out.scene);
            self.message("Решение", &format!("{} · {}", out.goal, out.reason));
            if !out.result.is_empty() {
                self.message("Результат", &out.result)
            }
            if !self.allowed(epoch) {
                continue;
            }
            for b in out.learned {
                if (0.9..=1.).contains(&b.confidence) {
                    let p = crate::controls::Profile::from([(b.name.clone(), b.button.clone())]);
                    if self.db.merge(&req.game, &p, "screen").is_ok() {
                        self.message("Подсказка", &format!("{} → {}", b.name, b.button))
                    }
                }
            }
            if learn {
                self.message(
                    "Профиль",
                    "Страница прочитана. Проверьте назначения в разделе «Игры»",
                );
                break;
            }
            if out.done && !goal.is_empty() {
                let _lock = self.gate.lock().unwrap();
                if !self.allowed(epoch) {
                    continue;
                }
                self.stop.store(true, SeqCst);
                self.pad.release_all();
                self.message("Готово", "Модель сообщила о выполнении задания");
                break;
            }
            if stuck >= 5 {
                self.message("Пауза", "Нет прогресса. Проверьте управление и нажмите F8");
                self.pause();
                stuck = 0;
                continue;
            }
            if !out.steps.is_empty() {
                if frame.captured_at.elapsed().as_millis() > max_age as u128 || !self.allowed(epoch)
                {
                    continue;
                }
                self.message(
                    "Действие",
                    &out.steps
                        .iter()
                        .map(describe)
                        .collect::<Vec<_>>()
                        .join(" → "),
                );
                self.execute(
                    &out.steps,
                    epoch,
                    out.target.map(|xy| Tracker::new(&frame, xy)),
                )
                .await?;
            }
            sleep(
                Duration::from_millis(1000 / self.cfg.llm.motor_fps.clamp(1, 30) as u64)
                    .saturating_sub(now.elapsed()),
            )
            .await;
        }
        Ok(())
    }
}
fn describe(s: &Step) -> String {
    let mut names = s.keys.clone();
    if s.axes[..2] != [0., 0.] {
        names.push("движение".into())
    }
    if s.axes[2..] != [0., 0.] {
        names.push("камера".into())
    }
    if s.triggers[0] > 0. {
        names.push("L2".into())
    }
    if s.triggers[1] > 0. {
        names.push("R2".into())
    }
    if names.is_empty() {
        names.push("отпустить".into())
    }
    format!("{} · {} мс", names.join(" + "), s.ms)
}
#[tokio::test]
async fn expires_without_inference() {
    let (pad, _rx) = ps5_pad::create_pad_channel(&default_config().pad);
    pad.set_for(
        PadState {
            buttons: 1,
            ..Default::default()
        },
        Duration::from_millis(30),
    );
    sleep(Duration::from_millis(50)).await;
    assert_eq!(pad.current_state(), PadState::neutral());
}
#[tokio::test]
async fn cancelled_plan_cannot_press_after_resume() {
    let db = Arc::new(Memory::open(std::path::Path::new(":memory:")).unwrap());
    let req = Request {
        game: "Test".into(),
        mode: "demo".into(),
        goal: String::new(),
        delay: 2500,
    };
    let s = Session::start(default_config(), db, req).unwrap();
    let epoch = s.epoch.load(SeqCst);
    assert!(s.cfg.pad.dry_run);
    s.set_paused(true);
    s.set_paused(true);
    assert!(s.paused.load(SeqCst));
    s.retarget(" Найти деревню ").unwrap();
    assert_eq!(s.task(), "Найти деревню");
    assert!(!s.allowed(epoch));
    s.set_paused(false);
    s.retarget("").unwrap();
    assert_eq!(s.task(), "");
    assert!(s.retarget(&"а".repeat(301)).is_err());
    s.pause();
    s.pause();
    let action = Step {
        keys: vec!["cross".into()],
        ms: 200,
        ..Default::default()
    };
    let start = Instant::now();
    s.execute(&[action], epoch, None).await.unwrap();
    assert!(start.elapsed() < Duration::from_millis(100));
    assert_eq!(s.pad.current_state(), PadState::neutral());
    s.halt();
}
#[tokio::test]
async fn lost_feed_releases_held_trigger() {
    let cfg = default_config();
    let (pad, _rx) = ps5_pad::create_pad_channel(&cfg.pad);
    let (tx, frames) = tokio::sync::watch::channel(Some(Arc::new(RawFrame {
        width: 2,
        height: 2,
        rgba: vec![0; 16],
        captured_at: Instant::now(),
    })));
    let s = Arc::new(Session {
        cfg,
        frame: Some(frames),
        pad,
        stop: Arc::new(AtomicBool::new(false)),
        paused: AtomicBool::new(false),
        task: Mutex::default(),
        request: Request {
            game: "Test".into(),
            mode: "play".into(),
            goal: String::new(),
            delay: 0,
        },
        report: Mutex::default(),
        db: Arc::new(Memory::open(std::path::Path::new(":memory:")).unwrap()),
        epoch: AtomicU64::new(0),
        gate: Mutex::new(()),
        vision: Mutex::default(),
    });
    let other = s.clone();
    let task = tokio::spawn(async move {
        other
            .execute(
                &[Step {
                    ms: 1000,
                    triggers: [0., 1.],
                    ..Default::default()
                }],
                0,
                None,
            )
            .await
    });
    sleep(Duration::from_millis(45)).await;
    assert_eq!(s.pad.current_state().r2, 255);
    tx.send(None).unwrap();
    tokio::time::timeout(Duration::from_millis(180), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(s.pad.current_state(), PadState::neutral());
}
