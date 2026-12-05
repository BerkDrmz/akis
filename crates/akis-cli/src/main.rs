//! `akis get URL [-o KLASÖR] [-c N] [--sha256 ÖZET] [--name AD] [--allow-http] [--json]`

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use akis_core::{DownloadOptions, Progress, run};
use tokio::sync::watch;

const USAGE: &str = "kullanım: akis get URL [-o KLASÖR] [-c BAĞLANTI] [--sha256 ÖZET] [--name AD] [--allow-http] [--json]";

fn human(n: f64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n;
    let mut i = 0;
    while v >= 1000.0 && i + 1 < units.len() {
        v /= 1000.0;
        i += 1;
    }
    format!("{v:.1} {}", units[i])
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("get") || args.len() < 2 {
        eprintln!("{USAGE}");
        std::process::exit(2);
    }
    let mut o = DownloadOptions::new(args[1].clone(), std::env::current_dir().unwrap_or_default());
    let mut json = false;
    let mut it = args[2..].iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next().cloned().unwrap_or_else(|| {
                eprintln!("{a} değer ister\n{USAGE}");
                std::process::exit(2)
            })
        };
        match a.as_str() {
            "-o" | "--out" => o.dir = val().into(),
            "-c" | "--connections" => {
                o.connections = val().parse().unwrap_or_else(|_| {
                    eprintln!("bağlantı sayısı sayı olmalı");
                    std::process::exit(2)
                })
            }
            "--sha256" => o.expected_sha256 = Some(val().to_ascii_lowercase()),
            "--name" => o.name = Some(val()),
            "--allow-http" => o.allow_insecure_http = true,
            "--unlock" => o.allow_more_connections = true,
            "--json" => json = true,
            _ => {
                eprintln!("bilinmeyen seçenek: {a}\n{USAGE}");
                std::process::exit(2)
            }
        }
    }

    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            c.store(true, Ordering::SeqCst);
        }
    });

    let (tx, mut rx) = watch::channel(Progress::default());
    let printer = tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            let p = rx.borrow().clone();
            if json {
                println!(
                    "{}",
                    serde_json::json!({"event":"progress","downloaded":p.downloaded,"total":p.total,"bps":p.bytes_per_sec,"connections":p.connections})
                );
            } else {
                let pct = p
                    .total
                    .map(|t| format!("{:5.1}%", p.downloaded as f64 * 100.0 / t.max(1) as f64))
                    .unwrap_or_default();
                eprint!(
                    "\r{pct} {} / {}  {}/s  {} bağlantı   ",
                    human(p.downloaded as f64),
                    p.total.map(|t| human(t as f64)).unwrap_or("?".into()),
                    human(p.bytes_per_sec),
                    p.connections
                );
                let _ = std::io::stderr().flush();
            }
        }
    });

    let result = run(o, Some(tx), cancel).await;
    let _ = printer.await;
    match result {
        Ok(out) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"event":"done","path":out.path,"size":out.size,"sha256":out.sha256,"received":out.received})
                );
            } else {
                eprintln!(
                    "\ntamam: {} ({}, sha256 {})",
                    out.path.display(),
                    human(out.size as f64),
                    out.sha256
                );
            }
        }
        Err(e) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"event":"error","message":e.to_string()})
                );
            } else {
                eprintln!("\nhata: {e}");
            }
            std::process::exit(1);
        }
    }
}
