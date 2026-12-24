//! Video işi ana listede: sahte yt-dlp ile ilerleme, duraklatma, sürdürme, hata ve temizlik.
//! İnternete çıkılmaz; sahte araç yalnızca yazdığı satırlarla gerçeğini taklit eder.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use akis_core::download::Stage;
use akis_core::explain::Code;
use akis_core::manager::video::{AudioOutputFormat, VideoDownloadRequest};
use akis_core::manager::{AddRequest, Event, Manager, ManagerError};
use akis_core::{DownloadId, Record, Status, Store};

const URL: &str = "https://www.youtube.com/watch?v=deneme";

/// `kip` dosyası davranışı seçer; `arg` her çağrının argümanlarını tutar.
const FAKE: &str = r#"#!/bin/sh
here="$(dirname "$0")"
kip="$(cat "$here/kip" 2>/dev/null)"
printf '%s\n' "$@" "---" >> "$here/arg"
probe=0; home=.; temp=.; out=x
while [ $# -gt 0 ]; do
  case "$1" in
    --version) echo 2026.12.12; exit 0;;
    --dump-single-json) probe=1;;
    --paths) case "$2" in home:*) home="${2#home:}";; temp:*) temp="${2#temp:}";; esac; shift;;
    -o) out="$2"; shift;;
    --load-info-json) [ -r "$2" ] && echo okundu >> "$here/bilgi"; [ "$kip" = eskimis ] && { echo "ERROR: HTTP Error 403: Forbidden" >&2; exit 1; }; shift;;
  esac
  shift
done
if [ "$kip" = asili ]; then sleep 60 & echo $! > "$here/cocuk"; wait; fi
if [ "$kip" = yok ]; then echo "WARNING: x" >&2; echo "ERROR: [youtube] deneme: Video unavailable" >&2; exit 1; fi
if [ $probe = 1 ]; then
  echo '{"id":"deneme","title":"Deneme: Video","webpage_url":"https://www.youtube.com/watch?v=deneme","duration":10,"formats":[{"format_id":"sb3","ext":"mhtml","vcodec":"none","acodec":"none","height":27},{"format_id":"137","ext":"mp4","vcodec":"avc1.64","acodec":"none","width":1920,"height":1080,"filesize":600},{"format_id":"140","ext":"m4a","vcodec":"none","acodec":"mp4a.40.2","filesize":400}]}'
  exit 0
fi
uz=mp4; [ "$kip" = mkv ] && uz=mkv
file="$(printf '%s' "$out" | sed "s/%(ext)s/$uz/; s/%%/%/g")"
printf 'AKISPLAN\t1000\tDeneme: Video\n'
[ -f "$temp/parca" ] && echo surdu >> "$here/surdu"
echo yarim > "$temp/parca"
printf 'AKISDL\tdownloading\t300\t600\t1000.5\t137\n'
if [ "$kip" = yavas ]; then sleep 60 & echo $! > "$here/cocuk"; wait; fi
if [ "$kip" = gec ]; then printf 'AKISPP\tstarted\tMerger\n' >&2; sleep 1; fi
printf 'AKISDL\tfinished\t600\t600\tNA\t137\n'
printf 'AKISDL\tfinished\t400\t400\tNA\t140\n'
[ "$kip" = gec ] || printf 'AKISPP\tstarted\tMerger\n' >&2
case "$kip" in birlestir|gec) sleep 2;; esac
printf '%01000d' 7 > "$home/$file"
printf 'AKISFILE\t%s\n' "$home/$file"
"#;

struct Env {
    tmp: PathBuf,
    tools: PathBuf,
    dl: PathBuf,
    m: Arc<Manager>,
}

