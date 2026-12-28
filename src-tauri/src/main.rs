#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod companion;
mod link;
use companion::{voice, voice_install, voice_pick, Bridge};
use link::{client_action, connection, discover_session, Link};
use ps5_vlm_agent::{
    agent::{default_config, Request, Session},
    controls::Profile,
    llm_client::Client,
    memory::Memory,
    ps5_pad::PadState,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        Arc, Mutex,
    },
    time::Duration,
};
use sysinfo::System;
use tauri::{Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
type Api<T> = Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
#[derive(Default, Serialize, Deserialize, Clone)]
struct Settings {
    model: String,
    projector: String,
    window: String,
    fps: u32,
    context: u32,
}
struct App {
    link: Mutex<Link>,
    changing: AtomicBool,
    bridge: Mutex<Option<Bridge>>,
    db: Arc<Memory>,
    active: Mutex<Option<Arc<Session>>>,
    settings: Mutex<Settings>,
    dir: PathBuf,
    server: Mutex<Option<Child>>,
    checking: AtomicBool,
    system: Mutex<System>,
    gpu: Option<nvml_wrapper::Nvml>,
}
impl App {
    fn session(&self) -> Option<Arc<Session>> {
        self.active.lock().unwrap().clone()
    }
    fn stop(&self) {
        if let Some(s) = self.session() {
            s.halt();
        }
    }
    fn close_model(&self) {
        if let Some(mut child) = self.server.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    fn runtime(&self) -> PathBuf {
        self.dir.join("runtime").join("llama-server.exe")
    }
}
impl Drop for App {
    fn drop(&mut self) {
        self.stop();
        self.close_model();
    }
}
#[tauri::command]
fn settings(state: State<App>, value: Option<Settings>) -> Api<Settings> {
    let mut v = state.settings.lock().unwrap();
    if let Some(mut new) = value {
        new.fps = new.fps.clamp(15, 60);
        if ![2048, 4096, 8192].contains(&new.context) {
            return Err("Размер контекста".into());
        }
        if new.window.trim().len() < 3 {
            return Err("Укажите название окна Chiaki".into());
        }
        std::fs::write(
            state.dir.join("settings.json"),
            serde_json::to_vec(&new).map_err(err)?,
        )
        .map_err(err)?;
        *v = new;
    }
    Ok(v.clone())
}
#[tauri::command]
async fn choose(app: tauri::AppHandle) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("GGUF", &["gguf"])
            .blocking_pick_file()?
            .into_path()
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}
fn gguf(path: &str) -> Api<()> {
    let mut magic = [0; 4];
    if !path.to_ascii_lowercase().ends_with(".gguf") || !Path::new(path).is_file() {
        return Err("Выберите локальный GGUF".into());
    }
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(err)?;
    if &magic != b"GGUF" {
        return Err("Файл не в формате GGUF".into());
    }
    Ok(())
}
#[tauri::command]
async fn server(state: State<'_, App>, action: String) -> Api<bool> {
    if action == "stop" {
        state.stop();
        state.close_model();
        return Ok(false);
    }
    let client = Client::new(default_config().llm).map_err(err)?;
    if client.ready().await {
        return Ok(true);
    }
    if action != "start" {
        return Ok(false);
    }
    let v = state.settings.lock().unwrap().clone();
    gguf(&v.model)?;
    gguf(&v.projector)?;
    if v.model == v.projector {
        return Err("Нужны два разных файла".into());
    }
    let mut server = state.server.lock().unwrap();
    if let Some(child) = server.as_mut() {
        if child.try_wait().map_err(err)?.is_none() {
            return Ok(false);
        }
    }
    let log = std::fs::File::create(state.dir.join("llama.log")).map_err(err)?;
    let p = state.runtime();
    if !p.is_file() {
        return Err("Установите llama.cpp в разделе диагностики".into());
    }
    let mut c = Command::new(&p);
    c.current_dir(p.parent().unwrap())
        .args([
            "-m",
            &v.model,
            "--mmproj",
            &v.projector,
            "-ngl",
            "99",
            "-c",
            &v.context.to_string(),
            "-np",
            "1",
            "--cache-ram",
            "0",
            "--image-max-tokens",
            "512",
            "--alias",
            "Qwen3-VL-4B-Instruct",
            "--host",
            "127.0.0.1",
            "--port",
            "8080",
        ])
        .creation_flags(0x08000000)
        .stdout(Stdio::null())
        .stderr(log);
    *server = Some(c.spawn().map_err(err)?);
    Ok(false)
}
#[tauri::command]
async fn start(state: State<'_, App>, req: Request) -> Api<()> {
    let mut cfg = default_config();
    let v = state.settings.lock().unwrap().clone();
    cfg.capture.window_title = v.window;
    cfg.capture.max_capture_fps = v.fps;
    if matches!(req.mode.as_str(), "play" | "learn" | "scan")
        && !Client::new(cfg.llm.clone()).map_err(err)?.ready().await
    {
        return Err("Сначала подключите модель на вкладке «Модели»".into());
    }
    let selected = state.link.lock().unwrap().clone();
    let remote = if req.mode == "demo" {
        None
    } else {
        selected.connect().await?
    };
    let current = state.link.lock().unwrap();
    let mut active = state.active.lock().unwrap();
    if req.mode != "demo" && (*current != selected || state.changing.load(SeqCst)) {
        return Err("Подключение изменилось или проверяется. Повторите запуск".into());
    }
    if active.as_ref().is_some_and(|s| !s.stop.load(SeqCst)) {
        return Err("Остановите текущую сессию".into());
    }
    let db = if matches!(req.mode.as_str(), "demo" | "padtest" | "padclick") {
        Arc::new(Memory::open(Path::new(":memory:")).map_err(err)?)
    } else {
        state.db.clone()
    };
    *active = Some(Session::start_link(cfg, db, req, remote).map_err(err)?);
    Ok(())
}
#[tauri::command]
fn control(state: State<App>, pause: bool) {
    if pause {
        if let Some(s) = state.session() {
            s.pause()
        }
    } else {
        state.stop()
    }
}
#[tauri::command]
fn manual_input(state: State<App>, token: String, pad: PadState) -> bool {
    state.session().is_some_and(|s| s.user_input(&token, pad))
}
#[tauri::command]
fn status(state: State<App>) -> Value {
    let Some(s) = state.session() else {
        return json!({"running":false,"pad":PadState::neutral()});
    };
    let task = s.task();
    json!({"inputToken":s.input_token(),"acks":s.input_acks.load(SeqCst),"task":task,"running":!s.stop.load(SeqCst),"paused":s.paused.load(SeqCst),"pad":s.pad.current_state(),"report":s.report.lock().unwrap().clone(),"video":s.latest().is_some(),"mode":s.request.mode,"game":s.request.game})
}
#[tauri::command]
async fn picture(state: State<'_, App>, vision: bool) -> Api<tauri::ipc::Response> {
    let blank = || Ok(tauri::ipc::Response::new(Vec::<u8>::new()));
    let Some(s) = state.session() else {
        return blank();
    };
    let Some(f) = s.latest() else { return blank() };
    if vision {
        return Ok(tauri::ipc::Response::new(s.vision.lock().unwrap().clone()));
    }
    let data = tauri::async_runtime::spawn_blocking(move || {
        let mut data = Vec::new();
        if let Some(image) = image::RgbaImage::from_raw(f.width, f.height, f.rgba.clone()) {
            let img = image::DynamicImage::ImageRgba8(image)
                .thumbnail(1280, 720)
                .to_rgb8();
            let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 80)
                .encode_image(&img);
        }
        data
    })
    .await
    .unwrap_or_default();
    Ok(tauri::ipc::Response::new(data))
}
#[tauri::command]
fn history(state: State<App>, game: String, live: bool) -> Api<Value> {
    let db = if live {
        state
            .session()
            .map(|s| s.db.clone())
            .unwrap_or_else(|| state.db.clone())
    } else {
        state.db.clone()
    };
    Ok(json!(db
        .history(&game, if live { 50 } else { 500 })
        .map_err(err)?))
}
#[tauri::command]
fn profile(state: State<App>, game: String, bindings: Option<Profile>) -> Api<Value> {
    if let Some(p) = bindings {
        state.db.merge(&game, &p, "manual").map_err(err)?;
        state
            .db
            .note(&game, "Профиль", "Назначения сохранены")
            .map_err(err)?;
    }
    let layout = state.db.layout(&game).map_err(err)?;
    Ok(json!({"layout":layout,"games":state.db.games().map_err(err)?}))
}
#[tauri::command]
fn edit_layout(
    state: State<App>,
    game: String,
    kind: String,
    key: String,
    label: Option<String>,
    action: Option<ps5_vlm_agent::context::Action>,
) -> Api<()> {
    if state.session().is_some_and(|s| !s.stop.load(SeqCst)) {
        return Err("Останови сессию для редактирования".into());
    }
    match kind.as_str() {
        "mode" => state
            .db
            .mode(&game, &key, &label.unwrap_or_default())
            .map_err(err)?,
        "hide" => state.db.hide(&game, &key).map_err(err)?,
        "save" => {
            state
                .db
                .save_action(&game, &key, &action.ok_or("Не задана кнопка")?, "manual")
                .map_err(err)?;
        }
        _ => return Err("Неизвестная операция".into()),
    }
    Ok(())
}
#[tauri::command]
fn lock_context(state: State<App>, id: String) -> Api<()> {
    state
        .session()
        .ok_or("Запусти сессию")?
        .lock_context(&id)
        .map_err(err)
}
#[tauri::command]
fn metrics(state: State<App>) -> Value {
    let mut sys = state.system.lock().unwrap();
    sys.refresh_memory();
    let gpu = state.gpu.as_ref().and_then(|g| g.device_by_index(0).ok());
    let mem = gpu.as_ref().and_then(|g| g.memory_info().ok());
    json!({"ram":sys.used_memory(),"ramTotal":sys.total_memory(),"vram":mem.as_ref().map(|m|m.used),"vramTotal":mem.as_ref().map(|m|m.total),"gpu":gpu.and_then(|g|g.utilization_rates().ok()).map(|u|u.gpu)})
}
#[tauri::command]
async fn diagnose(
    state: State<'_, App>,
    app: tauri::AppHandle,
    repair: bool,
) -> Api<(i32, Vec<String>)> {
    if state.checking.swap(true, SeqCst) {
        return Err("Проверка уже выполняется".into());
    }
    let dir = state.dir.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Api<(i32, Vec<String>)> {
        let script = app
            .path()
            .resource_dir()
            .map_err(err)?
            .join("scripts")
            .join(if repair {
                "install.ps1"
            } else {
                "diagnose.ps1"
            });
        if !script.is_file() {
            return Err(format!("Нет файла {}", script.display()));
        }
        let mut messages = Vec::new();
        let errors = std::fs::File::create(dir.join("diagnostics.log")).map_err(err)?;
        let exe = std::env::current_exe().map_err(err)?;
        let ps = PathBuf::from(std::env::var_os("SystemRoot").ok_or("SystemRoot")?)
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let mut child = Command::new(ps)
            .creation_flags(0x08000000)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script)
            .arg("-DataDir")
            .arg(dir)
            .arg("-Agent")
            .arg(exe)
            .stderr(errors)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(err)?;
        for line in BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
        {
            let _ = app.emit("component", &line);
            messages.push(line);
        }
        let code = child.wait().map_err(err)?.code().unwrap_or(1);
        if messages.is_empty() {
            return Err("Нет ответа от PowerShell. См. diagnostics.log".into());
        }
        Ok((code, messages))
    })
    .await;
    state.checking.store(false, SeqCst);
    result.map_err(err)?
}
#[tauri::command]
fn setup_mode(state: State<App>) -> bool {
    std::env::args().any(|s| s == "--setup") || !state.dir.join("link.json").is_file()
}

