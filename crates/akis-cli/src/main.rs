//! Akış komut satırı. Uygulamayla aynı veritabanını kullanır (`AKIS_DB` veya `--db` ile değişir).
//!
//! ```text
//! akis get URL [-o KLASÖR] [-c N] [--sha256 ÖZET] [--name AD] [--allow-http] [--json]
//! akis list [--json]
//! akis resume ID [--allow-http] [--json]
//! akis rm ID [--keep-partial]
//! akis net show | set [AĞ] | test [URL] [AĞ]
//! AĞ: --proxy none|system|URL  --no-proxy LİSTE  --dns system|doh:SAĞLAYICI|dot:SAĞLAYICI  --interface AD|none
//! ```

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use akis_core::{
    AddRequest, Dns, DnsServer, DownloadId, Event, Manager, Network, NetworkConfig, Proxy, Record,
    Status, Store,
};

const USAGE: &str = "kullanım:
  akis get URL [-o KLASÖR] [-c BAĞLANTI] [--sha256 ÖZET] [--name AD] [--allow-http] [--json]
  akis list [--json]
  akis resume ID [--allow-http] [--json]
  akis rm ID [--keep-partial]
  akis net show                 kayıtlı ağ ayarı
  akis net set [AĞ]             ağ ayarını kaydet (uygulama da kullanır)
  akis net test [URL] [AĞ]      ayarla tek istek; çıkış IP'si ve süre
ağ (get/resume/test'te yalnızca o komut için):
  --proxy none|system|URL       URL: http, https, socks4, socks4a, socks5, socks5h
  --no-proxy LİSTE              proxy'siz adresler, virgülle (localhost,.yerel)
  --dns system|doh:SAĞLAYICI|dot:SAĞLAYICI   sağlayıcı: cloudflare, google, quad9
  --interface AD|none           yalnızca bu bağdaştırıcıdan çık (ör. en0, utun3)
ortak: --db YOL (varsayılan: uygulamanın veritabanı; AKIS_DB ile de verilebilir)";

/// Çıkış kodları: 0 tamam, 1 indirme hatası, 2 kullanım hatası, 3 duraklatıldı.
fn die(msg: &str) -> ! {
    eprintln!("{msg}\n\n{USAGE}");
    std::process::exit(2)
}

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

#[derive(Default)]
struct Args {
    positional: Vec<String>,
    out: Option<PathBuf>,
    connections: Option<usize>,
    sha256: Option<String>,
    name: Option<String>,
    allow_http: bool,
    json: bool,
    keep_partial: bool,
    db: Option<PathBuf>,
    proxy: Option<String>,
    no_proxy: Option<String>,
    dns: Option<String>,
    interface: Option<String>,
}

fn parse(raw: &[String]) -> Args {
    let mut a = Args::default();
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .unwrap_or_else(|| die(&format!("{arg} bir değer ister")))
        };
        match arg.as_str() {
            "-o" | "--out" => a.out = Some(val().into()),
            "-c" | "--connections" => {
                a.connections = Some(
                    val()
                        .parse()
                        .unwrap_or_else(|_| die("bağlantı sayısı sayı olmalı")),
                )
            }
            "--sha256" => a.sha256 = Some(val()),
            "--name" => a.name = Some(val()),
            "--db" => a.db = Some(val().into()),
            "--proxy" => a.proxy = Some(val()),
            "--no-proxy" => a.no_proxy = Some(val()),
            "--dns" => a.dns = Some(val()),
            "--interface" => a.interface = Some(val()),
            "--allow-http" => a.allow_http = true,
            "--json" => a.json = true,
            "--keep-partial" => a.keep_partial = true,
            s if s.starts_with('-') => die(&format!("bilinmeyen seçenek: {s}")),
            s => a.positional.push(s.to_string()),
        }
    }
    a
}

