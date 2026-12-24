//! Önizleme ve sürükleme köprüsü (MDM B05, B07, B08): küçük resim, "diskte mi" bilgisi,
//! indirilirken önizleme ve listeden dışarı sürükleme.
//!
//! Bunlar da yol değil indirme kimliği alır: yalnızca Akış'ın indirdiği dosyalar gösterilir
//! ve sürüklenir.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use akis_core::links::base64_encode;
use akis_core::manager::Preview;
use akis_core::{DownloadId, Record, Status};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager as _, State, WebviewWindow};

use crate::{EVENT, Mgr, err};

/// Küçük resmin uzun kenarı (piksel; panelde 2× yoğunlukta gösterilir).
const THUMB: u32 = 512;
/// Sürüklenirken imleçteki resim (nokta; macOS resmi piksel boyutunda gösterir).
const DRAG_ICON: u32 = 96;
/// Quick Look'un olmadığı yerde resim dosyası olduğu gibi gösterilir; bundan büyüğü gösterilmez.
const RAW_IMAGE_LIMIT: u64 = 8 << 20;

#[derive(Debug, Serialize)]
pub struct FileView {
    /// Bitmiş dosya diskte (taşınmış veya silinmiş olabilir).
    exists: bool,
    /// Son değişiklik (Unix saniye).
    modified: Option<i64>,
    /// `data:` adresi; üretilemezse yok.
    thumbnail: Option<String>,
}

fn done_file(r: &Record) -> Option<PathBuf> {
    r.path
        .clone()
        .filter(|p| r.status == Status::Done && p.exists())
}

/// Galeri klasörünün yüzü: ada göre ilk resim.
fn face(path: PathBuf) -> PathBuf {
    if !path.is_dir() {
        return path;
    }
    let is_image = |p: &PathBuf| {
        p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["jpg", "jpeg", "png", "webp", "gif", "avif", "heic"]
                .contains(&e.to_ascii_lowercase().as_str())
        })
    };
    std::fs::read_dir(&path)
        .ok()
        .and_then(|d| d.flatten().map(|e| e.path()).filter(is_image).min())
        .unwrap_or(path)
}

fn cache_dir(app: &AppHandle) -> Option<PathBuf> {
    crate::portable::cache()
        .or_else(|| app.path().app_cache_dir().ok())
        .map(|d| d.join("kucuk-resim"))
}

/// Önbellek anahtarı: yol, boyut ve değişiklik zamanı. Dosya değişince yeni resim üretilir.
fn cache_key(path: &Path, meta: &std::fs::Metadata) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Quick Look bozuk dosyada takılabilir; bundan uzun sürerse vazgeçilir.
#[cfg(target_os = "macos")]
const QL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

#[cfg(target_os = "macos")]
fn wait_or_kill(mut child: std::process::Child, limit: std::time::Duration) -> Option<bool> {
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().ok()? {
            return Some(status.success());
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Some(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Quick Look ile küçük resim (her tür: video, PDF, belge, resim).
#[cfg(target_os = "macos")]
fn render(path: &Path, cache: &Path, key: &str, size: u32) -> Option<Vec<u8>> {
    let out = cache.join(format!("{key}-{size}.png"));
    if let Ok(b) = std::fs::read(&out) {
        return Some(b);
    }
    // Üretilemeyen (ör. bozuk) dosya her seçilişte yeniden denenmez.
    let none = cache.join(format!("{key}-{size}.none"));
    if none.exists() {
        return None;
    }
    // Aynı dosya için eşzamanlı istekler birbirinin klasörünü silmesin.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let work = cache.join(format!("{key}-{size}.{n}.tmp"));
    std::fs::create_dir_all(&work).ok()?;
    let ok = std::process::Command::new("qlmanage")
        .arg("-t")
        .args(["-s", &size.to_string()])
        .arg("-o")
        .arg(&work)
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
        .and_then(|child| wait_or_kill(child, QL_TIMEOUT))
        .unwrap_or(false);
    // qlmanage çıktıyı "<dosya adı>.png" olarak yazar.
    let made = std::fs::read_dir(&work)
        .ok()
        .and_then(|mut d| d.next())
        .and_then(|e| e.ok())
        .map(|e| e.path());
    let result = match made {
        Some(p) if ok => std::fs::rename(&p, &out)
            .ok()
            .and_then(|_| std::fs::read(&out).ok()),
        _ => None,
    };
    let _ = std::fs::remove_dir_all(&work);
    if result.is_none() {
        let _ = std::fs::write(&none, b"");
    }
    result
}

/// Quick Look'un olmadığı yerde küçük resim üretilmez; resimler olduğu gibi gösterilir.
#[cfg(not(target_os = "macos"))]
fn render(_path: &Path, _cache: &Path, _key: &str, _size: u32) -> Option<Vec<u8>> {
    None
}

/// Resim dosyasının kendisi (Quick Look yoksa veya üretemediyse).
fn raw_image(path: &Path, meta: &std::fs::Metadata) -> Option<(Vec<u8>, &'static str)> {
    let mime = image_mime(path)?;
    if meta.len() > RAW_IMAGE_LIMIT {
        return None;
    }
    Some((std::fs::read(path).ok()?, mime))
}

fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        _ => return None,
    })
}