#[link(name = "User32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
}
fn hotkeys(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let mut held = [false; 3];
        loop {
            for (i, key) in [0x7b, 0x77, 0x78].into_iter().enumerate() {
                // F12 stop, F8 pause, F9 push to talk. F12 is reserved for debuggers by RegisterHotKey.
                let down = unsafe { GetAsyncKeyState(key) } < 0;
                if i == 2 && down != held[i] {
                    let state = app.state::<App>();
                    let Ok(guard) = state.bridge.try_lock() else {
                        continue;
                    };
                    if let Some(b) = guard.as_ref() {
                        if b.send(json!({"kind":"ptt","value":down})).is_err() {
                            continue;
                        }
                    }
                } else if i != 2 && down && !held[i] {
                    let state = app.state::<App>();
                    if i == 0 {
                        state.stop()
                    } else if let Some(s) = state.session() {
                        s.pause()
                    }
                }
                held[i] = down;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    });
}
fn main() {
    if std::env::args().any(|s| s == "--probe-vigem") {
        std::process::exit(if vigem_client::Client::connect().is_ok() {
            0
        } else {
            1
        })
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = if std::env::args().nth(1).as_deref() == Some("--smoke-test") {
                let dir =
                    PathBuf::from(std::env::args_os().nth(2).ok_or("Temp directory missing")?)
                        .canonicalize()?;
                if !dir.starts_with(std::env::temp_dir().canonicalize()?)
                    || !dir
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("sakura-test-")
                {
                    return Err("Invalid temporary directory".into());
                }
                dir
            } else {
                app.path().app_local_data_dir()?
            };
            std::fs::create_dir_all(&dir)?;
            let cfg = std::fs::read(dir.join("settings.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(Settings {
                    window: "Chiaki".into(),
                    fps: 60,
                    context: 4096,
                    ..Default::default()
                });
            let link = match std::fs::read(dir.join("link.json")) {
                Ok(data) => serde_json::from_slice(&data)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Link::default(),
                Err(e) => return Err(e.into()),
            };
            app.manage(App {
                link: Mutex::new(link),
                changing: AtomicBool::new(false),
                bridge: Mutex::default(),
                db: Arc::new(Memory::open(&dir.join("sakura.sqlite"))?),
                dir,
                active: Mutex::new(None),
                settings: Mutex::new(cfg),
                server: Mutex::new(None),
                system: Mutex::new(System::new()),
                gpu: nvml_wrapper::Nvml::init().ok(),
                checking: AtomicBool::new(false),
            });
            hotkeys(app.handle().clone());
            Ok(())
        })
        .on_window_event(|win, evt| {
            if let tauri::WindowEvent::Focused(false) = evt {
                if let Some(session) = win.state::<App>().session().filter(|s| s.manual()) {
                    session.set_paused(true);
                }
            }
            if let tauri::WindowEvent::CloseRequested { .. } = evt {
                let app = win.state::<App>();
                app.stop();
                app.close_model();
                app.bridge.lock().unwrap().take();
            }
        })
        .invoke_handler(tauri::generate_handler![
            settings,
            choose,
            server,
            start,
            control,
            manual_input,
            status,
            picture,
            history,
            profile,
            edit_layout,
            lock_context,
            metrics,
            diagnose,
            setup_mode,
            connection,
            discover_session,
            client_action,
            voice,
            voice_pick,
            voice_install
        ])
        .run(tauri::generate_context!())
        .expect("Sakura");
}
