use super::*;
use std::io::Write;
use std::sync::mpsc::{sync_channel, SyncSender};
use windows_sys::Win32::Security::Credentials::*;

fn credential(token: Option<&str>) -> Api<String> {
    let mut name: Vec<u16> = "dev.angelodeved.sakura/discord\0".encode_utf16().collect();
    // Generic credential scoped to this Windows account, never returned to the webview.
    unsafe {
        if let Some(t) = token {
            let ok = if t.is_empty() {
                CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0)
            } else {
                if !t.is_ascii() || t.len() > 512 || t.contains(char::is_whitespace) {
                    return Err("Проверьте токен".into());
                }
                let c = CREDENTIALW {
                    Type: CRED_TYPE_GENERIC,
                    TargetName: name.as_mut_ptr(),
                    Persist: CRED_PERSIST_LOCAL_MACHINE,
                    CredentialBlob: t.as_ptr() as *mut u8,
                    CredentialBlobSize: t.len() as u32,
                    ..Default::default()
                };
                CredWriteW(&c, 0)
            };
            return if ok == 0 {
                Err(err(std::io::Error::last_os_error()))
            } else {
                Ok(String::new())
            };
        }
        let mut ptr = std::ptr::null_mut();
        if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 {
            return Err("Введите токен бота".into());
        }
        let c = &*ptr;
        let s = if c.CredentialBlobSize == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(std::slice::from_raw_parts(
                c.CredentialBlob,
                c.CredentialBlobSize as usize,
            ))
            .into_owned()
        };
        CredFree(ptr.cast());
        Ok(s)
    }
}
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Options {
    root: String,
    vosk: String,
    silero: String,
    input: String,
    output: String,
    activation: String,
    voice: String,
    volume: Option<u32>,
    speed: Option<u32>,
    style: String,
    persona: String,
    owner: String,
    allowed: String,
    guild: String,
    channel: String,
    text: String,
    auto: bool,
}
impl Options {
    fn load(app: &App) -> Self {
        let mut conf: Self = std::fs::read(app.dir.join("voice.json"))
            .ok()
            .and_then(|x| serde_json::from_slice(&x).ok())
            .unwrap_or_default();
        if conf.root.is_empty() {
            conf.root = app.dir.join("speech").to_string_lossy().into_owned()
        }
        conf
    }
    fn save(&self, app: &App) -> Api<()> {
        std::fs::write(
            app.dir.join("voice.json"),
            serde_json::to_vec(self).map_err(err)?,
        )
        .map_err(err)
    }
}

pub struct Bridge {
    child: Child,
    tx: SyncSender<Value>,
}
impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Bridge {
    pub fn send(&self, v: Value) -> Api<()> {
        self.tx
            .try_send(v)
            .map_err(|_| "Модуль общения занят".to_string())
    }
    fn start(app: tauri::AppHandle) -> Api<Self> {
        let root = app.path().resource_dir().map_err(err)?.join("companion");
        let mut child = Command::new(root.join("node_modules/node-win-x64/bin/node.exe"))
            .args(["--no-warnings", "main.mjs"])
            .current_dir(root)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?;
        let mut stdin = child.stdin.take().unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = sync_channel::<Value>(64);
        std::thread::spawn(move || {
            for msg in rx {
                if writeln!(stdin, "{msg}").is_err() {
                    break;
                }
            }
        });
        let sender = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let state = app.state::<App>();
                match msg["kind"].as_str().unwrap_or("") {
                    "context" => {
                        let data=state.session().filter(|s|!s.stop.load(SeqCst)).map(|s|{
                            let r=s.report.lock().unwrap().clone();
                            json!({"game":s.request.game,"task":s.task(),"mode":s.request.mode,"paused":s.paused.load(SeqCst),
                                "scene":r.scene,"goal":r.goal,"result":r.result,"count":r.decisions})
                        });
                        let _ = sender.try_send(json!({"kind":"context","data":data}));
                    }
                    "ask" => {
                        let id = msg["id"].clone();
                        let prompt = msg["prompt"]
                            .as_str()
                            .unwrap_or("")
                            .chars()
                            .take(3500)
                            .collect::<String>();
                        let tx = sender.clone();
                        tauri::async_runtime::spawn(async move {
                            let reply = if let Ok(c) = Client::new(default_config().llm) {
                                c.converse(&prompt).await.ok()
                            } else {
                                None
                            };
                            let _ = tx.try_send(json!({"kind":"answer","id":id,"reply":reply}));
                        });
                    }
                    "action" => {
                        let action = msg["action"].as_str().unwrap_or("");
                        let result = apply(&state, action, msg["goal"].as_str().unwrap_or(""));
                        let _=sender.try_send(json!({"kind":"answer","id":msg["id"],"reply":result.unwrap_or_else(|e|e)}));
                    }
                    "ui" => {
                        let _ = app.emit("voice-event", &msg["data"]);
                    }
                    _ => {}
                }
            }
            let _ = app.emit(
                "voice-event",
                json!({"type":"offline","value":"Модуль общения отключён"}),
            );
        });
        Ok(Self { child, tx })
    }
}
fn apply(state: &App, action: &str, goal: &str) -> Api<String> {
    let session = state
        .session()
        .filter(|s| !s.stop.load(SeqCst))
        .ok_or("Сначала запусти игру в Sakura")?;
    Ok(match action {
        "stop" => {
            session.halt();
            "Остановилась".into()
        }
        "pause" => {
            session.set_paused(true);
            "Игра на паузе".into()
        }
        "resume" => {
            session.set_paused(false);
            "Продолжаю".into()
        }
        "task" => {
            session.retarget(goal).map_err(err)?;
            if goal.is_empty() {
                "Перехожу к свободной игре".into()
            } else {
                format!("Новая цель — {goal}")
            }
        }
        _ => return Err("Неизвестная команда".into()),
    })
}

