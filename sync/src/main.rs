//! The `easyprax-sync` binary: plain HTTP (TLS is terminated by the reverse proxy in front).
//!
//! `easyprax-sync` serves. Admin commands on the same data (`EASYPRAX_SYNC_DATA`), safe while
//! the server runs: `new-code [--count n] [--video]`, `list-codes`, `list-practices`,
//! `enable-video <practice_id>`, `disable-video <practice_id>`, `label <practice_id> [text...]`,
//! `suspend <practice_id>`, `resume <practice_id>`.

use easyprax_proto::PracticeId;
use easyprax_sync::{admin, serve_with_shutdown, Config, State};

fn main() {
    if let Err(message) = run() {
        eprintln!("easyprax-sync: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => serve_forever(),
        ["new-code", rest @ ..] => parse_new_codes(rest),
        ["list-codes"] => list_codes(),
        ["list-practices"] => list_practices(),
        ["enable-video", id] => set_video(id, true),
        ["disable-video", id] => set_video(id, false),
        ["label", id, rest @ ..] => set_label(id, &rest.join(" ")),
        ["suspend", id] => suspend_practice(id),
        ["resume", id] => resume_practice(id),
        _ => Err(
            "usage: easyprax-sync [new-code [--count n] [--video] | list-codes | list-practices | enable-video <practice_id> | disable-video <practice_id> | label <practice_id> [text...] | suspend <practice_id> | resume <practice_id>]"
                .into(),
        ),
    }
}

fn data_dir() -> Result<std::path::PathBuf, String> {
    Config::from_env()?.data_dir.ok_or_else(|| "no data directory".into())
}

fn parse_new_codes(args: &[&str]) -> Result<(), String> {
    let mut count: usize = 1;
    let mut video = false;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--video" => {
                video = true;
                i += 1;
            }
            "--count" => {
                let Some(n) = args.get(i + 1) else {
                    return Err("--count requires a number (1 to 1000)".into());
                };
                count = n.parse().ok().filter(|n| (1..=1000).contains(n)).ok_or("--count: 1 to 1000")?;
                i += 2;
            }
            other => return Err(format!("unknown option for new-code: {other}")),
        }
    }
    for code in admin::new_codes_with_video(&data_dir()?, count, video)? {
        println!("{code}");
    }
    Ok(())
}

fn list_codes() -> Result<(), String> {
    let date = |t: u64| {
        let days = (t / 86_400) as i64;
        // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", t % 86_400 / 3600, t % 3600 / 60)
    };
    let codes = admin::list_codes(&data_dir()?)?;
    for c in &codes {
        let vid = if c.video_enabled { "video=on" } else { "video=off" };
        match (c.used_at, c.practice_id) {
            (Some(at), Some(p)) => println!("{}  created {}  {vid}  used {}  practice {p}", c.id, date(c.created_at), date(at)),
            _ => println!("{}  created {}  {vid}  unused", c.id, date(c.created_at)),
        }
    }
    println!("{} codes, {} unused", codes.len(), codes.iter().filter(|c| c.used_at.is_none()).count());
    Ok(())
}

fn list_practices() -> Result<(), String> {
    let practices = admin::list_practices(&data_dir()?)?;
    for p in practices {
        let status = match p.suspended_at {
            Some(ts) => format!("suspended:{ts}"),
            None => "active".into(),
        };
        let video = if p.video_enabled { "video:on" } else { "video:off" };
        let key = if p.has_meet_key { "key:yes" } else { "key:no" };
        println!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", p.practice_id, p.created_at, p.devices, p.used_bytes, p.head_seq, status, video, key, p.label);
    }
    Ok(())
}

fn set_video(id: &str, enabled: bool) -> Result<(), String> {
    let practice_id = parse_practice_id(id)?;
    admin::set_video_enabled(&data_dir()?, practice_id, enabled)?;
    println!("{} video for {practice_id}", if enabled { "enabled" } else { "disabled" });
    Ok(())
}

fn set_label(id: &str, label: &str) -> Result<(), String> {
    let practice_id = parse_practice_id(id)?;
    admin::set_practice_label(&data_dir()?, practice_id, label)?;
    println!("label for {practice_id}: {}", if label.trim().is_empty() { "(cleared)" } else { label.trim() });
    Ok(())
}

fn parse_practice_id(id: &str) -> Result<PracticeId, String> {
    id.parse().map_err(|_| format!("invalid practice_id: {id}"))
}

fn suspend_practice(id: &str) -> Result<(), String> {
    let practice_id = parse_practice_id(id)?;
    admin::suspend_practice(&data_dir()?, practice_id)?;
    println!("suspended {practice_id}");
    Ok(())
}

fn resume_practice(id: &str) -> Result<(), String> {
    let practice_id = parse_practice_id(id)?;
    admin::resume_practice(&data_dir()?, practice_id)?;
    println!("resumed {practice_id}");
    Ok(())
}

fn serve_forever() -> Result<(), String> {
    let config = Config::from_env()?;
    let listen = config.listen;
    let state = State::open(config)?;
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| format!("cannot start: {e}"))?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind(listen).await.map_err(|e| format!("cannot listen on {listen}: {e}"))?;
        let addr = listener.local_addr().map_err(|e| e.to_string())?;
        println!("easyprax-sync listening on http://{addr} (protocol version {})", easyprax_proto::PROTOCOL_VERSION);
        serve_with_shutdown(listener, state, shutdown_signal()).await.map_err(|e| format!("server failed: {e}"))?;
        println!("easyprax-sync stopped");
        Ok(())
    })
}

/// Completes on ctrl-c or SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