impl Env {
    fn new(name: &str, ffmpeg: bool) -> Self {
        let tmp = std::env::temp_dir().join(format!("akis-i01-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let dl = tmp.join("dl");
        fs::create_dir_all(&dl).unwrap();
        let store = Store::open(&tmp.join("akis.db")).unwrap();
        let m = Manager::new(Arc::new(store), dl.clone()).unwrap();
        let tools = m.tools_managed_dir();
        fs::create_dir_all(&tools).unwrap();
        script(&tools.join("yt-dlp"), FAKE);
        // Sahte FFmpeg yolu ayardan verilir: bilgisayardaki gerçeği sonucu değiştirmesin.
        let ff = tools.join("ffmpeg");
        if ffmpeg {
            script(&ff, "#!/bin/sh\necho ffmpeg version 9\n");
            script(
                &tools.join("ffprobe"),
                "#!/bin/sh\necho ffprobe version 9\n",
            );
        }
        Self { tmp, tools, dl, m }
    }
    fn mode(&self, k: &str) {
        fs::write(self.tools.join("kip"), k).unwrap();
    }
    fn log(&self, f: &str) -> String {
        fs::read_to_string(self.tools.join(f)).unwrap_or_default()
    }
    fn req(&self) -> VideoDownloadRequest {
        VideoDownloadRequest {
            url: URL.into(),
            dir: Some(self.dl.clone()),
            max_height: Some(1080),
            embed_thumbnail: true,
            ..Default::default()
        }
    }
    async fn wait(&self, id: DownloadId, f: impl Fn(&Record) -> bool) -> Record {
        let until = Instant::now() + Duration::from_secs(15);
        loop {
            let r = self
                .m
                .list()
                .unwrap()
                .into_iter()
                .find(|r| r.id == id)
                .unwrap();
            if f(&r) {
                return r;
            }
            assert!(Instant::now() < until, "beklenen durum gelmedi: {r:?}");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
    fn child_gone(&self) -> bool {
        let pid = self.log("cocuk");
        let pid = pid.trim();
        !pid.is_empty()
            && !std::process::Command::new("/bin/kill")
                .args(["-0", pid])
                .output()
                .unwrap()
                .status
                .success()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.tmp);
    }
}

fn script(at: &Path, body: &str) {
    fs::write(at, body).unwrap();
    fs::set_permissions(at, fs::Permissions::from_mode(0o700)).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn video_is_a_normal_download_from_probe_to_finished_file() {
    let e = Env::new("tam", true);
    let info = e.m.probe_video(URL, None, None, None).await.unwrap();
    assert_eq!(
        info.formats.len(),
        2,
        "önizleme kareleri kalite listesine girmez"
    );
    let r = e.m.add_video(&e.req(), Some(&info.title), None).unwrap();
    let name = r.name.clone().unwrap();
    assert!(
        name.starts_with("Deneme") && name.ends_with(".mp4"),
        "{name}"
    );
    let r = e.wait(r.id, |r| r.status == Status::Done).await;
    let path = r.path.clone().unwrap();
    assert_eq!(path, e.dl.join(&name));
    assert_eq!((r.size, r.downloaded), (Some(1000), 1000));
    assert_eq!(r.sha256.as_deref().map(str::len), Some(64));
    assert_eq!(fs::read_dir(&e.dl).unwrap().count(), 1, "ara dosya kalmadı");
    // Site ikinci kez sorulmadı: çözümlemedeki bilgi kullanıldı.
    assert_eq!(e.log("bilgi"), "okundu\n");
    let args = e.log("arg");
    assert!(
        args.contains("res:1080,fps,vext,proto,vcodec:h264,channels:2,acodec:m4a"),
        "{args}"
    );
    assert!(args.contains("--embed-thumbnail") && args.contains("--ffmpeg-location"));

    // Aynı video yeniden: üstüne yazılmaz, numaralanır.
    let r2 = e.m.add_video(&e.req(), Some(&info.title), None).unwrap();
    assert_ne!(r2.id, r.id);
    let r2 = e.wait(r2.id, |r| r.status == Status::Done).await;
    assert_ne!(r2.path, r.path);
    assert!(path.exists());
}

/// MKV inmiş video yeniden indirilip MP4 gelirse eskisi çöpe gider, yenisi doğru uzantıyı alır.
#[tokio::test(flavor = "multi_thread")]
async fn redownload_in_another_container_keeps_the_right_extension() {
    let e = Env::new("uzanti", true);
    let bin = e.tmp.join("cop");
    fs::create_dir_all(&bin).unwrap();
    let b = bin.clone();
    e.m.set_trash(
        Arc::new(move |p: &Path| fs::rename(p, b.join(p.file_name().unwrap()))),
        Duration::from_millis(10),
    );
    e.mode("mkv");
    let r = e.m.add_video(&e.req(), Some("Deneme"), None).unwrap();
    let r = e.wait(r.id, |r| r.status == Status::Done).await;
    assert_eq!(r.path.as_deref(), Some(e.dl.join("Deneme.mkv").as_path()));
    e.mode("");
    e.m.redownload(r.id).unwrap();
    let r = e
        .wait(r.id, |r| r.status == Status::Done && r.replaces.is_none())
        .await;
    assert_eq!(r.path.as_deref(), Some(e.dl.join("Deneme.mp4").as_path()));
    assert_eq!(r.name.as_deref(), Some("Deneme.mp4"));
    assert!(bin.join("Deneme.mkv").is_file());
    assert_eq!(fs::read_dir(&e.dl).unwrap().count(), 1);
}

/// FFmpeg kurulmuş, FFprobe henüz inmemişken video kapaksız iner; "ffprobe not found" ile düşmez.
#[tokio::test(flavor = "multi_thread")]
async fn video_downloads_without_cover_while_ffprobe_is_missing() {
    let e = Env::new("kapaksiz", true);
    fs::remove_file(e.tools.join("ffprobe")).unwrap();
    let r = e.m.add_video(&e.req(), Some("Deneme"), None).unwrap();
    e.wait(r.id, |r| r.status == Status::Done).await;
    let args = e.log("arg");
    assert!(
        args.contains("--ffmpeg-location") && !args.contains("--embed-thumbnail"),
        "{args}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_stops_the_whole_tool_and_resume_continues_in_place() {
    let e = Env::new("duraklat", true);
    e.mode("yavas");
    let r = e.m.add_video(&e.req(), Some("Uzun"), None).unwrap();
    let work = e.dl.join(format!(".akis-video-{}", r.id));
    e.wait(r.id, |_| !e.log("cocuk").trim().is_empty()).await;
    // Aynı seçimle yeniden eklenirse ikinci kayıt açılmaz.
    let again = e.m.add_video(&e.req(), Some("Uzun"), None).map(|r| r.id);
    assert!(matches!(again, Ok(id) if id == r.id) || matches!(again, Err(ManagerError::Busy)));
    let t = Instant::now();
    assert!(e.m.pause(r.id));
    let p = e.wait(r.id, |r| r.status == Status::Paused).await;
    assert!(t.elapsed() < Duration::from_secs(4));
    assert_eq!(p.error, None);
    assert!(e.child_gone(), "alt süreç de durdu");
    assert!(work.join("parca").exists(), "inen kısım duruyor");
    e.mode("");
    e.m.resume(r.id).unwrap();
    e.wait(r.id, |r| r.status == Status::Done).await;
    assert_eq!(e.log("surdu"), "surdu\n");
    assert!(!work.exists());

    // Yarım kalanı listeden silmek ara klasörü de siler.
    e.mode("yavas");
    let _ = fs::remove_file(e.tools.join("cocuk"));
    let r = e.m.add_video(&e.req(), Some("Silinecek"), None).unwrap();
    let work = e.dl.join(format!(".akis-video-{}", r.id));
    e.wait(r.id, |_| !e.log("cocuk").trim().is_empty()).await;
    e.m.pause(r.id);
    e.wait(r.id, |r| r.status == Status::Paused).await;
    e.m.remove(r.id, true).unwrap();
    assert!(!work.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_name_the_reason_and_do_not_retry_blindly() {
    let e = Env::new("hata", true);
    e.mode("yok");
    let err = e.m.probe_video(URL, None, None, None).await.unwrap_err();
    let ManagerError::Download(d) = &err else {
        panic!("{err}")
    };
    assert_eq!(d.code(), Code::VideoUnavailable);
    assert_eq!(
        e.log("arg").matches("---").count(),
        1,
        "kaldırılmış video bir kez sorulur"
    );
    let r = e.m.add_video(&e.req(), Some("Yok"), None).unwrap();
    let r = e.wait(r.id, |r| r.status == Status::Failed).await;
    assert_eq!(r.error_code, Some(Code::VideoUnavailable));
    assert!(!r.needs_link);

    // Saklanan bilgi eskimişse bir kez siteden taze bilgiyle denenir.
    e.mode("");
    e.m.probe_video(URL, None, None, None).await.unwrap();
    e.mode("eskimis");
    let r = e.m.resume(r.id).unwrap();
    e.wait(r.id, |r| r.status == Status::Done).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_window_stops_a_hanging_probe() {
    let e = Env::new("vazgec", true);
    e.mode("asili");
    let m = e.m.clone();
    let h = tokio::spawn(async move { m.probe_video(URL, None, None, None).await });
    let until = Instant::now() + Duration::from_secs(10);
    while e.log("cocuk").trim().is_empty() && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let t = Instant::now();
    e.m.cancel_probe();
    assert!(h.await.unwrap().is_err());
    assert!(t.elapsed() < Duration::from_secs(4));
    assert!(e.child_gone());
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_add_of_a_video_page_becomes_a_video() {
    let e = Env::new("ekle", true);
    let r =
        e.m.add(AddRequest {
            url: URL.into(),
            dir: Some(e.dl.clone()),
            ..Default::default()
        })
        .unwrap();
    assert!(r.settings.video.is_some());
    let r = e.wait(r.id, |r| r.status == Status::Done).await;
    assert!(r.name.unwrap().ends_with(".mp4"));
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_tools_are_explained() {
    let e = Env::new("aracsiz", true);
    fs::remove_file(e.tools.join("yt-dlp")).unwrap();
    // Bilgisayarda yt-dlp kuruluysa bu sınama anlamsız.
    if e.m
        .inspect_tools()
        .iter()
        .any(|t| t.name == "yt-dlp" && t.path.is_some())
    {
        return;
    }
    let mut q = e.req();
    q.audio_only = Some(AudioOutputFormat::Mp3_320);
    let r = e.m.add_video(&q, Some("Ses"), None).unwrap();
    assert!(r.name.unwrap().ends_with(".mp3"));
    let r = e.wait(r.id, |r| r.status == Status::Failed).await;
    assert_eq!(r.error_code, Some(Code::VideoTool));
}

/// Aktarım bitince yüzde ilerlemez; arayüz "birleştiriliyor" yazabilsin diye adım bildirilir ve
/// adım sürerken son olay o kalır.
#[tokio::test(flavor = "multi_thread")]
async fn joining_is_reported_while_it_runs() {
    let seen = stages("adim", "birlestir").await;
    assert!(seen.contains(&Some(Stage::Merging)), "{seen:?}");
}

/// Adımlar stderr'den, ilerleme stdout'tan okunur: geç okunan son ilerleme satırı birleştirmeyi
/// yeniden "indiriliyor" yapmamalı.
#[tokio::test(flavor = "multi_thread")]
async fn late_progress_line_does_not_undo_joining() {
    let seen = stages("gec", "gec").await;
    let at = seen.iter().position(|s| *s == Some(Stage::Merging));
    let at = at.unwrap_or_else(|| panic!("{seen:?}"));
    assert!(!seen[at..].contains(&Some(Stage::Downloading)), "{seen:?}");
}

/// İndirme boyunca bildirilen adımlar.
async fn stages(name: &str, mode: &str) -> Vec<Option<Stage>> {
    let e = Env::new(name, true);
    e.mode(mode);
    let mut rx = e.m.subscribe();
    let r = e.m.add_video(&e.req(), Some("Adım"), None).unwrap();
    e.wait(r.id, |r| r.status == Status::Done).await;
    let mut seen = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let Event::Progress { detail, .. } = ev {
            seen.push(detail.and_then(|d| d.stage));
        }
    }
    seen
}