fn thumbnail_bytes(app: &AppHandle, path: &Path) -> Option<(Vec<u8>, &'static str)> {
    let meta = std::fs::metadata(path).ok()?;
    let rendered = cache_dir(app).and_then(|cache| {
        std::fs::create_dir_all(&cache).ok()?;
        let key = cache_key(path, &meta);
        let big = render(path, &cache, &key, THUMB)?;
        // Sürükleme sırasında hemen hazır olsun diye küçüğü de şimdi.
        let _ = render(path, &cache, &key, DRAG_ICON);
        Some(big)
    });
    match rendered {
        Some(png) => Some((png, "image/png")),
        None => raw_image(path, &meta),
    }
}

#[tauri::command]
pub async fn file_view(
    app: AppHandle,
    m: State<'_, Mgr>,
    id: DownloadId,
) -> Result<FileView, String> {
    let r = m.store().get(id).map_err(err)?;
    // Liste "diskte yok" bilgisini açılışta hesaplar; dosya o arada taşınmış ya da geri
    // konmuş olabilir.
    if r.status == Status::Done {
        m.recheck(id);
    }
    let Some(path) = done_file(&r) else {
        return Ok(FileView {
            exists: false,
            modified: None,
            thumbnail: None,
        });
    };
    tauri::async_runtime::spawn_blocking(move || {
        let modified = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        let thumbnail = thumbnail_bytes(&app, &face(path))
            .map(|(b, mime)| format!("data:{mime};base64,{}", base64_encode(&b)));
        FileView {
            exists: true,
            modified,
            thumbnail,
        }
    })
    .await
    .map_err(err)
}

/// Bitmişse dosyayı, değilse kesintisiz başının kopyasını varsayılan uygulamayla açar.
#[tauri::command]
pub async fn preview_download(m: State<'_, Mgr>, id: DownloadId) -> Result<Preview, String> {
    let m = m.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let p = m.preview(id).map_err(err)?;
        crate::open_path(&p.path, crate::lang::is_en_pref(m.preferences().language))?;
        Ok(p)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn set_sequential(m: State<'_, Mgr>, id: DownloadId, on: bool) -> Result<Record, String> {
    m.set_sequential(id, on).map_err(err)
}

/// Seçili bitmiş dosyaları başka uygulamaya (Finder, Gezgin, masaüstü, e-posta) sürükler.
/// Fare basılıyken çağrılmalıdır; sürükleme sistem tarafından sürdürülür.
#[tauri::command]
pub async fn drag_out(
    app: AppHandle,
    window: WebviewWindow,
    m: State<'_, Mgr>,
    ids: Vec<DownloadId>,
) -> Result<usize, String> {
    let paths: Vec<PathBuf> = ids
        .iter()
        .filter_map(|id| m.store().get(*id).ok())
        .filter_map(|r| done_file(&r))
        .collect();
    if paths.is_empty() {
        return Err("Sürüklenecek dosya diskte yok.".into());
    }
    // Tek dosyada önbellekteki küçük resim, değilse uygulama simgesi.
    let icon = (paths.len() == 1)
        .then(|| {
            let meta = std::fs::metadata(&paths[0]).ok()?;
            let file =
                cache_dir(&app)?.join(format!("{}-{DRAG_ICON}.png", cache_key(&paths[0], &meta)));
            std::fs::read(file).ok()
        })
        .flatten()
        .unwrap_or_else(|| include_bytes!("../icons/64x64.png").to_vec());
    let n = paths.len();
    let handle = app.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let done = handle.clone();
        let r = drag::start_drag(
            #[cfg(target_os = "linux")]
            &match window.gtk_window() {
                Ok(w) => w,
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
            },
            #[cfg(not(target_os = "linux"))]
            &window,
            drag::DragItem::Files(paths),
            drag::Image::Raw(icon),
            move |result, _| {
                let dropped = matches!(result, drag::DragResult::Dropped);
                let _ = done.emit(
                    EVENT,
                    serde_json::json!({ "kind": "dragout", "dropped": dropped }),
                );
            },
            drag::Options::default(),
        );
        let _ = tx.send(r.map_err(|e| e.to_string()));
    })
    .map_err(err)?;
    rx.await.map_err(err)??;
    Ok(n)
}

/// Pencereye bırakılan sürüklemenin konumu macOS'ta başlık çubuğunu da sayar (wry); arayüz bu
/// kadarını düşer. Başka sistemlerde 0.
#[tauri::command]
pub async fn title_bar_height(app: AppHandle, window: WebviewWindow) -> Result<f64, String> {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let h = window.ns_window().ok().map(|w| {
                use objc2::msg_send;
                use objc2::runtime::AnyObject;
                use objc2_foundation::NSRect;
                // SAFETY: Tauri'nin verdiği NSWindow ana iş parçacığında kullanılıyor.
                unsafe {
                    let w = &*(w as *const AnyObject);
                    let frame: NSRect = msg_send![w, frame];
                    let layout: NSRect = msg_send![w, contentLayoutRect];
                    frame.size.height - layout.size.height
                }
            });
            let _ = tx.send(h.unwrap_or(0.0));
        })
        .map_err(err)?;
        rx.await.map_err(err)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, window);
        Ok(0.0)
    }
}
