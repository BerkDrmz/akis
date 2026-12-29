//! M4/M5 CLI komutları: torrent-info/get/create, add/status/pause/start/remove/delete, api, aria2, mcp.

use std::path::PathBuf;
use std::sync::Arc;

use akis_core::{AddRequest, DownloadId, Manager};

use crate::{Args, apply_overrides, die, human, open, settings_from};

/// M4/M5 komutlarını işler; eşleşirse `Some(exit_code)`, değilse `None`.
pub async fn run_extra(cmd: &str, a: &Args) -> Option<i32> {
    match cmd {
        "torrent-info" => Some(cmd_torrent_info(a)),
        "torrent-create" => Some(cmd_torrent_create(a)),
        "torrent-get" => Some(cmd_torrent_get(a).await),
        "add" => Some(cmd_add(a)),
        "import" => Some(cmd_import(a)),
        "status" => Some(cmd_status(a)),
        "pause" => Some(cmd_pause(a)),
        "start" => Some(cmd_start(a)),
        "remove" | "delete" => Some(cmd_remove_or_delete(cmd == "delete", a)),
        "api" => Some(cmd_api(a).await),
        "aria2" => Some(cmd_aria2(a).await),
        "mcp" => Some(cmd_mcp(a)),
        "video-info" => Some(cmd_video_info(a).await),
        "video-get" => Some(cmd_video_get(a).await),
        "playlist-info" => Some(cmd_playlist_info(a).await),
        "playlist-get" => Some(cmd_playlist_get(a).await),
        "gallery-get" => Some(cmd_gallery_get(a).await),
        "update-helpers" => Some(cmd_update_helpers(a).await),
        "serve" => Some(cmd_serve(a).await),
        "pair" => Some(cmd_pair(a).await),
        "devices" => Some(cmd_devices(a)),
        "verify" => Some(cmd_verify(a).await),
        "pair-with" => Some(cmd_pair_with(a).await),
        "send" => Some(cmd_send(a).await),
        "unpair" => Some(cmd_unpair(a)),
        "sync-export" => Some(cmd_sync_export(a)),
        "sync-import" => Some(cmd_sync_import(a)),
        "throttle" => Some(cmd_throttle(a)),
        "quota" => Some(cmd_quota(a)),
        "pac-test" => Some(cmd_pac_test(a).await),
        "metalink-add" => Some(cmd_metalink_add(a)),
        "plugins" => Some(cmd_plugins(a)),
        "stats" => Some(cmd_stats(a)),
        "metered" => Some(cmd_metered(a)),
        "protocols" => Some(cmd_protocols(a).await),
        "s3-profile" => Some(cmd_s3_profile(a)),
        "wasm-run" => Some(cmd_wasm_run(a)),
        "zsync-manifest" => Some(cmd_zsync_manifest(a)),
        "wake-schedule" => Some(cmd_wake_schedule(a)),
        _ => None,
    }
}

fn cmd_s3_profile(a: &Args) -> i32 {
    use akis_core::manager::cloud::S3Profile;
    let m = open(a);
    let show = |p: Option<S3Profile>| match p {
        Some(p) if a.json => println!("{}", serde_json::to_string(&p).unwrap_or_default()),
        Some(p) => println!(
            "uç nokta: {}\nbölge: {}\nerişim anahtarı: {}\nyol biçimi: {}",
            p.endpoint,
            p.region,
            p.access_key,
            if p.path_style {
                "uç/kova/anahtar"
            } else {
                "kova.uç/anahtar"
            }
        ),
        None => println!("S3 profili yok"),
    };
    match a.positional.get(1).map(String::as_str) {
        None => {
            show(m.s3_profile());
            0
        }
        Some("clear") => match m.clear_s3_profile() {
            Ok(()) => {
                println!("S3 profili silindi");
                0
            }
            Err(e) => {
                eprintln!("hata: {e}");
                1
            }
        },
        Some("set") => {
            let [Some(endpoint), Some(region), Some(access_key)] =
                [2, 3, 4].map(|i| a.positional.get(i).cloned())
            else {
                die("kullanım: akis s3-profile set UÇ_NOKTA BÖLGE ERİŞİM_ANAHTARI [--path-style]");
            };
            // Gizli anahtar komut satırında görünmesin: ortam değişkeni ya da standart girdi.
            let secret = std::env::var("AKIS_S3_SECRET").ok().or_else(|| {
                let mut line = String::new();
                std::io::stdin().read_line(&mut line).ok()?;
                Some(line.trim().to_string()).filter(|s| !s.is_empty())
            });
            let p = S3Profile {
                endpoint,
                region,
                access_key,
                path_style: a.path_style,
            };
            match m.set_s3_profile(p, secret.as_deref()) {
                Ok(p) => {
                    show(Some(p));
                    0
                }
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        Some(o) => die(&format!("bilinmeyen s3-profile işlemi: {o}")),
    }
}

fn cmd_torrent_info(a: &Args) -> i32 {
    let Some(src) = a.positional.get(1) else {
        die("torrent-info bir .torrent dosyası veya magnet:? bağlantısı ister");
    };
    if src.to_ascii_lowercase().starts_with("magnet:?") {
        match akis_core::manager::torrent::parse_magnet(src) {
            Ok(m) => {
                if a.json {
                    println!("{}", serde_json::to_string_pretty(&m).unwrap_or_default());
                } else {
                    println!(
                        "Magnet · hash: {}\nAd: {}\nTracker: {}",
                        m.info_hash,
                        m.name.as_deref().unwrap_or("—"),
                        m.trackers.len()
                    );
                }
                0
            }
            Err(e) => {
                eprintln!("hata: {e}");
                1
            }
        }
    } else {
        let bytes = match std::fs::read(src) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("hata: {e}");
                std::process::exit(1);
            }
        };
        match akis_core::manager::torrent::parse_torrent(&bytes) {
            Ok(meta) => {
                if a.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&meta).unwrap_or_default()
                    );
                } else {
                    println!(
                        "{} · hash: {}\nBoyut: {} · {} parça ({}) · {} dosya · {} tracker",
                        meta.name,
                        meta.info_hash,
                        human(meta.total_size as f64),
                        meta.piece_count,
                        human(meta.piece_length as f64),
                        meta.files.iter().filter(|f| !f.pad).count(),
                        meta.trackers.len()
                    );
                    // Dolgu dosyaları (BEP 47) gösterilmez; sıralar torrent-get --files içindir.
                    for f in meta.files.iter().filter(|f| !f.pad) {
                        println!("  [{}] {} ({})", f.index, f.rel_path, human(f.size as f64));
                    }
                }
                0
            }
            Err(e) => {
                eprintln!("hata: {e}");
                1
            }
        }
    }
}

fn cmd_torrent_create(a: &Args) -> i32 {
    let Some(src) = a.positional.get(1) else {
        die("torrent-create bir kaynak dosya veya klasör ister");
    };
    let out_path = a.out.clone().unwrap_or_else(|| {
        let p = std::path::Path::new(src);
        let base = p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "cikti".into());
        PathBuf::from(format!("{base}.torrent"))
    });
    let piece_bytes = a.piece_kb.map(|k| k.saturating_mul(1024));
    match akis_core::manager::torrent::create_torrent(
        std::path::Path::new(src),
        &a.trackers,
        piece_bytes,
        a.private,
        a.comment.as_deref(),
    ) {
        Ok((bytes, meta)) => match std::fs::write(&out_path, &bytes) {
            Ok(()) => {
                if a.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&meta).unwrap_or_default()
                    );
                } else {
                    println!(
                        "oluşturuldu: {} ({} · hash: {} · {} parça)",
                        out_path.display(),
                        human(meta.total_size as f64),
                        meta.info_hash,
                        meta.piece_count
                    );
                }
                0
            }
            Err(e) => {
                eprintln!("yazılamadı: {e}");
                1
            }
        },
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