fn open(a: &Args) -> Arc<Manager> {
    let db =
        a.db.clone()
            .or_else(akis_core::default_db_path)
            .unwrap_or_else(|| die("veritabanı konumu bulunamadı; --db verin"));
    let store = Store::open(&db).unwrap_or_else(|e| {
        eprintln!("hata: {e}");
        std::process::exit(1)
    });
    let dir = a
        .out
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let m = Manager::new(Arc::new(store), dir).unwrap_or_else(|e| {
        eprintln!("hata: {e}");
        std::process::exit(1)
    });
    m.allow_insecure_http.store(a.allow_http, Ordering::Relaxed);
    m
}

/// Kayıtlı ayarın üzerine komut satırı seçeneklerini uygular.
fn network_from(base: &NetworkConfig, a: &Args) -> NetworkConfig {
    let mut c = base.clone();
    if let Some(p) = &a.proxy {
        c.proxy = match p.as_str() {
            "none" => Proxy::None,
            "system" => Proxy::System,
            url => Proxy::Manual { url: url.into() },
        };
    }
    if let Some(n) = &a.no_proxy {
        c.no_proxy = n.clone();
    }
    if let Some(d) = &a.dns {
        let server = |name: &str| match name {
            "cloudflare" => DnsServer::Cloudflare,
            "google" => DnsServer::Google,
            "quad9" => DnsServer::Quad9,
            other => die(&format!(
                "bilinmeyen DNS sağlayıcısı: {other} (cloudflare, google, quad9)"
            )),
        };
        c.dns = match d.split_once(':') {
            None if d == "system" => Dns::System,
            Some(("doh", p)) => Dns::Doh { server: server(p) },
            Some(("dot", p)) => Dns::Dot { server: server(p) },
            _ => die(&format!(
                "--dns biçimi: system, doh:SAĞLAYICI veya dot:SAĞLAYICI ({d})"
            )),
        };
    }
    if let Some(i) = &a.interface {
        c.interface = (i != "none").then(|| i.clone());
    }
    c
}

fn has_network_flags(a: &Args) -> bool {
    a.proxy.is_some() || a.no_proxy.is_some() || a.dns.is_some() || a.interface.is_some()
}

/// Komut satırında ağ seçeneği varsa yalnızca bu süreç için uygular.
fn apply_overrides(m: &Manager, a: &Args) {
    if has_network_flags(a) {
        let cfg = network_from(m.network().config(), a);
        match Network::new(cfg) {
            Ok(n) => m.override_network(n),
            Err(e) => {
                eprintln!("hata: {e}");
                std::process::exit(2)
            }
        }
    }
}

fn id_arg(a: &Args) -> DownloadId {
    a.positional
        .get(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| die("bir kayıt numarası (ID) verin"))
}

/// Kaydın sonucunu bekler; Ctrl-C duraklatır. Çıkış kodunu döndürür.
async fn follow(
    m: &Arc<Manager>,
    mut rx: tokio::sync::broadcast::Receiver<Event>,
    id: DownloadId,
    json: bool,
) -> i32 {
    let m2 = m.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            m2.pause(id);
        }
    });
    loop {
        match rx.recv().await {
            Ok(Event::Progress {
                id: pid,
                downloaded,
                total,
                bps,
                connections,
                ..
            }) if pid == id => {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({"event":"progress","id":id,"downloaded":downloaded,"total":total,"bps":bps,"connections":connections})
                    );
                } else {
                    let pct = total
                        .map(|t| format!("{:5.1}%", downloaded as f64 * 100.0 / t.max(1) as f64))
                        .unwrap_or_default();
                    let tot = total.map(|t| human(t as f64)).unwrap_or_else(|| "?".into());
                    eprint!(
                        "\r{pct} {} / {tot}  {}/s  {connections} bağlantı   ",
                        human(downloaded as f64),
                        human(bps)
                    );
                    let _ = std::io::stderr().flush();
                }
            }
            Ok(Event::Updated { record })
                if record.id == id && record.status != Status::Running =>
            {
                return report(&record, json);
            }
            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(_) => return 1,
        }
    }
}