#[tauri::command]
pub fn voice(
    state: State<App>,
    app: tauri::AppHandle,
    action: String,
    data: Option<Value>,
) -> Api<Value> {
    let mut options = Options::load(&state);
    let value = data.unwrap_or(Value::Null);
    let test = std::env::args().nth(1).as_deref() == Some("--smoke-test");
    match action.as_str() {
        "settings" => {
            return Ok(json!({"options":options,"token":!test && credential(None).is_ok()}))
        }
        "task" => return apply(&state, "task", value.as_str().unwrap_or("")).map(Value::String),
        "save" => {
            let mut v: Options = serde_json::from_value(value.clone()).map_err(err)?;
            v.root = options.root;
            v.vosk = options.vosk;
            v.silero = options.silero;
            v.save(&state)?;
            options = v;
        }
        "forget" if !test => {
            credential(Some(""))?;
        }
        "connect" if !test => {
            if !value.as_str().unwrap_or("").is_empty() {
                credential(value.as_str())?;
            }
        }
        "disconnect" | "join" | "leave" | "mic" | "test" | "devices" | "mute" | "interrupt"
        | "submit" | "probe" => {}
        _ => return Err("Недоступно".into()),
    }
    let token = if action == "connect" {
        Some(credential(None)?)
    } else {
        None
    };
    let mut bridge = state.bridge.lock().unwrap();
    if bridge
        .as_mut()
        .is_none_or(|b| !matches!(b.child.try_wait(), Ok(None)))
    {
        *bridge = Some(Bridge::start(app)?);
    }
    bridge
        .as_ref()
        .unwrap()
        .send(json!({"kind":action,"options":options,"token":token,
        "value":if action=="connect" {Value::Null}else{value}}))?;
    Ok(Value::Null)
}

#[tauri::command]
pub async fn voice_pick(
    state: State<'_, App>,
    app: tauri::AppHandle,
    field: String,
) -> Api<String> {
    let f = field.clone();
    let path = tauri::async_runtime::spawn_blocking(move || {
        let picker = app.dialog().file();
        if f == "silero" {
            picker
                .add_filter("Silero TTS", &["pt"])
                .blocking_pick_file()
        } else {
            picker.blocking_pick_folder()
        }
    })
    .await
    .map_err(err)?;
    let Some(p) = path else {
        return Ok(String::new());
    };
    let path = p.into_path().map_err(err)?;
    let mut options = Options::load(&state);
    let name = path.to_string_lossy().into_owned();
    match field.as_str() {
        "root" => options.root = path.join("SakuraSpeech").to_string_lossy().into_owned(),
        "vosk" if path.join("am/final.mdl").is_file() => options.vosk = name,
        "silero" if path.is_file() => options.silero = name,
        _ => return Err("Проверьте путь к модели".into()),
    }
    options.save(&state)?;
    Ok(serde_json::to_value(options).map_err(err)?[field]
        .as_str()
        .unwrap_or("")
        .to_owned())
}
#[tauri::command]
pub async fn voice_install(state: State<'_, App>, app: tauri::AppHandle, tts: bool) -> Api<()> {
    let root = Options::load(&state).root;
    let script = app
        .path()
        .resource_dir()
        .map_err(err)?
        .join("scripts/speech.ps1");
    if state.checking.swap(true, SeqCst) {
        return Err("Уже идёт проверка".into());
    }
    // Release the embedded Python DLLs before updating them.
    state.bridge.lock().unwrap().take();
    let res = tauri::async_runtime::spawn_blocking(move || -> Api<()> {
        let mut c = Command::new(
            PathBuf::from(std::env::var_os("SystemRoot").ok_or("Windows")?)
                .join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        );
        c.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script.to_string_lossy().trim_start_matches(r"\\?\"))
        .arg("-Root")
        .arg(root);
        if tts {
            c.arg("-Tts");
        }
        let result = c.creation_flags(0x08000000).output().map_err(err)?;
        if result.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&result.stdout)
                .lines()
                .last()
                .unwrap_or("Ошибка установки речи")
                .chars()
                .take(300)
                .collect())
        }
    })
    .await;
    state.checking.store(false, SeqCst);
    res.map_err(err)?
}
