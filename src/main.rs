use clap::Parser;
use ps5_vlm_agent::{
    agent::{Request, Session},
    capture,
    config::AppConfig,
    memory::Memory,
    ps5_pad, vision,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
#[derive(Parser)]
struct Cli {
    #[arg(short, long, default_value = "config.toml")]
    config: PathBuf,
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    test_pad: bool,
    #[arg(long)]
    bench_vision: bool,
    #[arg(long)]
    demo: bool,
    #[arg(long)]
    observe: bool,
    #[arg(long)]
    learn: bool,
    #[arg(long, default_value = "Универсальный")]
    game: String,
    #[arg(long, default_value = "")]
    goal: String,
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();
    let mut cfg = AppConfig::load(cli.config)?;
    cfg.pad.dry_run |= cli.dry_run || cli.demo || cli.observe || cli.learn;
    let shutdown = Arc::new(AtomicBool::new(false));
    if cli.test_pad {
        let (pad, rx) = ps5_pad::create_pad_channel(&cfg.pad);
        let mut task = tokio::spawn(ps5_pad::run_pad_loop(cfg.pad, rx, shutdown.clone()));
        tokio::select! {_ = tokio::signal::ctrl_c()=>{}, _=ps5_pad::run_pad_self_test(pad.clone())=>{},r=&mut task=>return r?}
        pad.release_all();
        shutdown.store(true, Ordering::SeqCst);
        return task.await?;
    }
    if cli.bench_vision {
        let mut frames = capture::spawn_capture(cfg.capture, shutdown.clone())?;
        let mut sum = 0.;
        for _ in 0..30 {
            tokio::select! {_=tokio::signal::ctrl_c()=>return Ok(()),result=tokio::time::timeout(Duration::from_secs(30),frames.changed())=>result??}
            let f = frames
                .borrow_and_update()
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Нет кадра"))?;
            sum += vision::prepare_frame(&f, &cfg.vision, vision::VisionMode::Standard, false)?
                .process_time
                .as_secs_f64()
                * 1000.;
        }
        shutdown.store(true, Ordering::SeqCst);
        println!("Подготовка кадра {:.2} мс", sum / 30.);
        return Ok(());
    }
    let mode = if cli.demo {
        "demo"
    } else if cli.observe {
        "observe"
    } else if cli.learn {
        "learn"
    } else {
        "play"
    };
    let db = Memory::open(std::path::Path::new(if cli.demo {
        ":memory:"
    } else {
        "sakura.sqlite"
    }))?;
    let s = Session::start(
        cfg,
        Arc::new(db),
        Request {
            game: cli.game,
            goal: cli.goal,
            mode: mode.into(),
            delay: 700,
        },
    )?;
    while !s.stop.load(Ordering::SeqCst) {
        tokio::select! {_=tokio::signal::ctrl_c()=>s.halt(),_=tokio::time::sleep(Duration::from_millis(100))=>{}}
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    Ok(())
}