async fn cmd_torrent_get(a: &Args) -> i32 {
    use akis_core::manager::torrent::TorrentState;
    let Some(src) = a.positional.get(1) else {
        die("torrent-get bir magnet:? bağlantısı veya .torrent dosyası ister");
    };
    if a.torrent_files.is_some() && src.to_ascii_lowercase().starts_with("magnet:?") {
        die(
            "--files yalnızca .torrent dosyasıyla kullanılır (magnet'in dosya listesi sonradan gelir)",
        );
    }
    let m = open(a);
    let opts = akis_core::manager::torrent::TorrentAddOptions {
        save_dir: a.out.clone(),
        sequential: a.sequential,
        start_paused: a.queue,
        selected_files: a.torrent_files.clone(),
        ..Default::default()
    };
    let res = if src.to_ascii_lowercase().starts_with("magnet:?") {
        m.add_magnet(src, opts)
    } else {
        match std::fs::read(src) {
            Ok(bytes) => m.add_torrent_bytes(&bytes, opts),
            Err(e) => {
                eprintln!("hata: {e}");
                std::process::exit(1);
            }
        }
    };
    let rec = match res {
        Ok(rec) => rec,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    if !a.json {
        println!("#{} {} ({})", rec.id, rec.name, rec.info_hash);
    }
    // Duraklatılmış eklendiyse ya da veritabanı uygulamadaysa indirmeyi uygulama yapar.
    let finished = |r: &akis_core::manager::torrent::TorrentRecord| {
        matches!(r.state, TorrentState::Done | TorrentState::Seeding)
            && r.piece_count > 0
            && r.files
                .iter()
                .filter(|f| f.selected)
                .all(|f| f.completed_bytes >= f.size)
    };
    if a.queue || finished(&rec) {
        if a.json {
            println!("{}", serde_json::to_string(&rec).unwrap_or_default());
        }
        return 0;
    }
    if !m.is_owner() {
        eprintln!("veritabanını başka bir Akış süreci (uygulama) kullanıyor; torrent orada iner");
        return 0;
    }
    m.run_torrent_engine();
    let id = rec.id;
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                let _ = m.set_torrent_state(id, TorrentState::Paused);
                eprintln!("\nduraklatıldı; sürdürmek için aynı komutu yeniden çalıştırın");
                break 130;
            }
            _ = tick.tick() => {
                let Some(r) = m.list_torrents().into_iter().find(|t| t.id == id) else {
                    eprintln!("hata: torrent listeden kaldırıldı");
                    break 1;
                };
                if r.state == TorrentState::Error {
                    eprintln!("\nhata: {}", r.error.as_deref().unwrap_or("torrent indirilemedi"));
                    break 1;
                }
                if r.state == TorrentState::Paused {
                    eprintln!("\nduraklatıldı");
                    break 0;
                }
                if !a.json {
                    let pct = if r.total_size > 0 {
                        r.downloaded_bytes as f64 * 100.0 / r.total_size as f64
                    } else {
                        0.0
                    };
                    let what = if r.piece_count == 0 { " (üst veri aranıyor)" } else { "" };
                    eprint!(
                        "\r{:5.1}%  {}/sn  {} eş{what}          ",
                        pct,
                        human(r.down_bps as f64),
                        r.peers.len()
                    );
                }
                if finished(&r) {
                    if a.json {
                        println!("{}", serde_json::to_string(&r).unwrap_or_default());
                    } else {
                        eprintln!("\nbitti: {}", r.save_dir.join(&r.name).display());
                    }
                    break 0;
                }
            }
        }
    }
}

fn cmd_add(a: &Args) -> i32 {
    let Some(url) = a.positional.get(1) else {
        die("add bir URL ister");
    };
    let m = open(a);
    apply_overrides(&m, a);
    let mut settings = settings_from(a);
    settings.private = a.private;
    match m.add(AddRequest {
        url: url.clone(),
        dir: a.out.clone(),
        name: a.name.clone(),
        connections: a.connections,
        expected_sha256: a.sha256.clone(),
        settings,
        queue: a.queue,
        queue_id: None,
        category: a.category.clone(),
        note: None,
        on_duplicate: a.dup,
        hold: false,
        adopt: None,
    }) {
        Ok(r) => {
            if a.json {
                println!("{}", serde_json::to_string(&r).unwrap_or_default());
            } else {
                println!("#{} eklendi ({:?})", r.id, r.status);
            }
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

/// Liste dosyasını içe aktarır (A12, #29): `.ef2`, düz metin ya da uzantısını bildiren
/// içe aktarıcı eklentinin okuduğu biçim. `--queue` yoksa hemen başlar.
fn cmd_import(a: &Args) -> i32 {
    let Some(path) = a.positional.get(1) else {
        die("import bir liste dosyası ister");
    };
    let m = open(a);
    apply_overrides(&m, a);
    let list = match m.read_list_file(std::path::Path::new(path)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    let sum = m.add_many(
        list.entries,
        akis_core::BulkOptions {
            dir: a.out.clone(),
            start: !a.queue,
            category: a.category.clone(),
            ..Default::default()
        },
    );
    if a.json {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "summary": sum,
                "unsupported": list.unsupported,
            }))
            .unwrap_or_default()
        );
    } else {
        println!(
            "{} eklendi, {} zaten listede, {} eklenemedi, {} desteklenmeyen bağlantı",
            sum.added.len(),
            sum.skipped.len(),
            sum.failed.len(),
            list.unsupported.len()
        );
    }
    // Hiçbiri eklenemediyse hata; zaten listede olanlar hata sayılmaz.
    i32::from(sum.added.is_empty() && !sum.failed.is_empty())
}

fn cmd_status(a: &Args) -> i32 {
    let m = open(a);
    let items = m.list().unwrap_or_default();
    if a.json {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "counts": m.api_counts(),
                "items": items.into_iter().map(|r| m.to_api_item(r)).collect::<Vec<_>>()
            }))
            .unwrap_or_default()
        );
    } else {
        let c = m.api_counts();
        println!(
            "toplam: {} · süren: {} · sırada: {} · duraklatılan: {} · bitti: {} · hata: {}",
            c.total, c.running, c.queued, c.paused, c.done, c.failed
        );
        for r in items {
            println!(
                "#{:<4} {:?}  {}  {}",
                r.id,
                r.status,
                r.name.as_deref().unwrap_or(&r.url),
                r.size
                    .map(|s| human(s as f64))
                    .unwrap_or_else(|| "—".into())
            );
        }
    }
    0
}

fn cmd_pause(a: &Args) -> i32 {
    let m = open(a);
    match a.positional.get(1).map(String::as_str) {
        Some("all") | None => {
            m.pause_all();
            if a.json {
                println!("{{\"paused_all\":true}}");
            } else {
                println!("tüm etkin indirmeler duraklatıldı");
            }
            0
        }
        Some(s) => {
            let id: DownloadId = s.parse().unwrap_or_else(|_| die("ID sayı olmalı"));
            let ok = m.pause(id);
            if a.json {
                println!("{{\"id\":{id},\"paused\":{ok}}}");
            } else {
                println!("#{id} duraklatıldı: {ok}");
            }
            0
        }
    }
}

