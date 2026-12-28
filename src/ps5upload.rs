//! Local PS5Upload Remote Play. Never persist the engine's session id.
use crate::{
    capture::RawFrame,
    ps5_pad::{buttons::*, Lease, PadState},
};
use anyhow::{ensure, Context, Result};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
    time::{sleep, timeout},
};

const API: &str = "http://127.0.0.1:19113/api/ps5/rp";
#[derive(Clone)]
pub struct Remote {
    client: Client,
    api: String,
    host: String,
    id: u64,
}
#[derive(Deserialize)]
struct Snapshot {
    session: Option<u64>,
    host: Option<String>,
    playing: Option<bool>,
}
impl Remote {
    pub async fn connect(host: &str) -> Result<Self> {
        Self::open(API, host).await
    }
    async fn open(api: &str, host: &str) -> Result<Self> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .build()?;
        let mut link = Self {
            client,
            api: api.to_owned(),
            host: host.to_owned(),
            id: 0,
        };
        let (actual, id) = link.snapshot().await?;
        ensure!(
            host.is_empty() || host == actual,
            "В PS5Upload активна другая PS5. Проверьте IP"
        );
        link.host = actual;
        link.id = id;
        Ok(link)
    }
    pub fn host(&self) -> &str {
        &self.host
    }
    async fn snapshot(&self) -> Result<(String, u64)> {
        let r: Snapshot = self
            .client
            .get(format!("{}/session?passive=1", self.api))
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .context("Запустите PS5Upload и его локальный API на порту 19113")?
            .error_for_status()?
            .json()
            .await?;
        let id = r.session.context("Запустите Remote Play в PS5Upload")?;
        let host = r.host.filter(|h| !h.is_empty()).context("Нет адреса PS5")?;
        ensure!(
            r.playing == Some(true),
            "Подождите, пока появится видео в PS5Upload"
        );
        Ok((host, id))
    }
    async fn verify(&self) -> Result<()> {
        let (host, id) = self.snapshot().await?;
        ensure!(
            host == self.host && id == self.id,
            "Сессия PS5Upload сменилась. Запустите агента заново"
        );
        Ok(())
    }
    async fn send(&self, state: PadState, ms: u64) -> Result<()> {
        let (path, body) = if state == PadState::neutral() {
            ("input/release", json!({"host":self.host,"session":self.id}))
        } else {
            ("input", self.packet(state, ms))
        };
        let response = self
            .client
            .post(format!("{}/{path}", self.api))
            .json(&body)
            .timeout(Duration::from_millis(250))
            .send()
            .await?;
        ensure!(
            response.status().is_success(),
            "PS5Upload отклонил ввод ({}). Проверьте сессию и разрешение управления",
            response.status()
        );
        let ack: Value = response.json().await?;
        ensure!(
            ack["ok"] == true && ack["session"] == self.id,
            "Нет подтверждения ввода от PS5Upload"
        );
        Ok(())
    }
    fn packet(&self, s: PadState, ms: u64) -> Value {
        let buttons: Vec<_> = [
            (CROSS, "cross"),
            (CIRCLE, "circle"),
            (TRIANGLE, "triangle"),
            (SQUARE, "square"),
            (L1, "l1"),
            (L3, "l3"),
            (R1, "r1"),
            (R3, "r3"),
            (UP, "up"),
            (DOWN, "down"),
            (LEFT, "left"),
            (RIGHT, "right"),
            (OPTIONS, "options"),
            (TOUCH_PAD, "touchpad"),
        ]
        .into_iter()
        .filter_map(|(mask, name)| (s.buttons & mask != 0).then_some(name))
        .collect();
        let axis = |v: u8| (v as f32 - 128.) / if v < 128 { 128. } else { 127. };
        let trigger = |v: u8, mask: u32| {
            if v == 0 && s.buttons & mask != 0 {
                1.
            } else {
                v as f32 / 255.
            }
        };
        json!({"session":self.id,"host":self.host,"buttons":buttons,"left":[axis(s.lx),axis(s.ly)],
            "right":[axis(s.rx),axis(s.ry)],"l2":trigger(s.l2,L2),"r2":trigger(s.r2,R2),"duration_ms":ms.clamp(1,85)})
    }
    pub(crate) async fn pad(
        &self,
        rx: watch::Receiver<Lease>,
        stop: &AtomicBool,
        _manual: bool,
        acks: &std::sync::atomic::AtomicU64,
    ) -> Result<()> {
        #[cfg(all(windows, not(test)))]
        let physical = crate::ps5_pad::vigem_windows::physical_input();
        let mut last = PadState::neutral();
        let mut sent = Instant::now();
        while !stop.load(Ordering::SeqCst) && rx.has_changed().is_ok() {
            #[cfg(all(windows, not(test)))]
            if !_manual && physical() {
                if last != PadState::neutral() {
                    self.send(PadState::neutral(), 0).await?;
                }
                anyhow::bail!("Ручной ввод XInput. Управление возвращено игроку");
            }
            let lease = *rx.borrow();
            let ms = lease.remaining_ms();
            let state = if ms == 0 {
                PadState::neutral()
            } else {
                lease.read()
            };
            if state != last
                || (state != PadState::neutral() && sent.elapsed() >= Duration::from_millis(40))
            {
                sent = Instant::now();
                if let Err(e) = self.send(state, ms).await {
                    let _ = self.send(PadState::neutral(), 0).await;
                    return Err(e);
                }
                if state != PadState::neutral() {
                    acks.fetch_add(1, Ordering::Relaxed);
                }
                last = state;
            }
            sleep(Duration::from_millis(12)).await;
        }
        if last != PadState::neutral() {
            self.send(PadState::neutral(), 0).await?;
        }
        Ok(())
    }
    pub(crate) async fn video(
        &self,
        tx: &watch::Sender<Option<Arc<RawFrame>>>,
        stop: &AtomicBool,
        fps: u32,
    ) -> Result<()> {
        let mut stream = timeout(
            Duration::from_secs(5),
            self.client
                .get(format!("{}/live.ts", self.api))
                .query(&[("addr", &self.host)])
                .send(),
        )
        .await
        .context("Нет ответа live.ts")??
        .error_for_status()?;
        self.verify().await?;
        let mut cmd = Command::new("ffmpeg");
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut child = cmd
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-protocol_whitelist",
                "pipe",
                "-fflags",
                "+discardcorrupt",
                "-probesize",
                "65536",
                "-analyzeduration",
                "100000",
                "-threads",
                "2",
                "-f",
                "mpegts",
                "-i",
                "pipe:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                "scale=960:540:flags=fast_bilinear",
                "-pix_fmt",
                "rgba",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Не удалось запустить FFmpeg. Откройте «Подключение»")?;
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        let pump = async {
            while let Some(chunk) = stream.chunk().await? {
                input.write_all(&chunk).await?;
            }
            anyhow::bail!("Поток Remote Play завершён")
        };
        let frames = async {
            let mut last = None::<Instant>;
            let interval = Duration::from_micros(1_000_000 / fps.clamp(15, 60) as u64);
            let mut rgba = vec![0; 960 * 540 * 4];
            loop {
                timeout(
                    Duration::from_secs(if last.is_none() { 10 } else { 3 }),
                    output.read_exact(&mut rgba),
                )
                .await
                .context("Нет свежих кадров PS5Upload")?
                .context("FFmpeg завершил декодирование")?;
                if last.is_some_and(|t| t.elapsed() < interval.mul_f32(0.9)) {
                    continue;
                }
                let captured_at = Instant::now();
                last = Some(captured_at);
                tx.send_replace(Some(Arc::new(RawFrame {
                    width: 960,
                    height: 540,
                    rgba: std::mem::replace(&mut rgba, vec![0; 960 * 540 * 4]),
                    captured_at,
                })));
            }
        };
        let heartbeat = async {
            loop {
                sleep(Duration::from_secs(1)).await;
                self.verify().await?;
            }
        };
        let cancel = async {
            while !stop.load(Ordering::SeqCst) && !tx.is_closed() {
                sleep(Duration::from_millis(40)).await;
            }
            Ok(())
        };
        tokio::select! { r=pump=>r,r=frames=>r,r=heartbeat=>r,r=cancel=>r }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{agent::default_config, ps5_pad::create_pad_channel};
    use std::sync::atomic::AtomicU64;
    use tokio::{net::TcpListener, sync::mpsc};

    // Always bind a fresh loopback port. No real controller or game session is touched.
    async fn engine(
        ts: Vec<u8>,
    ) -> (
        String,
        Arc<AtomicU64>,
        mpsc::UnboundedReceiver<(String, Value)>,
    ) {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", server.local_addr().unwrap());
        let id = Arc::new(AtomicU64::new(42));
        let current = id.clone();
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = server.accept().await {
                let tx = tx.clone();
                let ts = ts.clone();
                let id = current.load(Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut bytes = vec![];
                    while !bytes.ends_with(b"\r\n\r\n") {
                        let Ok(b) = client.read_u8().await else {
                            return;
                        };
                        bytes.push(b);
                    }
                    let header = String::from_utf8(bytes).unwrap().to_lowercase();
                    let path = header.split_whitespace().nth(1).unwrap();
                    if path == "/live.ts?addr=192.0.2.5" && !ts.is_empty() {
                        client.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nConnection: close\r\n\r\n").await.unwrap();
                        client.write_all(&ts).await.unwrap();
                        sleep(Duration::from_secs(10)).await;
                        return;
                    }
                    let data = if path == "/session?passive=1" {
                        json!({"host":"192.0.2.5","session":id,"playing":id!=0})
                    } else {
                        let len = header
                            .lines()
                            .find_map(|s| s.strip_prefix("content-length: "))
                            .unwrap()
                            .parse()
                            .unwrap();
                        let mut body = vec![0; len];
                        client.read_exact(&mut body).await.unwrap();
                        tx.send((path.into(), serde_json::from_slice(&body).unwrap()))
                            .unwrap();
                        json!({"ok":true,"session":id})
                    }
                    .to_string();
                    client.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).as_bytes()).await.unwrap();
                });
            }
        });
        (api, id, rx)
    }

    #[tokio::test]
    async fn reject_wrong_host_stale_and_idle_session() {
        let (api, id, _) = engine(vec![]).await;
        assert!(Remote::open(&api, "192.0.2.6").await.is_err());
        let link = Remote::open(&api, "").await.unwrap();
        assert_eq!(link.host(), "192.0.2.5");
        id.store(43, Ordering::SeqCst);
        assert!(link.verify().await.is_err());
        id.store(0, Ordering::SeqCst);
        assert!(Remote::open(&api, "").await.is_err());
    }

    #[tokio::test]
    async fn bounded_pad_and_release_on_stop() {
        let (api, _, mut sent) = engine(vec![]).await;
        let link = Remote::open(&api, "192.0.2.5").await.unwrap();
        let (pad, rx) = create_pad_channel(&default_config().pad);
        let stop = AtomicBool::new(false);
        let state = PadState {
            lx: 0,
            ly: 255,
            rx: 128,
            ry: 0,
            l2: 128,
            r2: 255,
            buttons: CROSS | UP | TOUCH_PAD | L2,
        };
        pad.set_state(state);
        let check = async {
            let (route, pkt) = sent.recv().await.unwrap();
            stop.store(true, Ordering::SeqCst);
            assert_eq!(route, "/input");
            assert_eq!(pkt["buttons"], json!(["cross", "up", "touchpad"]));
            assert_eq!(pkt["left"], json!([-1.0, 1.0]));
            assert_eq!(pkt["right"], json!([0.0, -1.0]));
            assert_eq!(pkt["r2"], 1.);
            assert!((pkt["l2"].as_f64().unwrap() - 0.502).abs() < 0.001);
            assert_eq!(pkt["duration_ms"], 85);
            assert_eq!(pkt["session"], 42);
            let (route, pkt) = sent.recv().await.unwrap();
            assert_eq!(route, "/input/release");
            assert_eq!(pkt, json!({"session":42,"host":"192.0.2.5"}));
        };
        timeout(Duration::from_secs(3), async {
            let acks = AtomicU64::new(0);
            let (r, _) = tokio::join!(link.pad(rx, &stop, true, &acks), check);
            assert_eq!(acks.load(Ordering::Relaxed), 1);
            r.unwrap();
        })
        .await
        .unwrap();
    }

    async fn stream_fixture() -> Vec<u8> {
        let out = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:size=320x180:rate=30",
                "-t",
                "3",
                "-c:v",
                "libx264",
                "-tune",
                "zerolatency",
                "-f",
                "mpegts",
                "pipe:1",
            ])
            .output()
            .await
            .unwrap();
        assert!(out.status.success());
        out.stdout
    }

    #[tokio::test]
    #[ignore = "requires FFmpeg with libx264"]
    async fn manual_test_forwards_only_fresh_user_input() {
        use crate::{
            agent::{Request, Session},
            memory::Memory,
        };
        let (api, _, mut sent) = engine(stream_fixture().await).await;
        let remote = Remote::open(&api, "").await.unwrap();
        let req = Request {
            game: "test".into(),
            goal: String::new(),
            mode: "padtest".into(),
            delay: 0,
        };
        let db = Arc::new(Memory::open(std::path::Path::new(":memory:")).unwrap());
        let mut cfg = default_config();
        cfg.failsafe.frame_stale_timeout_ms = 500;
        let s = Session::start_link(cfg, db, req, Some(remote)).unwrap();
        let press = PadState {
            buttons: CROSS | R2,
            ly: 0,
            r2: 193,
            ..Default::default()
        };
        assert!(!s.user_input("old", press));
        let mut rx = s.frame.as_ref().unwrap().clone();
        timeout(Duration::from_secs(6), rx.wait_for(|v| v.is_some()))
            .await
            .unwrap()
            .unwrap()
            .clone()
            .unwrap();
        let first = s.input_token().unwrap();
        assert!(sent.try_recv().is_err());
        assert!(s.user_input(&first, press));
        let (path, pkt) = timeout(Duration::from_secs(1), sent.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(path, "/input");
        assert_eq!(pkt["buttons"], json!(["cross"]));
        assert_eq!(pkt["left"], json!([0., -1.]));
        assert_eq!(pkt["session"], 42);
        assert!(pkt["duration_ms"].as_u64().unwrap() <= 85);
        // The lease expires even if no further WebView event is received.
        timeout(Duration::from_secs(1), async {
            while sent.recv().await.unwrap().0 != "/input/release" {}
        })
        .await
        .unwrap();
        assert!(s.input_acks.load(Ordering::SeqCst) > 0);
        assert_eq!(s.pad.current_state(), PadState::neutral());
        s.set_paused(true);
        assert!(!s.user_input(&first, press));
        s.set_paused(false);
        assert!(!s.user_input(&first, press));
        assert!(s.retarget("move").is_err());
        assert_eq!(s.report.lock().unwrap().decisions, 0);
        s.halt();
        assert!(s.input_token().is_none());
        assert!(!s.user_input(&first, press));
    }

    #[tokio::test]
    #[ignore = "requires FFmpeg with libx264"]
    async fn decode_mpeg_ts_without_input() {
        let (api, _, mut sent) = engine(stream_fixture().await).await;
        let link = Remote::open(&api, "").await.unwrap();
        let (tx, mut rx) = watch::channel(None);
        let stop = AtomicBool::new(false);
        let check = async {
            rx.changed().await.unwrap();
            let f: Arc<RawFrame> = rx.borrow().clone().unwrap();
            assert_eq!((f.width, f.height, f.rgba.len()), (960, 540, 960 * 540 * 4));
            assert!(f.rgba[0] > 230 && f.rgba[1] < 15 && f.rgba[2] < 15 && f.rgba[3] == 255);
            stop.store(true, Ordering::SeqCst);
        };
        tokio::select! {
            res=link.video(&tx,&stop,60)=>panic!("video ended early: {res:?}"),
            _=timeout(Duration::from_secs(6),check)=>assert!(stop.load(Ordering::SeqCst))
        };
        assert!(sent.try_recv().is_err());
    }
}