fn report(r: &Record, json: bool) -> i32 {
    if json {
        println!("{}", serde_json::json!({"event": "result", "record": r}));
    }
    match r.status {
        Status::Done => {
            if !json {
                let path = r
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                eprintln!(
                    "\ntamam: {path} ({}, sha256 {})",
                    human(r.size.unwrap_or(0) as f64),
                    r.sha256.as_deref().unwrap_or("?")
                );
            }
            0
        }
        Status::Paused => {
            if !json {
                eprintln!("\nduraklatıldı; sürdürmek için: akis resume {}", r.id);
            }
            3
        }
        _ => {
            if !json {
                eprintln!(
                    "\nhata: {}",
                    r.error.as_deref().unwrap_or("bilinmeyen hata")
                );
            }
            1
        }
    }
}

fn status_text(s: Status) -> &'static str {
    match s {
        Status::Queued => "sırada",
        Status::Running => "sürüyor",
        Status::Paused => "duraklatıldı",
        Status::Done => "tamam",
        Status::Failed => "hata",
    }
}

#[tokio::main]
async fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let a = parse(&raw);
    let code = match a.positional.first().map(String::as_str) {
        Some("get") => {
            let url = a
                .positional
                .get(1)
                .cloned()
                .unwrap_or_else(|| die("bir bağlantı verin"));
            let m = open(&a);
            apply_overrides(&m, &a);
            let rx = m.subscribe();
            match m.add(AddRequest {
                url,
                dir: a.out.clone(),
                name: a.name.clone(),
                connections: a.connections,
                expected_sha256: a.sha256.clone(),
            }) {
                Ok(r) => follow(&m, rx, r.id, a.json).await,
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        Some("resume") => {
            let id = id_arg(&a);
            let m = open(&a);
            apply_overrides(&m, &a);
            let rx = m.subscribe();
            match m.resume(id) {
                Ok(_) => follow(&m, rx, id, a.json).await,
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        Some("list") => {
            let m = open(&a);
            let list = m.list().unwrap_or_default();
            if a.json {
                println!("{}", serde_json::to_string(&list).unwrap_or_default());
            } else if list.is_empty() {
                eprintln!("liste boş");
            } else {
                for r in list {
                    let size = r
                        .size
                        .map(|s| human(s as f64))
                        .unwrap_or_else(|| "?".into());
                    let name = r.name.clone().unwrap_or_else(|| r.url.clone());
                    println!(
                        "{:>5}  {:<12}  {:>9} / {:<9}  {name}",
                        r.id,
                        status_text(r.status),
                        human(r.downloaded as f64),
                        size
                    );
                }
            }
            0
        }
        Some("rm") => {
            let id = id_arg(&a);
            let m = open(&a);
            match m.remove(id, !a.keep_partial) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        Some("net") => {
            let m = open(&a);
            match a.positional.get(1).map(String::as_str) {
                Some("show") | None => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(m.network().config()).unwrap_or_default()
                    );
                    0
                }
                Some("set") => {
                    let cfg = network_from(m.network().config(), &a);
                    match m.set_network(cfg) {
                        Ok(()) => {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(m.network().config())
                                    .unwrap_or_default()
                            );
                            0
                        }
                        Err(e) => {
                            eprintln!("hata: {e}");
                            2
                        }
                    }
                }
                Some("test") => {
                    apply_overrides(&m, &a);
                    let url = a
                        .positional
                        .get(2)
                        .map(String::as_str)
                        .unwrap_or(akis_core::net::TEST_URL);
                    match akis_core::net::test(&m.network(), url).await {
                        Ok(r) => {
                            if a.json {
                                println!("{}", serde_json::to_string(&r).unwrap_or_default());
                            } else {
                                println!(
                                    "HTTP {} · {} ms · {}\n{}",
                                    r.status, r.millis, r.url, r.body
                                );
                            }
                            0
                        }
                        Err(e) => {
                            eprintln!("hata: {e}");
                            1
                        }
                    }
                }
                Some(other) => die(&format!("bilinmeyen net komutu: {other}")),
            }
        }
        Some(other) => die(&format!("bilinmeyen komut: {other}")),
        None => die("bir komut verin"),
    };
    std::process::exit(code);
}
