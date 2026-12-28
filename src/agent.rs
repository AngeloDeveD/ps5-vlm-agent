use crate::ps5_pad::PadState;
use crate::{
    capture::{spawn_capture, FrameReceiver, RawFrame},
    config::AppConfig,
    context::{mode_of, valid_mode, Action, Pages, Timing},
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
    pub context: String,
    pub confidence: f32,
    pub fixed: bool,
    pub pages: usize,
    pub status: String,
    pub goal: String,
    pub scene: String,
    pub result: String,
    pub latency: u64,
    pub decisions: u64,
    pub target: Option<[f32; 2]>,
    pub fps: u32,
}
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub struct Session {
    id: u64,
    pub input_acks: AtomicU64,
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
    pub fn start(cfg: AppConfig, db: Arc<Memory>, req: Request) -> Result<Arc<Self>> {
        Self::start_link(cfg, db, req, None)
    }
    pub fn start_link(
        mut cfg: AppConfig,
        db: Arc<Memory>,
        req: Request,
        remote: Option<crate::ps5upload::Remote>,
    ) -> Result<Arc<Self>> {
        game_name(&req.game)?;
        ensure!(
            matches!(
                req.mode.as_str(),
                "demo" | "observe" | "play" | "learn" | "scan" | "padtest" | "padclick"
            ),
            "Неизвестный режим"
        );
        ensure!(req.goal.len() <= 1024, "Слишком длинное задание");
        let demo = req.mode == "demo";
        let manual = matches!(req.mode.as_str(), "padtest" | "padclick");
        // Chiaki reads a real pad itself. A second virtual pad would duplicate input.
        let output = matches!(req.mode.as_str(), "play" | "scan" | "padclick")
            || (req.mode == "padtest" && remote.is_some());
        cfg.pad.dry_run |= !output;
        let stop = Arc::new(AtomicBool::new(false));
        let mut sender = None;
        let frame = if demo {
            None
        } else if remote.is_some() {
            let (tx, rx) = tokio::sync::watch::channel(None);
            sender = Some(tx);
            Some(rx)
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
            id: NEXT_ID.fetch_add(1, SeqCst),
            input_acks: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            gate: Mutex::new(()),
            vision: Mutex::new(vec![]),
        });
        let s = me.clone();
        if let (Some(link), Some(tx)) = (remote.clone(), sender) {
            let owner = me.clone();
            tokio::spawn(async move {
                if let Err(e) = link
                    .video(&tx, &owner.stop, owner.cfg.capture.max_capture_fps)
                    .await
                {
                    owner.halt();
                    owner.message("Видео", &format!("PS5Upload · {e:#}"));
                }
            });
        }
        if !demo && !me.cfg.pad.dry_run {
            tokio::spawn(async move {
                let r = if let Some(link) = remote {
                    link.pad(rx, &s.stop, manual, &s.input_acks).await
                } else {
                    ps5_pad::run_pad_loop(s.cfg.pad.clone(), rx, s.stop.clone()).await
                };
                if let Err(e) = r {
                    s.message("Ошибка", &format!("Геймпад: {e:#}"));
                }
                s.halt();
            });
        }
        let s = me.clone();
        tokio::spawn(async move { s.monitor().await });
        if manual {
            // No planner, model, automatic button sequence or profile scan.
            return Ok(me);
        }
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
    pub fn manual(&self) -> bool {
        matches!(self.request.mode.as_str(), "padtest" | "padclick")
    }
    pub fn input_token(&self) -> Option<String> {
        let epoch = self.epoch.load(SeqCst);
        (self.manual() && self.allowed(epoch) && self.latest().is_some())
            .then(|| format!("{}-{}", self.id, epoch))
    }
    pub fn user_input(&self, token: &str, state: PadState) -> bool {
        let _guard = self.gate.lock().unwrap();
        if self.input_token().as_deref() != Some(token) {
            return false;
        }
        // A stalled or closed WebView must never hold an input.
        if state == PadState::neutral() {
            self.pad.release_all();
        } else {
            self.pad.set_for(state, Duration::from_millis(85));
        }
        true
    }

    pub fn lock_context(&self, id: &str) -> Result<()> {
        ensure!(
            matches!(self.request.mode.as_str(), "play" | "demo"),
            "Недоступно в этом режиме"
        );
        ensure!(
            id.is_empty() || (id != "global" && valid_mode(id)),
            "Проверь режим"
        );
        let _guard = self.gate.lock().unwrap();
        self.epoch.fetch_add(1, SeqCst);
        self.pad.release_all();
        let mut r = self.report.lock().unwrap();
        r.fixed = !id.is_empty();
        r.context = id.to_owned();
        r.confidence = 0.;
        r.target = None;
        Ok(())
    }

    // The first observation of a new layout never acts on the old prompt.
    fn recognize(&self, epoch: u64, id: &str, confidence: f32) -> bool {
        let _guard = self.gate.lock().unwrap();
        if !self.allowed(epoch) {
            return false;
        }
        let mut r = self.report.lock().unwrap();
        if r.fixed {
            return true;
        }
        let next = if valid_mode(id) && id != "global" && (0.8..=1.).contains(&confidence) {
            id
        } else {
            ""
        };
        r.confidence = confidence.clamp(0., 1.);
        if !next.is_empty() && r.context == next {
            return true;
        }
        self.pad.release_all();
        r.target = None;
        if r.context != next {
            r.context = next.to_owned();
            self.epoch.fetch_add(1, SeqCst);
        }
        false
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
        if !self.manual() {
            if let Err(e) = self.db.note(&self.request.game, kind, text) {
                tracing::warn!("{e}")
            }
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
                    self.message("Видео", "Изображение PS5 получено");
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
        let profile = crate::controls::Profile::new();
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
            {
                let mut r = self.report.lock().unwrap();
                if !r.fixed {
                    r.context = if i % 4 == 3 { "vehicle" } else { "foot" }.into();
                    r.confidence = 0.97;
                }
            }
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
        let scan = req.mode == "scan";
        let learn = scan || req.mode == "learn";
        let mut pages = Pages::default();
        let mut scanned = std::collections::BTreeSet::new();
        let mut pending: Option<(String, Action)> = None;
        let llm = Client::new(self.cfg.llm.clone())?;
        self.message("Сессия", "Ожидание видео PS5");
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
            let (active, pinned) = {
                let r = self.report.lock().unwrap();
                (r.context.clone(), r.fixed)
            };
            let manual = if pinned {
                "Режим закреплён вручную. Используй только его."
            } else {
                ""
            };
            let layout = self.db.layout(&req.game)?;
            let scope = layout.scope(if learn { "" } else { &active });
            let binds = scope.buttons();
            let history = self
                .db
                .history(&req.game, 10)?
                .into_iter()
                .rev()
                .filter(|n| n.kind != "Подсказка")
                .map(|n| format!("{} {}", n.kind, n.text))
                .collect::<Vec<_>>()
                .join("\n");
            if generation != epoch {
                pending = None;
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
            let names = serde_json::to_string(&layout.modes)?;
            let check = pending.as_ref().map(|(k, _)| k.as_str()).unwrap_or("нет");
            let prompt = if learn {
                format!("Игра {}. {task} Известные режимы {names}", req.game)
            } else {
                format!("Игра {}. Задание: {task}. Режимы {names}. Текущий режим: {active}. {manual} Проверить: {check}. История:\n{history}\nКадр почти неизменен {stuck} шагов.",req.game)
            };
            let now = Instant::now();
            let res = llm
                .infer(
                    prompt,
                    &prep.base64_jpeg,
                    prep.subtitles_base64_jpeg.as_deref(),
                    &binds,
                    learn,
                )
                .await;
            if !self.allowed(epoch) {
                continue;
            }
            let Some(fresh) = self.latest() else { continue };
            let max_age = if learn {
                40000
            } else {
                self.cfg.llm.motor_timeout_ms.clamp(200, 2500)
            };
            if frame.captured_at.elapsed().as_millis() > max_age as u128 {
                if learn {
                    anyhow::bail!("Страница устарела. Открой её повторно")
                }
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
                if learn {
                    anyhow::bail!("Экран сменился во время сканирования")
                }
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
            let confident = valid_mode(&out.context)
                && out.context != "global"
                && (0.8..=1.).contains(&out.confidence);
            if learn && (!confident || !out.controls_page || out.confidence < 0.9) {
                self.message(
                    "Профиль",
                    "Не распознана страница управления. Ввод остановлен",
                );
                break;
            }
            if scan {
                let signatures = out
                    .learned
                    .iter()
                    .filter(|b| b.confidence >= 0.9)
                    .map(|b| (&b.name, &b.button))
                    .collect::<std::collections::BTreeMap<_, _>>();
                if !scanned.insert(serde_json::to_string(&signatures)?) {
                    self.message("Профиль", "Назначения повторяются. Сканирование завершено");
                    break;
                }
            }
            let ready = !learn && self.recognize(epoch, &out.context, out.confidence);
            let fixed = self.report.lock().unwrap().fixed;
            let detected = if fixed {
                active.as_str()
            } else {
                out.context.as_str()
            };
            let mut accepted = 0;
            let mut changed = 0;
            if confident && detected == out.context {
                if !layout.modes.contains_key(detected) {
                    self.db.mode(&req.game, detected, "")?;
                }
                for b in &out.learned {
                    let action = Action {
                        button: b.button.clone(),
                        timing: Timing {
                            ms: b.ms,
                            repeats: b.repeats,
                        },
                        ..Default::default()
                    };
                    if !(0.9..=1.).contains(&b.confidence)
                        || mode_of(&b.name) != detected
                        || action.check(&b.name).is_err()
                    {
                        continue;
                    }
                    accepted += 1;
                    if self.db.save_action(&req.game, &b.name, &action, "screen")? {
                        changed += 1;
                        self.message("Подсказка", &format!("{} → {}", b.name, b.button))
                    }
                }
            }
            if learn {
                let nav = pages.visit(&out.page, &out.next, out.confidence, accepted);
                {
                    let mut r = self.report.lock().unwrap();
                    r.context = out.context.clone();
                    r.confidence = out.confidence;
                    r.pages = pages.count();
                }
                self.message("Профиль",&format!("{detected} · прочитано {accepted}, обновлено {changed}. Сверь назначения в «Играх»"));
                if !scan {
                    break;
                }
                let Some(step) = nav else { break };
                // Only a single allowlisted navigation button. Ignore model steps.
                self.execute(&[step], epoch, None).await?;
                sleep(Duration::from_millis(500)).await;
                if !self.allowed(epoch) {
                    break;
                }
                continue;
            }
            if !ready {
                if confident {
                    self.message("Режим", &format!("{detected} · проверяю следующий кадр"))
                } else {
                    self.message("Режим", "Не уверен в режиме. Кнопки отпущены")
                }
                if stuck >= 5 && self.allowed(epoch) {
                    self.set_paused(true)
                }
                continue;
            }
            if !self.allowed(epoch) {
                continue;
            }
            if let Some((key, action)) = pending.take() {
                if confident
                    && detected == out.context
                    && self.db.evidence(&req.game, &key, &action, &out.effect)?
                {
                    self.message(
                        "Проверка",
                        &format!(
                            "{key} · {}",
                            if out.effect == "yes" {
                                "виден результат"
                            } else {
                                "требует проверки"
                            }
                        ),
                    );
                }
            }
            if changed > 0 && stuck < 5 {
                continue;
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
                self.set_paused(true);
                stuck = 0;
                continue;
            }
            if !out.steps.is_empty() {
                if frame.captured_at.elapsed().as_millis() > max_age as u128 || !self.allowed(epoch)
                {
                    continue;
                }
                let moves = match scope.compile(&out.steps) {
                    Ok(v) => v,
                    Err(e) => {
                        self.pad.release_all();
                        self.message("Пропуск", &e.to_string());
                        continue;
                    }
                };
                self.message(
                    "Действие",
                    &moves.iter().map(describe).collect::<Vec<_>>().join(" → "),
                );
                self.execute(&moves, epoch, out.target.map(|xy| Tracker::new(&frame, xy)))
                    .await?;
                if self.allowed(epoch) && !self.cfg.pad.dry_run {
                    pending = scope.single_action(&out.steps);
                }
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
    assert!(s.input_token().is_none());
    assert!(!s.user_input("", PadState::neutral()));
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
        id: NEXT_ID.fetch_add(1, SeqCst),
        input_acks: AtomicU64::new(0),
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
#[tokio::test]
async fn layout_change_stops_the_previous_lease() {
    let db = Arc::new(Memory::open(std::path::Path::new(":memory:")).unwrap());
    let s = Session::start(
        default_config(),
        db,
        Request {
            mode: "demo".into(),
            game: "Test".into(),
            goal: "".into(),
            delay: 3000,
        },
    )
    .unwrap();
    assert!(!s.recognize(0, "vehicle", 0.98));
    let epoch = s.epoch.load(SeqCst);
    assert!(s.recognize(epoch, "vehicle", 0.97));
    s.pad.set_for(
        PadState {
            r2: 255,
            ..PadState::neutral()
        },
        Duration::from_secs(1),
    );
    assert_eq!(s.pad.current_state().r2, 255);
    assert!(!s.recognize(epoch, "foot", 0.93));
    assert!(!s.allowed(epoch));
    assert_eq!(s.pad.current_state(), PadState::neutral());
    assert!(!s.recognize(s.epoch.load(SeqCst), "foot", 0.2));
    assert!(s.report.lock().unwrap().context.is_empty());
    s.lock_context("minigame.fishing").unwrap();
    assert!(s.recognize(s.epoch.load(SeqCst), "vehicle", 0.95));
    assert_eq!(s.report.lock().unwrap().context, "minigame.fishing");
    s.halt();
}

#[cfg(test)]
mod flow_tests {
    use super::*;
    use serde_json::{json, Value};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // A fake camera, a loopback inference stub and a pad channel with no ViGEm driver.
    async fn simulate(mode: &str, replies: Vec<Value>) -> (Arc<Session>, Vec<u32>, Vec<String>) {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = default_config();
        cfg.llm.base_url = format!("http://{}", server.local_addr().unwrap());
        let (pad, mut rx) = ps5_pad::create_pad_channel(&cfg.pad);
        let (tx, frames) = tokio::sync::watch::channel(None);
        let s = Arc::new(Session {
            cfg,
            frame: Some(frames),
            pad,
            stop: Arc::new(AtomicBool::new(false)),
            paused: AtomicBool::new(false),
            task: Mutex::new("test".into()),
            request: Request {
                game: "Test".into(),
                mode: mode.into(),
                goal: "test".into(),
                delay: 0,
            },
            report: Mutex::default(),
            db: Arc::new(Memory::open(std::path::Path::new(":memory:")).unwrap()),
            id: NEXT_ID.fetch_add(1, SeqCst),
            input_acks: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            gate: Mutex::new(()),
            vision: Mutex::default(),
        });
        let mock = tokio::spawn(async move {
            let mut prompts = vec![];
            for reply in replies {
                let (mut sock, _) = server.accept().await.unwrap();
                let mut bytes = vec![];
                let mut buf = [0; 8192];
                loop {
                    let n = sock.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buf[..n]);
                    let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&bytes[..end]).to_lowercase();
                    let len: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: "))
                        .unwrap()
                        .parse()
                        .unwrap();
                    if bytes.len() >= end + 4 + len {
                        let req: Value = serde_json::from_slice(&bytes[end + 4..]).unwrap();
                        prompts.push(
                            req["messages"][1]["content"][0]["text"]
                                .as_str()
                                .unwrap()
                                .to_owned(),
                        );
                        break;
                    }
                }
                let body =
                    json!({"choices":[{"message":{"content":reply.to_string()}}]}).to_string();
                sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).as_bytes()).await.unwrap();
            }
            prompts
        });
        let camera = tokio::spawn(async move {
            loop {
                if tx
                    .send(Some(Arc::new(RawFrame {
                        width: 160,
                        height: 90,
                        rgba: vec![128; 160 * 90 * 4],
                        captured_at: Instant::now(),
                    })))
                    .is_err()
                {
                    break;
                }
                sleep(Duration::from_millis(12)).await;
            }
        });
        let mut buttons = vec![];
        let run = s.play();
        tokio::pin!(run);
        let limit = sleep(Duration::from_secs(9));
        tokio::pin!(limit);
        loop {
            tokio::select! {
                _=&mut limit=>panic!("simulation timed out"),
                _=rx.changed()=>{let b=rx.borrow_and_update().read().buttons;if b!=0{buttons.push(b)}},
                r=&mut run=>{r.unwrap();break}
            }
        }
        camera.abort();
        let prompts = tokio::time::timeout(Duration::from_secs(1), mock)
            .await
            .unwrap()
            .unwrap();
        (s.clone(), buttons, prompts)
    }
    fn page(mode: &str, k: &str, b: &str, next: &str) -> Value {
        json!({"scene":"page","goal":"scan","reason":"","result":"","done":false,"target":null,
        "controls_page":true,"page":mode,"next":next,"context":mode,"confidence":0.97,
        "steps":[{"keys":["cross"],"ms":90,"axes":[0,0,0,0],"triggers":[0,0]}],
        "learned":[{"name":k,"button":b,"confidence":0.99}]})
    }
    #[tokio::test]
    async fn scanner_limits_navigation_and_keeps_separate_categories() {
        let one = page("foot", "foot.run", "cross", "r1");
        let two = page("minigame.fishing", "minigame.fishing.cast", "r2", "cross");
        let (s, buttons, _) = simulate("scan", vec![one.clone(), two]).await;
        assert!(!buttons.is_empty());
        assert!(buttons.iter().all(|b| *b == ps5_pad::buttons::R1));
        assert_eq!(s.db.layout("Test").unwrap().modes.len(), 2);
        let (_, buttons, _) = simulate("learn", vec![one]).await;
        assert!(buttons.is_empty());
    }
    #[tokio::test]
    async fn switching_and_verification_in_the_play_loop() {
        let one = page("foot", "foot.run", "cross", "");
        let mut two = page("vehicle", "vehicle.drive", "r2", "");
        two["steps"][0]["keys"] = json!(["foot.run"]);
        let mut three = two.clone();
        three["steps"][0]["keys"] = json!(["vehicle.drive"]);
        let mut end = three.clone();
        end["effect"] = json!("yes");
        end["done"] = json!(true);
        let (s, buttons, prompts) = simulate("play", vec![one, two, three, end]).await;
        assert!(!buttons.is_empty());
        assert!(buttons.iter().all(|b| *b == ps5_pad::buttons::R2));
        assert!(prompts[2].contains("vehicle.drive") && !prompts[2].contains("foot.run"));
        assert_eq!(
            s.db.layout("Test").unwrap().actions["vehicle.drive"].evidence,
            "yes"
        );
    }
}