fn cmd_start(a: &Args) -> i32 {
    let Some(s) = a.positional.get(1) else {
        die("start bir indirme ID ister");
    };
    let id: DownloadId = s.parse().unwrap_or_else(|_| die("ID sayı olmalı"));
    let m = open(a);
    match m.resume(id) {
        Ok(r) => {
            if a.json {
                println!("{}", serde_json::to_string(&r).unwrap_or_default());
            } else {
                println!("#{id} başlatıldı");
            }
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

fn cmd_remove_or_delete(with_file: bool, a: &Args) -> i32 {
    let Some(s) = a.positional.get(1) else {
        die("bir indirme ID ister");
    };
    let id: DownloadId = s.parse().unwrap_or_else(|_| die("ID sayı olmalı"));
    let m = open(a);
    match m.delete(&[id], with_file) {
        Ok(n) => {
            if a.json {
                println!("{{\"id\":{id},\"removed\":{n},\"with_file\":{with_file}}}");
            } else {
                println!("#{id} kaldırıldı (dosyayla: {with_file})");
            }
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

async fn cmd_api(a: &Args) -> i32 {
    let m: Arc<Manager> = open(a);
    let mut cfg = m.automation_api_config();
    if let Some(p) = a.port {
        cfg.port = p;
    }
    match a.positional.get(1).map(String::as_str) {
        Some("token") => api_token(&m, a),
        Some("on") => {
            cfg.enabled = true;
            let _ = m.set_automation_api_config(cfg.clone());
            let tok = m.ensure_automation_api_token().unwrap_or_default();
            if a.json {
                println!(
                    "{}",
                    serde_json::to_string(
                        &serde_json::json!({ "enabled": true, "port": cfg.port, "token": tok })
                    )
                    .unwrap_or_default()
                );
            } else {
                println!("yerel API etkin (127.0.0.1:{})", cfg.port);
            }
            0
        }
        Some("off") => {
            cfg.enabled = false;
            let _ = m.set_automation_api_config(cfg);
            if a.json {
                println!("{{\"enabled\":false}}");
            } else {
                println!("yerel API kapatıldı");
            }
            0
        }
        Some("serve") => {
            let tok = m.ensure_automation_api_token().unwrap_or_else(|e| {
                eprintln!("hata: {e}");
                std::process::exit(1);
            });
            match m.start_automation_api(cfg.port, tok).await {
                Ok(srv) => {
                    eprintln!(
                        "Akış otomasyon API'si dinliyor: http://{} (Ctrl-C ile durdur)",
                        srv.addr
                    );
                    let _ = tokio::signal::ctrl_c().await;
                    srv.stop();
                    0
                }
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        _ => {
            if a.json {
                println!("{}", serde_json::to_string(&cfg).unwrap_or_default());
            } else {
                println!(
                    "yerel API: {} (port {})",
                    if cfg.enabled { "açık" } else { "kapalı" },
                    cfg.port
                );
            }
            0
        }
    }
}

/// `akis api token list | add AD [read|write|admin] | revoke KİMLİK` (M03).
///
/// Kapsamlı jetonlar veritabanında yalnızca SHA-256 özetiyle durur; düz jeton bir kez, üretilirken
/// gösterilir. Anahtar Zinciri'ne dokunulmaz.
fn api_token(m: &Manager, a: &Args) -> i32 {
    use akis_core::manager::api::TokenScope;
    let scope_name = |s: TokenScope| match s {
        TokenScope::Read => "read",
        TokenScope::Write => "write",
        TokenScope::Admin => "admin",
    };
    // Bütün yardım metni yerine kısa hata.
    let fail = |msg: &str| -> ! {
        eprintln!("hata: {msg}");
        std::process::exit(2)
    };
    match a.positional.get(2).map(String::as_str) {
        Some("add") => {
            let Some(name) = a
                .positional
                .get(3)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                fail("kullanım: akis api token add AD [read|write|admin]");
            };
            // Varsayılan en dar yetki: yalnızca okuma.
            let scope = match a.positional.get(4).map(String::as_str) {
                None | Some("read") => TokenScope::Read,
                Some("write") => TokenScope::Write,
                Some("admin") => TokenScope::Admin,
                Some(o) => fail(&format!("bilinmeyen yetki: {o} (read, write ya da admin)")),
            };
            let (rec, raw) = m.issue_scoped_api_token(name, scope).unwrap_or_else(|e| {
                fail(&format!("{e}"));
            });
            if a.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "id": rec.id, "name": rec.name, "scope": scope_name(rec.scope),
                        "created_at": rec.created_at, "token": raw,
                    })
                );
            } else {
                println!("{raw}");
                eprintln!(
                    "{} ({}, {}): jeton yalnızca şimdi gösterilir; Akış saklamaz.",
                    rec.id,
                    rec.name,
                    scope_name(rec.scope)
                );
            }
            0
        }
        Some("revoke") => {
            let Some(id) = a.positional.get(3) else {
                fail("kullanım: akis api token revoke KİMLİK");
            };
            match m.revoke_scoped_api_token(id) {
                Ok(true) => {
                    println!("{id} geri alındı");
                    0
                }
                Ok(false) => {
                    eprintln!("hata: {id} adlı jeton yok");
                    1
                }
                Err(e) => fail(&format!("{e}")),
            }
        }
        None | Some("list") => {
            let list = m.list_scoped_api_tokens();
            if a.json {
                let rows: Vec<_> = list
                    .iter()
                    .map(|t| {
                        serde_json::json!({
                            "id": t.id, "name": t.name, "scope": scope_name(t.scope),
                            "created_at": t.created_at,
                        })
                    })
                    .collect();
                println!("{}", serde_json::Value::Array(rows));
            } else if list.is_empty() {
                println!("kapsamlı jeton yok");
            } else {
                for t in &list {
                    println!("{}  {:<5}  {}", t.id, scope_name(t.scope), t.name);
                }
            }
            0
        }
        Some(o) => fail(&format!(
            "bilinmeyen alt komut: {o} (list, add ya da revoke)"
        )),
    }
}

async fn cmd_aria2(a: &Args) -> i32 {
    let m: Arc<Manager> = open(a);
    let mut cfg = m.aria2_config();
    if let Some(p) = a.port {
        cfg.port = p;
    }
    if a.lan {
        cfg.allow_lan = true;
    }
    match a.positional.get(1).map(String::as_str) {
        Some("on") => {
            cfg.enabled = true;
            let _ = m.set_aria2_config(cfg.clone());
            let _ = m.ensure_aria2_secret();
            println!(
                "aria2 RPC etkin (port {}, LAN: {})",
                cfg.port, cfg.allow_lan
            );
            0
        }
        Some("off") => {
            cfg.enabled = false;
            let _ = m.set_aria2_config(cfg);
            println!("aria2 RPC kapatıldı");
            0
        }
        Some("serve") => {
            let sec = m.ensure_aria2_secret().unwrap_or_else(|e| {
                eprintln!("hata: {e}");
                std::process::exit(1);
            });
            match m.start_aria2_rpc(cfg.port, cfg.allow_lan, sec).await {
                Ok(srv) => {
                    eprintln!(
                        "Akış aria2 JSON-RPC dinliyor: http://{}/jsonrpc (Ctrl-C ile durdur)",
                        srv.addr
                    );
                    let _ = tokio::signal::ctrl_c().await;
                    srv.stop();
                    0
                }
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        _ => {
            if a.json {
                println!("{}", serde_json::to_string(&cfg).unwrap_or_default());
            } else {
                println!(
                    "aria2 RPC: {} (port {}, LAN: {})",
                    if cfg.enabled { "açık" } else { "kapalı" },
                    cfg.port,
                    cfg.allow_lan
                );
            }
            0
        }
    }
}

fn cmd_mcp(a: &Args) -> i32 {
    let m = open(a);
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    match akis_core::manager::mcp::run_mcp_stdio(&m, stdin.lock(), stdout.lock()) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

fn parse_audio_format(raw: Option<&str>) -> akis_core::manager::video::AudioOutputFormat {
    use akis_core::manager::video::AudioOutputFormat;
    match raw.unwrap_or("mp3_vbr").to_ascii_lowercase().as_str() {
        "original" => AudioOutputFormat::Original,
        "mp3_320" | "320" => AudioOutputFormat::Mp3_320,
        "mp3_256" | "256" => AudioOutputFormat::Mp3_256,
        "mp3_192" | "192" => AudioOutputFormat::Mp3_192,
        "mp3_128" | "128" => AudioOutputFormat::Mp3_128,
        "opus" | "opus_copy" => AudioOutputFormat::OpusCopy,
        "flac" => AudioOutputFormat::Flac,
        _ => AudioOutputFormat::Mp3Vbr,
    }
}

async fn cmd_video_info(a: &Args) -> i32 {
    let Some(url) = a.positional.get(1) else {
        die("video-info bir URL ister");
    };
    let m = open(a);
    match m.probe_video(url, None, None, None).await {
        Ok(info) => {
            if a.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&info).unwrap_or_default()
                );
            } else {
                println!(
                    "{}{}\nSüre: {} sn · {} kalite · {} altyazı · {} bölüm",
                    info.title,
                    if info.drm_protected {
                        " [KORUMALI / DRM]"
                    } else {
                        ""
                    },
                    info.duration_secs
                        .map(|d| format!("{d:.0}"))
                        .unwrap_or_else(|| "—".into()),
                    info.formats.len(),
                    info.subtitles.len(),
                    info.chapters.len()
                );
                for f in info.formats.iter().take(15) {
                    println!(
                        "  {:>6}  {:>5}  {:<4}  {}  {}",
                        f.format_id,
                        f.height
                            .map(|h| format!("{h}p"))
                            .unwrap_or_else(|| "ses".into()),
                        f.ext,
                        if f.hdr { "HDR" } else { "   " },
                        f.filesize
                            .map(|s| human(s as f64))
                            .unwrap_or_else(|| "—".into())
                    );
                }
            }
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

async fn cmd_video_get(a: &Args) -> i32 {
    let Some(url) = a.positional.get(1) else {
        die("video-get bir URL ister");
    };
    let m = open(a);
    let subs: Vec<String> = a
        .subs
        .as_deref()
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let audio_only = if a.audio_only || a.audio_format.is_some() {
        Some(parse_audio_format(a.audio_format.as_deref()))
    } else {
        None
    };
    let req = akis_core::manager::video::VideoDownloadRequest {
        url: url.clone(),
        dir: a.out.clone(),
        format_id: a.format_id.clone(),
        audio_only,
        audio_lang: a.lang.clone(),
        embed_thumbnail: true,
        subtitle_langs: subs,
        embed_subtitles: false,
        embed_chapters: true,
        ..Default::default()
    };
    match m.download_video(req).await {
        Ok(path) => {
            if a.json {
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({ "path": path })).unwrap_or_default()
                );
            } else {
                println!("indirildi: {}", path.display());
            }
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

async fn cmd_playlist_info(a: &Args) -> i32 {
    let Some(url) = a.positional.get(1) else {
        die("playlist-info bir URL ister");
    };
    let m = open(a);
    let start = a.page_start.unwrap_or(1);
    match m.probe_playlist(url, start, 50).await {
        Ok(page) => {
            if a.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&page).unwrap_or_default()
                );
            } else {
                println!(
                    "{} ({} öğe, devamı: {})",
                    page.title,
                    page.entries.len(),
                    if page.has_more { "var" } else { "yok" }
                );
                for e in &page.entries {
                    println!("  {:>3}. {}  ({})", e.index, e.title, e.url);
                }
            }
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

async fn cmd_playlist_get(a: &Args) -> i32 {
    let Some(url) = a.positional.get(1) else {
        die("playlist-get bir URL ister");
    };
    let m = open(a);
    let limit = a.max_files.unwrap_or(50);
    let page = match m
        .probe_playlist(url, a.page_start.unwrap_or(1), limit)
        .await
    {
        Ok(p) => p,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    let mut done = Vec::new();
    for entry in page.entries.into_iter().take(limit) {
        let req = akis_core::manager::video::VideoDownloadRequest {
            url: entry.url,
            dir: a.out.clone(),
            format_id: a.format_id.clone(),
            audio_only: if a.audio_only || a.audio_format.is_some() {
                Some(parse_audio_format(a.audio_format.as_deref()))
            } else {
                None
            },
            audio_lang: a.lang.clone(),
            embed_thumbnail: true,
            ..Default::default()
        };
        match m.download_video(req).await {
            Ok(p) => {
                if !a.json {
                    println!("indirildi: {}", p.display());
                }
                done.push(p);
            }
            Err(e) => eprintln!("atlandı ({}): {e}", entry.title),
        }
    }
    if a.json {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({ "downloaded": done })).unwrap_or_default()
        );
    }
    0
}

async fn cmd_gallery_get(a: &Args) -> i32 {
    let Some(url) = a.positional.get(1) else {
        die("gallery-get bir URL ister");
    };
    let m = open(a);
    let req = akis_core::manager::gallery::GalleryStartRequest {
        url: url.clone(),
        dir: a.out.clone(),
        max_files: a.max_files,
        ..Default::default()
    };
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let quiet = a.json;
    let last = std::sync::Mutex::new((0, 0));
    let waiting = std::sync::atomic::AtomicBool::new(false);
    let show = |p: akis_core::download::Progress| {
        let Some(d) = p.detail else {
            return;
        };
        let resting = d.stage == Some(akis_core::download::Stage::Waiting);
        if !quiet && resting && !waiting.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!("\nsite dinleniyor, kendiliğinden sürecek");
        } else if !resting {
            waiting.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        let Some(items) = d.items else {
            return;
        };
        let mut last = last.lock().unwrap();
        if !quiet && *last != items {
            *last = items;
            eprint!("\r{} / {} resim", items.0, items.1);
        }
    };
    let out = m.download_gallery(&req, stop, &show).await;
    if !quiet {
        eprintln!();
    }
    match out {
        Ok(out) => {
            if a.json {
                println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            } else {
                println!(
                    "galeri tamamlandı: {} yeni dosya ({} atlandı) → {}",
                    out.new_files,
                    out.skipped,
                    out.dir.display()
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

/// Araç adı (CLI): `yt-dlp`, `deno`/`js`, `ffmpeg`, `ffprobe`, `gallery-dl`.
fn tool_kind(name: &str) -> Option<akis_core::manager::tools::ToolKind> {
    use akis_core::manager::tools::ToolKind;
    Some(match name.to_ascii_lowercase().as_str() {
        "yt-dlp" | "ytdlp" => ToolKind::YtDlp,
        "deno" | "js" | "js-runtime" => ToolKind::JsRuntime,
        "ffmpeg" => ToolKind::Ffmpeg,
        "ffprobe" => ToolKind::Ffprobe,
        "gallery-dl" => ToolKind::GalleryDl,
        _ => return None,
    })
}

/// I11: araç durumu; ad verilirse resmî kaynaktan doğrulamalı kurulum/güncelleme ya da geri alma.
async fn cmd_update_helpers(a: &Args) -> i32 {
    use akis_core::manager::tools::{ToolKind, UpdateOutcome, official_source, rollback_binary};
    let m = open(a);
    let names: Vec<&str> = a.positional.iter().skip(1).map(String::as_str).collect();
    if names.is_empty() {
        let list = m.inspect_tools();
        if a.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&list).unwrap_or_default()
            );
        } else {
            for t in list {
                println!(
                    "{:<38}  {:<8}  {}  {}",
                    t.name,
                    t.source,
                    t.path.as_deref().unwrap_or("eksik"),
                    t.version.as_deref().unwrap_or("")
                );
                if t.path.is_none()
                    && let Some(h) = t.hint
                {
                    println!("{:<38}  kurmak için: {h}", "");
                }
            }
        }
        return 0;
    }
    if names[0] == "rollback" {
        let Some(kind) = names.get(1).and_then(|n| tool_kind(n)) else {
            eprintln!(
                "kullanım: akis update-helpers rollback yt-dlp|deno|ffmpeg|ffprobe|gallery-dl"
            );
            return 2;
        };
        return match rollback_binary(kind, &m.tools_managed_dir()) {
            Ok(p) => {
                println!(
                    "{} önceki sürüme döndü: {}",
                    kind.display_name(),
                    p.display()
                );
                0
            }
            Err(e) => {
                eprintln!("hata: {e}");
                1
            }
        };
    }
    let mut kinds: Vec<ToolKind> = Vec::new();
    for n in &names {
        let picked: Vec<ToolKind> = if *n == "all" {
            [ToolKind::YtDlp, ToolKind::JsRuntime]
                .into_iter()
                .filter(|k| official_source(*k).is_some())
                .collect()
        } else if let Some(k) = tool_kind(n) {
            vec![k]
        } else {
            eprintln!("bilinmeyen araç: {n} (yt-dlp, deno, ffmpeg, ffprobe, gallery-dl, all)");
            return 2;
        };
        for k in picked {
            if !kinds.contains(&k) {
                kinds.push(k);
            }
        }
    }
    let mut code = 0;
    for kind in kinds {
        match m.update_tool(kind).await {
            Ok(u) if a.json => println!("{}", serde_json::to_string(&u).unwrap_or_default()),
            Ok(u) => {
                let what = match u.outcome {
                    UpdateOutcome::Installed => "kuruldu",
                    UpdateOutcome::Updated => "güncellendi",
                    UpdateOutcome::UpToDate => "zaten güncel",
                };
                println!(
                    "{}: {what} — {} ({})",
                    kind.display_name(),
                    u.version.as_deref().unwrap_or("?"),
                    u.path
                );
            }
            Err(e) => {
                if a.json {
                    println!(
                        "{}",
                        serde_json::json!({ "kind": kind, "error": e.to_string() })
                    );
                } else {
                    eprintln!("{}: {e}", kind.display_name());
                }
                code = 1;
            }
        }
    }
    code
}

fn env_or(flag: Option<&str>, key: &str) -> Option<String> {
    flag.map(String::from)
        .or_else(|| std::env::var(key).ok().filter(|s| !s.trim().is_empty()))
}

/// N02: Headless sunucu kipi (`akis serve` + Docker / Unraid ortam değişkenleri).
async fn cmd_serve(a: &Args) -> i32 {
    let data_dir = a
        .data_dir
        .clone()
        .or_else(|| std::env::var_os("AKIS_DATA").map(PathBuf::from));
    let dl_dir = a
        .downloads_dir
        .clone()
        .or_else(|| std::env::var_os("AKIS_DOWNLOADS").map(PathBuf::from))
        .or_else(|| a.out.clone())
        .or_else(crate::portable_downloads)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let _ = std::fs::create_dir_all(&dl_dir);
    let db_path =
        a.db.clone()
            .or_else(|| data_dir.as_ref().map(|d| d.join("akis.db")))
            .or_else(akis_core::default_db_path)
            .unwrap_or_else(|| die("veritabanı konumu bulunamadı; --data veya --db verin"));
    if let Some(p) = db_path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let store = akis_core::Store::open(&db_path).unwrap_or_else(|e| {
        eprintln!("hata: {e}");
        std::process::exit(1);
    });
    let m = Manager::new(Arc::new(store), dl_dir).unwrap_or_else(|e| {
        eprintln!("hata: {e}");
        std::process::exit(1);
    });
    m.allow_insecure_http
        .store(a.allow_http, std::sync::atomic::Ordering::Relaxed);

    if let Some(cat_raw) = env_or(a.categories_flag.as_deref(), "AKIS_CATEGORIES") {
        let on = matches!(
            cat_raw.to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        );
        let mut p = m.preferences();
        p.category_folders = on;
        let _ = m.set_preferences(p);
    }
    let listen = env_or(a.listen.as_deref(), "AKIS_LISTEN").unwrap_or_else(|| "0.0.0.0".into());
    let port: u16 = a
        .port
        .or_else(|| std::env::var("AKIS_PORT").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(akis_core::manager::remote::DEFAULT_REMOTE_PORT);
    let hosts_note = env_or(a.hosts.as_deref(), "AKIS_HOSTS");

    let srv = match m.start_remote_server(&listen, port).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    let pair = srv.generate_pairing_code(Some(&listen));

    let enable_aria2 = a.aria2_flag
        || matches!(
            std::env::var("AKIS_ARIA2")
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str(),
            "1" | "true" | "on" | "yes"
        );
    let mut aria2_srv = None;
    if enable_aria2 {
        let a_port = a
            .aria2_port
            .or_else(|| {
                std::env::var("AKIS_ARIA2_PORT")
                    .ok()
                    .and_then(|s| s.parse().ok())
            })
            .unwrap_or(akis_core::manager::aria2::DEFAULT_ARIA2_PORT);
        let secret = env_or(a.aria2_secret.as_deref(), "AKIS_ARIA2_SECRET")
            .unwrap_or_else(|| m.ensure_aria2_secret().unwrap_or_default());
        // aria2 de ana sunucuyla aynı adreste dinler; `--listen 127.0.0.1` verilince dışa açılmaz.
        let bind: std::net::IpAddr = if listen.eq_ignore_ascii_case("localhost") {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            listen
                .parse()
                .unwrap_or_else(|_| die(&format!("geçersiz dinleme adresi: {listen}")))
        };
        match m.start_aria2_rpc_on(bind, a_port, secret).await {
            Ok(h) => {
                eprintln!("aria2 JSON-RPC dinliyor: http://{}/jsonrpc", h.addr);
                aria2_srv = Some(h);
            }
            Err(e) => eprintln!("aria2 başlatılamadı: {e}"),
        }
    }

    let m_sched = m.clone();
    tokio::spawn(async move {
        m_sched.run_scheduler();
        m_sched.run_pac_keeper();
        m_sched.run_torrent_engine();
        m_sched.run_torrent_watch();
        // İçerik dizini (#18) ve işlem hattı kuralları ekransız da çalışsın.
        m_sched.run_finish_hooks();
    });

    if a.json {
        println!(
            "{}",
            serde_json::to_string(&serde_json::json!({
                "listen": srv.addr.to_string(),
                "fingerprint": srv.fingerprint,
                "pairing_code": pair.code,
                "qr_uri": pair.qr_uri,
                "hosts": hosts_note,
            }))
            .unwrap_or_default()
        );
    } else {
        eprintln!(
            "Akış headless sunucu dinliyor: http://{} ({})\nParmak izi: {}\nİlk eşleştirme kodu (5 dk): {}\nQR URI: {}{}\nDurdurmak için Ctrl-C.",
            srv.addr,
            if srv.addr.ip().is_loopback() {
                "yalnızca bu bilgisayar"
            } else {
                "yerel ağa açık"
            },
            srv.fingerprint,
            pair.code,
            pair.qr_uri,
            hosts_note
                .as_deref()
                .map(|h| format!("\nİzinli hostlar: {h}"))
                .unwrap_or_default()
        );
    }

    let _ = tokio::signal::ctrl_c().await;
    srv.stop();
    if let Some(h) = aria2_srv {
        h.stop();
    }
    0
}

/// N01: Eşleştirme için geçici sunucu açıp 6 haneli kod ve QR URI üretir.
async fn cmd_pair(a: &Args) -> i32 {
    let m = open(a);
    let cfg = m.remote_config();
    let listen = a.listen.as_deref().unwrap_or(&cfg.listen_addr);
    let port = a.port.unwrap_or(cfg.port);
    let srv = match m.start_remote_server(listen, port).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    let info = srv.generate_pairing_code(Some(listen));
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&info).unwrap_or_default()
        );
    } else {
        println!(
            "Eşleştirme kodu: {}\nQR URI: {}\nParmak izi: {}\nSunucu açık (https://{}) — eşleşme bitince Ctrl-C ile çıkın.",
            info.code, info.qr_uri, info.fingerprint, srv.addr
        );
    }
    let _ = tokio::signal::ctrl_c().await;
    srv.stop();
    0
}

/// #18 + #19: biten dosyanın özetini sunucudaki yan dosyayla (`.sha256`, `SHA256SUMS`)
/// karşılaştırır, imza dosyası var mı bakar ve aynı içerikli başka indirmeleri listeler.
async fn cmd_verify(a: &Args) -> i32 {
    use akis_core::manager::integrity::SignatureStatus;
    let id: DownloadId = a
        .positional
        .get(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| die("kullanım: akis verify ID"));
    let m = open(a);
    apply_overrides(&m, a);
    let Some(rec) = m
        .list()
        .unwrap_or_default()
        .into_iter()
        .find(|r| r.id == id)
    else {
        eprintln!("hata: #{id} bulunamadı");
        return 1;
    };
    let Some(path) = rec.path.clone().filter(|p| p.is_file()) else {
        eprintln!("hata: #{id} için diskte dosya yok (indirme bitmemiş ya da dosya taşınmış)");
        return 1;
    };
    let name = rec
        .name
        .clone()
        .or_else(|| path.file_name().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "dosya".into());
    let report = match m.discover_sidecar_integrity(&rec.url, &path).await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    let dups = match m.index_and_find_content_duplicates(rec.id, &rec.url, &name, &path) {
        Ok((_, d)) => d,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    let code = if report.checksum_matched == Some(false) {
        1
    } else {
        0
    };
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "id": id,
                "path": path,
                "sidecar": report,
                "duplicates": dups,
            }))
            .unwrap_or_default()
        );
        return code;
    }
    println!("#{id} {}", path.display());
    println!("  SHA-256: {}", report.actual_sha256);
    match (
        report.checksum_matched,
        report.checksum_source_url.as_deref(),
    ) {
        (Some(true), Some(src)) => println!("  Yan dosya: eşleşti ({src})"),
        (Some(false), src) => println!(
            "  Yan dosya: UYUŞMUYOR ({}), beklenen {}",
            src.unwrap_or("?"),
            report.expected_sha256.as_deref().unwrap_or("?")
        ),
        _ => println!("  Yan dosya: sunucuda bu dosyanın özeti bulunamadı"),
    }
    match (report.signature_status, report.signature_url.as_deref()) {
        (SignatureStatus::NotFound, _) => println!("  İmza: bulunamadı"),
        (_, Some(u)) => println!("  İmza dosyası var, Akış doğrulamıyor: {u}"),
        _ => {}
    }
    if dups.is_empty() {
        println!("  Aynı içerik: başka dosya yok");
    } else {
        for d in &dups {
            let kind = if d.same_url {
                "aynı bağlantı"
            } else {
                "başka bağlantı"
            };
            println!(
                "  Aynı içerik: #{} {} ({kind})",
                d.other_id,
                d.other_path.display()
            );
        }
    }
    code
}

fn cmd_devices(a: &Args) -> i32 {
    let m = open(a);
    let devices = m.list_paired_devices();
    let peers = m.list_remote_peers();
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "paired_devices": devices,
                "remote_peers": peers,
            }))
            .unwrap_or_default()
        );
    } else {
        println!("Bu cihaza eşleşenler ({}):", devices.len());
        for d in &devices {
            println!(
                "  {}  {}  (eşleşme: {}, son: {})",
                d.id, d.name, d.paired_at, d.last_seen
            );
        }
        println!("Gönderim hedefleri ({}):", peers.len());
        for p in &peers {
            println!("  {}  {}  {}", p.id, p.name, p.base_url);
        }
    }
    0
}

