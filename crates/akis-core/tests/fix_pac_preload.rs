//! D01: seçili uzak PAC indirme başlamadan önce proxy'siz yüklenir; yüklenemezse bağlantı kapalı
//! kalır, trafik sessizce doğrudan gitmez.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akis_core::manager::pac::{PAC_FAIL_CLOSED_PROXY, resolve_pac_for_url};
use akis_core::{AddRequest, Event, Manager, NetworkConfig, Proxy, Record, Status, Store};
use akis_lab::{Faults, content, start};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// Her isteğe aynı PAC betiğiyle yanıt veren sunucu; istek sayısını tutar.
async fn pac_server(script: &'static str) -> (String, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            h.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{script}",
                script.len()
            );
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });
    (format!("http://{addr}/proxy.pac"), hits)
}

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-pac-preload-{tag}-{stamp}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn manager(dir: &std::path::Path, pac: &str) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http
        .store(true, std::sync::atomic::Ordering::Relaxed);
    m.set_network(NetworkConfig {
        proxy: Proxy::Pac { url: pac.into() },
        ..Default::default()
    })
    .unwrap();
    m
}

async fn settled(
    rx: &mut tokio::sync::broadcast::Receiver<Event>,
    id: akis_core::DownloadId,
) -> Record {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("indirme zamanında bitmedi")
            .unwrap();
        if let Event::Updated { record } = ev
            && record.id == id
            && matches!(record.status, Status::Done | Status::Failed)
        {
            return record;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_pac_is_loaded_before_download_without_using_itself() {
    let (pac, hits) =
        pac_server("function FindProxyForURL(url, host) { return \"DIRECT\"; }").await;
    let tmp = tmp_dir("ok");
    let m = manager(&tmp, &pac);

    // Yüklenmemiş PAC: bağlantı kapalı (doğrudan değil).
    assert_eq!(
        resolve_pac_for_url(&pac, "http://ornek.com/", "ornek.com").as_deref(),
        Some(PAC_FAIL_CLOSED_PROXY)
    );

    let body = content(200_000);
    let lab = start(body.clone(), Faults::default()).await;
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            dir: Some(tmp.clone()),
            connections: Some(1),
            ..Default::default()
        })
        .unwrap();
    let done = settled(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(std::fs::read(done.path.unwrap()).unwrap(), body);
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "PAC bir kez, proxy'siz indirilmeli"
    );
    assert_eq!(
        resolve_pac_for_url(&pac, "http://ornek.com/", "ornek.com"),
        None
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_pac_blocks_traffic_instead_of_going_direct() {
    // Kapalı bir bağlantı noktası: PAC hiç indirilemez.
    let dead = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };
    let pac = format!("http://{dead}/proxy.pac");
    let tmp = tmp_dir("dead");
    let m = manager(&tmp, &pac);
    let e = m.ensure_pac_loaded().await.unwrap_err();
    assert!(e.contains("PAC"), "{e}");

    let lab = start(content(50_000), Faults::default()).await;
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("b.bin"),
            dir: Some(tmp.clone()),
            connections: Some(1),
            ..Default::default()
        })
        .unwrap();
    let fin = settled(&mut rx, rec.id).await;
    assert_eq!(fin.status, Status::Failed);
    let why = fin.error.clone().unwrap_or_default();
    assert!(
        why.contains("PAC") && why.contains("doğrudan bağlanılmadı"),
        "{why}"
    );
    assert_eq!(fin.error_code.map(|c| c.as_str()), Some("proxy"));
    assert!(
        lab.requests().is_empty(),
        "PAC yokken sunucuya doğrudan gidilmemeli"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test(flavor = "multi_thread")]
async fn pac_test_command_works_while_pac_is_selected() {
    let (pac, _hits) =
        pac_server("function FindProxyForURL(url, host) { return \"PROXY 127.0.0.1:9\"; }").await;
    let tmp = tmp_dir("test");
    let m = manager(&tmp, &pac);
    // Seçili PAC'ın kendisi sınanabilir (indirme PAC'tan geçmez).
    let d = m.test_pac_source(&pac, "https://ornek.com/").await.unwrap();
    assert_eq!(d.len(), 1);
    let seen: Arc<Mutex<Option<String>>> = Arc::default();
    *seen.lock().unwrap() = resolve_pac_for_url(&pac, "https://ornek.com/", "ornek.com");
    assert_eq!(seen.lock().unwrap().as_deref(), Some("http://127.0.0.1:9"));
    let _ = std::fs::remove_dir_all(&tmp);
}
