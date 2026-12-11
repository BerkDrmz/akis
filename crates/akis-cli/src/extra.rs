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
        "torrent-get" => Some(cmd_torrent_get(a)),
        "add" => Some(cmd_add(a)),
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
        "update-helpers" => Some(cmd_update_helpers(a)),
        _ => None,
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
                    println!("{}", serde_json::to_string_pretty(&meta).unwrap_or_default());
                } else {
                    println!(
                        "{} · hash: {}\nBoyut: {} · {} parça ({}) · {} dosya · {} tracker",
                        meta.name,
                        meta.info_hash,
                        human(meta.total_size as f64),
                        meta.piece_count,
                        human(meta.piece_length as f64),
                        meta.files.len(),
                        meta.trackers.len()
                    );
                    for f in &meta.files {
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
                    println!("{}", serde_json::to_string_pretty(&meta).unwrap_or_default());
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

fn cmd_torrent_get(a: &Args) -> i32 {
    let Some(src) = a.positional.get(1) else {
        die("torrent-get bir magnet:? bağlantısı veya .torrent dosyası ister");
    };
    let m = open(a);
    let opts = akis_core::manager::torrent::TorrentAddOptions {
        save_dir: a.out.clone(),
        sequential: a.sequential,
        start_paused: a.queue,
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
    match res {
        Ok(rec) => {
            if a.json {
                println!("{}", serde_json::to_string(&rec).unwrap_or_default());
            } else {
                println!("#{} {} ({})", rec.id, rec.name, rec.info_hash);
            }
            0
        }
        Err(e) => {
            eprintln!("hata: {e}");
            1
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
                r.size.map(|s| human(s as f64)).unwrap_or_else(|| "—".into())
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
        Some("on") => {
            cfg.enabled = true;
            let _ = m.set_automation_api_config(cfg.clone());
            let tok = m.ensure_automation_api_token().unwrap_or_default();
            if a.json {
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({ "enabled": true, "port": cfg.port, "token": tok }))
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
                    eprintln!("Akış otomasyon API'si dinliyor: http://{} (Ctrl-C ile durdur)", srv.addr);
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
            println!("aria2 RPC etkin (port {}, LAN: {})", cfg.port, cfg.allow_lan);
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
                println!("{}", serde_json::to_string_pretty(&info).unwrap_or_default());
            } else {
                println!(
                    "{}{}\nSüre: {} sn · {} kalite · {} altyazı · {} bölüm",
                    info.title,
                    if info.drm_protected { " [KORUMALI / DRM]" } else { "" },
                    info.duration_secs.map(|d| format!("{d:.0}")).unwrap_or_else(|| "—".into()),
                    info.formats.len(),
                    info.subtitles.len(),
                    info.chapters.len()
                );
                for f in info.formats.iter().take(15) {
                    println!(
                        "  {:>6}  {:>5}  {:<4}  {}  {}",
                        f.format_id,
                        f.height.map(|h| format!("{h}p")).unwrap_or_else(|| "ses".into()),
                        f.ext,
                        if f.hdr { "HDR" } else { "   " },
                        f.filesize.map(|s| human(s as f64)).unwrap_or_else(|| "—".into())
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
                println!("{}", serde_json::to_string(&serde_json::json!({ "path": path })).unwrap_or_default());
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
                println!("{}", serde_json::to_string_pretty(&page).unwrap_or_default());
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
    let page = match m.probe_playlist(url, a.page_start.unwrap_or(1), limit).await {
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
        println!("{}", serde_json::to_string(&serde_json::json!({ "downloaded": done })).unwrap_or_default());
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
        title: None,
        dir: a.out.clone(),
        max_files: a.max_files,
    };
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    match m.run_gallery(req, stop).await {
        Ok(out) => {
            if a.json {
                println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            } else {
                println!(
                    "galeri tamamlandı: {} yeni dosya ({} atlandı) → {}",
                    out.newly_downloaded,
                    out.skipped_existing,
                    out.record.dir.display()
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

fn cmd_update_helpers(a: &Args) -> i32 {
    let m = open(a);
    let list = m.inspect_tools();
    if a.json {
        println!("{}", serde_json::to_string_pretty(&list).unwrap_or_default());
    } else {
        for t in list {
            println!(
                "{:<38}  {:<8}  {}  {}",
                t.name,
                t.source,
                t.path.as_deref().unwrap_or("eksik"),
                t.version.as_deref().unwrap_or("")
            );
        }
    }
    0
}