async fn cmd_pair_with(a: &Args) -> i32 {
    let Some(url) = a.positional.get(1) else {
        die(
            "pair-with bir https://IP:PORT adresi ve 6 haneli KOD ya da QR'daki akis://pair?… adresini ister",
        );
    };
    let code = a.positional.get(2).map(String::as_str).unwrap_or("");
    let m = open(a);
    match m
        .pair_with_remote(url, code, a.name.as_deref(), a.fingerprint.as_deref())
        .await
    {
        Ok(peer) => {
            if a.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&peer).unwrap_or_default()
                );
            } else {
                println!(
                    "eşleştirildi: {} ({} · {})\nkarşı cihazın sertifikası: {}",
                    peer.name, peer.id, peer.base_url, peer.fingerprint
                );
                if a.fingerprint.is_none() && !url.starts_with("akis://") {
                    println!(
                        "Bu parmak izi karşı cihazın eşleştirme ekranındakiyle aynı olmalı; değilse `akis unpair` ile kaldırın."
                    );
                }
            }
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

async fn cmd_send(a: &Args) -> i32 {
    let (Some(peer), Some(target)) = (a.positional.get(1), a.positional.get(2)) else {
        die("send bir HEDEF cihaz kimliği/adı ve DOSYA/URL/MAGNET ister");
    };
    let m = open(a);
    match m.send_to_peer(peer, target).await {
        Ok(out) => {
            if a.json {
                println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            } else {
                println!(
                    "gönderildi ({}): {} bayt{}",
                    out.mode,
                    out.bytes_sent,
                    out.sha256
                        .as_deref()
                        .map(|s| format!(" · sha256={}", &s[..12]))
                        .unwrap_or_default()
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

fn cmd_unpair(a: &Args) -> i32 {
    let Some(id) = a.positional.get(1) else {
        die("unpair bir cihaz veya hedef KİMLİK ister");
    };
    let m = open(a);
    let d_ok = m.unpair_device(id).unwrap_or(false);
    let p_ok = m.remove_remote_peer(id).unwrap_or(false);
    let removed = d_ok || p_ok;
    if a.json {
        println!("{{\"id\":\"{id}\",\"removed\":{removed}}}");
    } else if removed {
        println!("{id} eşleşmesi kaldırıldı");
    } else {
        eprintln!("bulunamadı: {id}");
        return 1;
    }
    0
}

fn cmd_sync_export(a: &Args) -> i32 {
    let (Some(path), Some(pass)) = (a.positional.get(1), a.positional.get(2)) else {
        die("sync-export bir DOSYA ve PAROLA ister");
    };
    let m = open(a);
    match m.export_encrypted_sync(std::path::Path::new(path), pass) {
        Ok(rep) => {
            if a.json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
            } else {
                println!(
                    "şifreli eşitleme yazıldı: {path} ({} bayt, {} kural)",
                    rep.bytes, rep.pipeline_rules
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

fn cmd_sync_import(a: &Args) -> i32 {
    let (Some(path), Some(pass)) = (a.positional.get(1), a.positional.get(2)) else {
        die("sync-import bir DOSYA ve PAROLA ister");
    };
    let m = open(a);
    match m.import_encrypted_sync(std::path::Path::new(path), pass, a.yes) {
        Ok(rep) => {
            if a.json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
            } else {
                println!(
                    "şifreli eşitleme uygulandı (cihaz {}, {} kural)",
                    rep.device_id, rep.pipeline_rules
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

fn cmd_throttle(a: &Args) -> i32 {
    let m = open(a);
    let mut cfg = m.throttle_config();
    if let Some(arg) = a.positional.get(1) {
        if arg.eq_ignore_ascii_case("off") || arg == "0" {
            cfg.enabled = false;
            cfg.global_bps = 0;
        } else if let Ok(kbs) = arg.parse::<u64>() {
            cfg.enabled = true;
            cfg.global_bps = kbs * 1024;
        } else {
            die("throttle `off` veya KB/sn cinsinden sayı ister");
        }
        if let Err(e) = m.set_throttle_config(cfg.clone()) {
            eprintln!("hata: {e}");
            return 1;
        }
    }
    if a.json {
        println!("{}", serde_json::to_string_pretty(&cfg).unwrap_or_default());
    } else if cfg.enabled && cfg.global_bps > 0 {
        println!("hız sınırı etkin: {}/sn", human(cfg.global_bps as f64));
    } else {
        println!("hız sınırı kapalı (sınırsız)");
    }
    0
}

fn cmd_quota(a: &Args) -> i32 {
    let m = open(a);
    if let Some(arg) = a.positional.get(1) {
        let mut cfg = m.throttle_config();
        if arg.eq_ignore_ascii_case("off") {
            cfg.quota = None;
        } else {
            let hours: u32 = arg
                .parse()
                .unwrap_or_else(|_| die("quota SAAT MB veya `off` ister"));
            let mb: u64 = a
                .positional
                .get(2)
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(|| die("quota SAAT MB ister"));
            cfg.quota = Some(akis_core::manager::throttle::QuotaConfig {
                enabled: true,
                window_hours: hours,
                // Ondalık MB (1 000 000 bayt): masaüstü ve `human` ile aynı birim.
                max_bytes: mb.saturating_mul(1_000_000),
            });
        }
        if let Err(e) = m.set_throttle_config(cfg) {
            eprintln!("hata: {e}");
            return 1;
        }
    }
    let st = m.quota_status();
    if a.json {
        println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
    } else if st.enabled {
        println!(
            "kota ({} saat): {} / {} (kalan: {})",
            st.window_hours,
            human(st.used_bytes as f64),
            human(st.max_bytes as f64),
            human(st.remaining_bytes as f64)
        );
    } else {
        println!("veri kotası kapalı");
    }
    0
}

async fn cmd_pac_test(a: &Args) -> i32 {
    let (Some(pac_src), Some(target)) = (a.positional.get(1), a.positional.get(2)) else {
        die("pac-test PAC_DOSYA_VEYA_URL HEDEF_URL ister");
    };
    let m = open(a);
    let dirs = match m.test_pac_source(pac_src, target).await {
        Ok(d) => d,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&dirs).unwrap_or_default()
        );
    } else {
        for d in &dirs {
            println!("  {d:?}");
        }
    }
    0
}

fn cmd_metalink_add(a: &Args) -> i32 {
    let Some(path) = a.positional.get(1) else {
        die("metalink-add bir .meta4 dosyası ister");
    };
    let xml = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    let m = open(a);
    match m.add_metalink4(&xml, a.out.clone(), a.queue) {
        Ok(recs) => {
            if a.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&recs).unwrap_or_default()
                );
            } else {
                println!("{} Metalink dosyası eklendi", recs.len());
            }
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

fn cmd_plugins(a: &Args) -> i32 {
    use akis_core::manager::plugins as pl;
    let arg = |i: usize, what: &str| -> String {
        a.positional
            .get(i)
            .cloned()
            .unwrap_or_else(|| die(&format!("akis plugins {}: {what} gerekli", a.positional[1])))
    };
    let read = |path: &str| std::fs::read(path).unwrap_or_else(|e| die(&format!("{path}: {e}")));
    let write_new = |path: &std::path::Path, bytes: &[u8], private: bool| {
        use std::io::Write as _;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt as _;
            o.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        o.open(path)
            .and_then(|mut f| f.write_all(bytes))
            .unwrap_or_else(|e| die(&format!("{}: {e}", path.display())));
    };
    let done = |r: Result<(), akis_core::ManagerError>, msg: &str| match r {
        Ok(()) => {
            println!("{msg}");
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    };
    match a.positional.get(1).map(String::as_str) {
        None | Some("list") => {
            let m = open(a);
            let installed = m.installed_plugins();
            let keys = m.trusted_plugin_keys();
            if a.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "installed": installed,
                        "trusted_keys": keys,
                    }))
                    .unwrap_or_default()
                );
                return 0;
            }
            println!("Kurulu eklentiler ({}):", installed.len());
            for p in &installed {
                let trusted = keys.iter().any(|k| {
                    k.public_key_hex
                        .eq_ignore_ascii_case(&p.signer_public_key_hex)
                });
                let kind = match p.manifest.kind {
                    pl::PluginKind::SiteResolver => "site çözücü",
                    pl::PluginKind::Importer => "içe aktarıcı",
                    pl::PluginKind::PipelineStep => "işlem hattı",
                    pl::PluginKind::NotifyChannel => "bildirim",
                };
                println!(
                    "  {} v{} — {} [{kind}]{}{}",
                    p.manifest.id,
                    p.manifest.version,
                    p.manifest.name,
                    if p.enabled { "" } else { " (kapalı)" },
                    if trusted {
                        ""
                    } else {
                        " (imzacıya artık güvenilmiyor; çalışmaz)"
                    }
                );
            }
            println!("Güvenilen imzacılar ({}):", keys.len());
            for k in &keys {
                println!("  {} — {}", k.public_key_hex, k.label);
            }
            0
        }
        Some("keygen") => {
            let path = PathBuf::from(arg(2, "anahtar dosyası"));
            let key = pl::generate_signing_key().unwrap_or_else(|e| die(&e));
            write_new(&path, &key, true);
            println!(
                "İmza anahtarı yazıldı: {} (gizli tutun)\nGenel anahtar: {}",
                path.display(),
                pl::signing_key_public_hex(&key).unwrap_or_default()
            );
            0
        }
        Some("pubkey") => {
            let key = read(&arg(2, "anahtar dosyası"));
            match pl::signing_key_public_hex(&key) {
                Ok(h) => {
                    println!("{h}");
                    0
                }
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        Some("example") => {
            let dir = PathBuf::from(arg(2, "klasör"));
            for (stem, mf, wasm) in pl::example_plugins() {
                let json = serde_json::to_vec_pretty(&mf).unwrap_or_default();
                write_new(&dir.join(format!("{stem}.wasm")), &wasm, false);
                write_new(&dir.join(format!("{stem}.json")), &json, false);
                println!(
                    "Örnek yazıldı: {}/{stem}.json + .wasm ({:?})",
                    dir.display(),
                    mf.kind
                );
            }
            println!(
                "İmzalamak için: akis plugins sign {0}/AD.json {0}/AD.wasm ANAHTAR",
                dir.display()
            );
            0
        }
        Some("sign") => {
            let (mf_path, wasm_path, key_path) = (
                arg(2, "manifest.json"),
                arg(3, "eklenti.wasm"),
                arg(4, "anahtar dosyası"),
            );
            let mf: pl::PluginManifest = serde_json::from_slice(&read(&mf_path))
                .unwrap_or_else(|e| die(&format!("{mf_path}: {e}")));
            let bundle = pl::sign_plugin_bundle(mf, &read(&wasm_path), &read(&key_path))
                .unwrap_or_else(|e| die(&e));
            let out = a.out.clone().unwrap_or_else(|| {
                PathBuf::from(format!(
                    "{}-{}.{}",
                    bundle.envelope.manifest.id,
                    bundle.envelope.manifest.version,
                    pl::PLUGIN_BUNDLE_EXT
                ))
            });
            write_new(
                &out,
                &serde_json::to_vec(&bundle).unwrap_or_default(),
                false,
            );
            println!("İmzalı paket: {}", out.display());
            0
        }
        Some("inspect") => {
            let m = open(a);
            match m.inspect_plugin_bundle(&read(&arg(2, "paket"))) {
                Ok(i) if a.json => {
                    println!("{}", serde_json::to_string_pretty(&i).unwrap_or_default());
                    0
                }
                Ok(i) => {
                    println!(
                        "{} v{} ({})\n{}\nİzinler: {}\nİmzacı: {} — {}\nBoyut: {} bayt{}",
                        i.manifest.name,
                        i.manifest.version,
                        i.manifest.id,
                        i.manifest.description,
                        serde_json::to_string(&i.manifest.capabilities).unwrap_or_default(),
                        i.signer_public_key_hex,
                        i.signer_label.as_deref().unwrap_or("GÜVENİLMİYOR"),
                        i.wasm_size,
                        i.installed_version
                            .map(|v| format!("\nKurulu sürüm: {v}"))
                            .unwrap_or_default()
                    );
                    0
                }
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        Some("install") => {
            let m = open(a);
            match m.install_plugin_bundle(&read(&arg(2, "paket"))) {
                Ok(p) => {
                    println!("Kuruldu: {} v{}", p.manifest.id, p.manifest.version);
                    0
                }
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        Some("trust") => {
            let key = arg(2, "genel anahtar");
            let label = a.positional.get(3..).unwrap_or_default().join(" ");
            let r = open(a).trust_plugin_key(&key, &label).map(|_| ());
            done(r, "İmzacıya güveniliyor.")
        }
        Some("untrust") => {
            let r = open(a).untrust_plugin_key(&arg(2, "genel anahtar"));
            done(
                r,
                "İmzacıya güven kaldırıldı; imzaladığı eklentiler artık çalışmaz.",
            )
        }
        Some("remove") => done(open(a).uninstall_plugin(&arg(2, "kimlik")), "Kaldırıldı."),
        Some(op @ ("enable" | "disable")) => {
            let r = open(a)
                .set_plugin_enabled(&arg(2, "kimlik"), op == "enable")
                .map(|_| ());
            done(
                r,
                if op == "enable" {
                    "Açıldı."
                } else {
                    "Kapatıldı."
                },
            )
        }
        Some("rollback") => {
            let r = open(a).rollback_plugin(&arg(2, "kimlik")).map(|_| ());
            done(r, "Önceki sürüme dönüldü.")
        }
        Some("pin") => {
            let r = open(a)
                .pin_plugin_version(&arg(2, "kimlik"), a.positional.get(3).cloned())
                .map(|_| ());
            done(r, "Sürüm sabitlemesi güncellendi.")
        }
        Some(o) => die(&format!("bilinmeyen plugins işlemi: {o}")),
    }
}

fn cmd_stats(a: &Args) -> i32 {
    let m = open(a);
    let win = match a
        .positional
        .get(1)
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("day") => akis_core::manager::stats::StatsWindow::Day,
        Some("month") => akis_core::manager::stats::StatsWindow::Month,
        Some("all") => akis_core::manager::stats::StatsWindow::All,
        _ => akis_core::manager::stats::StatsWindow::Week,
    };
    match m.stats_summary(win) {
        Ok(st) => {
            if a.json {
                println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
            } else {
                println!(
                    "Toplam: {} ({} tamamlandı, {} başarısız · başarı %{:.1})",
                    human(st.total_bytes as f64),
                    st.completed,
                    st.failed,
                    st.success_rate_pct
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

fn cmd_metered(a: &Args) -> i32 {
    let m = open(a);
    let st = m.metered_status();
    if a.json {
        println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
    } else {
        println!(
            "{}: {}",
            if st.is_metered {
                "ölçülü bağlantı"
            } else {
                "normal ağ"
            },
            st.reason
        );
    }
    0
}

async fn cmd_protocols(a: &Args) -> i32 {
    let m = open(a);
    if let Some(url) = a.positional.get(1) {
        match m.probe_host_protocol(url).await {
            Ok(prof) => {
                if a.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&prof).unwrap_or_default()
                    );
                } else {
                    println!(
                        "{}: anlaşılan={:?}, tercih={:?}, Alt-Svc={} girdi",
                        prof.host,
                        prof.negotiated,
                        prof.preferred,
                        prof.alt_svc.len()
                    );
                }
                0
            }
            Err(e) => {
                eprintln!("hata: {e}");
                1
            }
        }
    } else {
        let mut list: Vec<_> = m.host_protocols().into_values().collect();
        list.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
        if a.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&list).unwrap_or_default()
            );
        } else if list.is_empty() {
            println!("Öğrenilmiş protokol önbelleği boş.");
        } else {
            for p in &list {
                println!(
                    "  {}  {:?} → {:?}  (Alt-Svc: {}, h3 hata: {})",
                    p.host,
                    p.negotiated,
                    p.preferred,
                    p.alt_svc.len(),
                    p.h3_failures
                );
            }
        }
        0
    }
}

fn cmd_wasm_run(a: &Args) -> i32 {
    let (Some(path), Some(url)) = (a.positional.get(1), a.positional.get(2)) else {
        die("wasm-run bir DOSYA.wasm ve URL ister");
    };
    let export_name = a
        .positional
        .get(3)
        .map(String::as_str)
        .unwrap_or("resolve_url");
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("hata: {e}");
            return 1;
        }
    };
    let Some((mut manifest, _)) = akis_core::manager::plugins::reference_plugins()
        .into_iter()
        .next()
    else {
        eprintln!("hata: referans eklenti manifesti bulunamadı");
        return 1;
    };
    manifest.entry_export = export_name.to_string();
    match akis_core::manager::plugins::run_wasm_url_rewriter(
        &bytes,
        &manifest,
        url,
        akis_core::manager::plugins::DEFAULT_WASM_FUEL,
    ) {
        Ok((rewritten, exec)) => {
            if a.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "rewritten": rewritten,
                        "fuel_consumed": exec.fuel_consumed,
                        "memory_pages": exec.memory_pages,
                        "logs": exec.logs,
                    }))
                    .unwrap_or_default()
                );
            } else {
                println!(
                    "çıktı: {rewritten}\nyakıt: {} yönerge · bellek: {} KiB",
                    exec.fuel_consumed,
                    exec.memory_pages * 64
                );
            }
            0
        }
        Err(e) => {
            eprintln!("WASM sanal alan hatası: {e}");
            1
        }
    }
}

fn cmd_zsync_manifest(a: &Args) -> i32 {
    let (Some(file), Some(version), Some(url)) = (
        a.positional.get(1),
        a.positional.get(2),
        a.positional.get(3),
    ) else {
        die("zsync-manifest bir DOSYA, SÜRÜM ve URL ister");
    };
    match akis_core::manager::zsync::build_zsync_manifest(
        std::path::Path::new(file),
        version,
        url,
        akis_core::manager::zsync::DEFAULT_ZSYNC_BLOCK_SIZE,
    ) {
        Ok(mf) => {
            println!("{}", serde_json::to_string_pretty(&mf).unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
        }
    }
}

fn cmd_wake_schedule(a: &Args) -> i32 {
    if let Some(raw_ts) = a.positional.get(1) {
        let Ok(ts) = raw_ts.parse::<i64>() else {
            die("wake-schedule geçerli bir Unix zaman damgası (saniye) ister");
        };
        match akis_core::power::plan_wake_schedule(ts) {
            Ok(plan) => {
                if a.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&plan).unwrap_or_default()
                    );
                } else {
                    println!(
                        "Uyandırma planı ({}): {}\nYönetici izni: {}",
                        plan.platform,
                        plan.summary,
                        if plan.requires_elevation {
                            "gerekli"
                        } else {
                            "gerekmiyor"
                        }
                    );
                }
                0
            }
            Err(e) => {
                eprintln!("hata: {e}");
                1
            }
        }
    } else {
        let wakes = akis_core::power::list_scheduled_wakes();
        if a.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&wakes).unwrap_or_default()
            );
        } else if wakes.is_empty() {
            println!("Kayıtlı sistem uyandırma zamanlayıcısı yok.");
        } else {
            for w in &wakes {
                println!("  {w}");
            }
        }
        0
    }
}
