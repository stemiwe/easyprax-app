//! The `easyprax-sync` binary: plain HTTP (TLS is terminated by the reverse proxy in front).
//!
//! `easyprax-sync` serves. Admin commands on the same data (`EASYPRAX_SYNC_DATA`), safe while
//! the server runs: `easyprax-sync new-code [--count n]` prints fresh one-time access codes for
//! creating a practice (only their hashes are stored), `easyprax-sync list-codes` lists them
//! without their text.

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
        ["new-code"] => new_codes(1),
        ["new-code", "--count", n] => new_codes(n.parse().ok().filter(|n| (1..=1000).contains(n)).ok_or("--count: 1 to 1000")?),
        ["list-codes"] => list_codes(),
        _ => Err("usage: easyprax-sync [new-code [--count n] | list-codes]".into()),
    }
}

fn data_dir() -> Result<std::path::PathBuf, String> {
    Config::from_env()?.data_dir.ok_or_else(|| "no data directory".into())
}

fn new_codes(count: usize) -> Result<(), String> {
    for code in admin::new_codes(&data_dir()?, count)? {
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
        match (c.used_at, c.practice_id) {
            (Some(at), Some(p)) => println!("{}  created {}  used {}  practice {p}", c.id, date(c.created_at), date(at)),
            _ => println!("{}  created {}  unused", c.id, date(c.created_at)),
        }
    }
    println!("{} codes, {} unused", codes.len(), codes.iter().filter(|c| c.used_at.is_none()).count());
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
