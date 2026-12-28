use super::{err, Api, App};
use ps5_vlm_agent::ps5upload::Remote;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    os::windows::process::CommandExt, path::PathBuf, process::Command,
    sync::atomic::Ordering::SeqCst,
};
use tauri::{Manager, State};

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Chiaki,
    Ps5upload,
}
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Link {
    provider: Provider,
    host: String,
}
impl Link {
    pub async fn connect(&self) -> Api<Option<Remote>> {
        if self.provider == Provider::Chiaki {
            return Ok(None);
        }
        if self.host.is_empty() {
            return Err("Укажите IP консоли на вкладке «Подключение»".into());
        }
        Remote::connect(&self.host).await.map(Some).map_err(err)
    }
}
#[tauri::command]
pub fn connection(state: State<App>, value: Option<Link>) -> Api<Link> {
    let mut saved = state.link.lock().unwrap();
    if let Some(mut cfg) = value {
        if state.session().is_some_and(|s| !s.stop.load(SeqCst)) || state.changing.load(SeqCst) {
            return Err("Дождитесь окончания настройки и остановите сессию".into());
        }
        cfg.host = cfg.host.trim().to_owned();
        if (cfg.provider == Provider::Ps5upload || !cfg.host.is_empty())
            && cfg.host.parse::<std::net::IpAddr>().is_err()
        {
            return Err("Укажите IP консоли или нажмите «Найти сессию»".into());
        }
        let tmp = state.dir.join("link.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&cfg).map_err(err)?).map_err(err)?;
        std::fs::rename(&tmp, state.dir.join("link.json")).map_err(err)?;
        *saved = cfg;
    }
    Ok(saved.clone())
}
#[tauri::command]
pub async fn discover_session() -> Api<String> {
    Ok(Remote::connect("").await.map_err(err)?.host().to_owned())
}
#[tauri::command]
pub async fn client_action(
    app: tauri::AppHandle,
    state: State<'_, App>,
    provider: Provider,
    action: String,
) -> Api<Value> {
    if !matches!(
        action.as_str(),
        "local" | "check" | "install" | "open" | "support"
    ) {
        return Err("Неизвестное действие".into());
    }
    if state.changing.swap(true, SeqCst) {
        return Err("Уже выполняется проверка".into());
    }
    if state.session().is_some_and(|s| !s.stop.load(SeqCst))
        && !matches!(action.as_str(), "local" | "check")
    {
        state.changing.store(false, SeqCst);
        return Err("Сначала остановите сессию".into());
    }
    let dir = state.dir.clone();
    let res = tauri::async_runtime::spawn_blocking(move || -> Api<Value> {
        let script = app
            .path()
            .resource_dir()
            .map_err(err)?
            .join("scripts/clients.ps1");
        let ps = PathBuf::from(std::env::var_os("SystemRoot").ok_or("SystemRoot")?)
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let out = Command::new(ps)
            .creation_flags(0x08000000)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script)
            .args([
                "-Provider",
                if provider == Provider::Chiaki {
                    "chiaki"
                } else {
                    "ps5upload"
                },
                "-Action",
                &action,
                "-DataDir",
            ])
            .arg(dir)
            .arg("-Agent")
            .arg(std::env::current_exe().map_err(err)?)
            .output()
            .map_err(err)?;
        let data: Value = serde_json::from_slice(&out.stdout).map_err(|_| {
            format!(
                "Ошибка проверки клиента. {}",
                String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(300)
                    .collect::<String>()
            )
        })?;
        if !out.status.success() {
            return Err(data["error"]
                .as_str()
                .unwrap_or("Ошибка настройки")
                .to_owned());
        }
        Ok(data)
    })
    .await;
    state.changing.store(false, SeqCst);
    res.map_err(err)?
}
