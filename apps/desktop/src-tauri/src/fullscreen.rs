//! Tam ekran uygulama, oyun ya da sunum sürerken açılır pencereleri erteleme (O08).
//!
//! Akış'ın kendiliğinden açtığı pencereler ("İndirme tamamlandı", kuyruk bitince geri sayım)
//! kullanıcı başka bir uygulamada tam ekrandayken açılmaz; tam ekran bitince açılır.
//!
//! - macOS: öndeki uygulamanın (Akış değilse) bir penceresi bir ekranı tümden kaplıyor mu
//!   (`CGWindowListCopyWindowInfo`; ad okunmaz, ekran kaydı izni gerekmez). Tam ekran pencere
//!   ekranı çentiğin altından en alta dek kaplar; büyütülmüş pencere menü çubuğunun ve Dock'un
//!   (gizlense de kenarda bıraktığı payın) içinde kalır.
//! - Windows: kabuğun "kullanıcıyı rahatsız etme" durumu (`SHQueryUserNotificationState`): tam
//!   ekran Direct3D uygulaması, sunum kipi ya da tam ekran meşgul uygulama.
//! - Linux: ortak bir ölçüt yok; ertelenmez.

use std::time::Duration;

use tauri::AppHandle;

/// Ertelenen iş tam ekran bitince bu aralıkla yeniden denenir.
pub const POLL: Duration = Duration::from_secs(3);

/// Kullanıcı şu an başka bir uygulamada tam ekranda (ya da sunumda) mı.
pub async fn busy(app: &AppHandle) -> bool {
    imp::busy(app).await
}

/// Tam ekran bitince (en çok `limit` bekleyip) `then`'i ayrı bir iş parçacığında çalıştırır.
/// Pencereler eşzamansız görevin içinden değil, buradan (olay iş parçacığı gibi) kurulur.
pub fn after_free(
    app: &AppHandle,
    limit: Duration,
    what: &'static str,
    then: impl FnOnce(&AppHandle) + Send + 'static,
) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("akis-tam-ekran".into())
        .spawn(move || {
            tauri::async_runtime::block_on(wait_until_free(&app, limit, what));
            then(&app);
        });
    if let Err(e) = spawned {
        log::warn!(target: "akis", "tam ekran bekleyicisi başlatılamadı: {e}");
    }
}

/// Tam ekran bitene kadar bekler (en çok `limit`; ardından yine de devam edilir).
async fn wait_until_free(app: &AppHandle, limit: Duration, what: &str) {
    let start = std::time::Instant::now();
    if !busy(app).await {
        return;
    }
    log::info!(target: "akis", "tam ekran sürüyor: {what} ertelendi");
    while start.elapsed() < limit {
        tokio::time::sleep(POLL).await;
        if !busy(app).await {
            break;
        }
    }
    log::info!(target: "akis", "{what} {} sn sonra açılıyor", start.elapsed().as_secs());
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{NSScreen, NSWorkspace};
    use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSRect, NSString};
    use tauri::AppHandle;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(
            option: u32,
            relative_to: u32,
        ) -> *mut NSArray<NSDictionary<NSString, AnyObject>>;
        fn CGRectMakeWithDictionaryRepresentation(
            dict: *const AnyObject,
            rect: *mut NSRect,
        ) -> bool;
    }
    /// `kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements`
    const ON_SCREEN: u32 = 1 | 1 << 4;
    /// Ekranı kaplayan kalkan pencereleri (ekranı ele geçiren oyunlar) bu katmandan başlar.
    const SHIELDING: i64 = 2_147_483_628;

    pub async fn busy(app: &AppHandle) -> bool {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let sent = app.run_on_main_thread(move || {
            let _ = tx.send(MainThreadMarker::new().is_some_and(check));
        });
        sent.is_ok() && rx.await.unwrap_or(false)
    }

    fn number(d: &NSDictionary<NSString, AnyObject>, key: &str) -> Option<i64> {
        let v = d.objectForKey(&NSString::from_str(key))?;
        Some(v.downcast::<NSNumber>().ok()?.as_i64())
    }

    fn check(mtm: MainThreadMarker) -> bool {
        let Some(front) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
            return false;
        };
        let pid = i64::from(front.processIdentifier());
        if pid == i64::from(std::process::id()) {
            return false;
        }
        // Ekranlar, pencere listesinin düzleminde (sol üst köşe başlangıç, y aşağı).
        let screens = NSScreen::screens(mtm);
        let Some(primary) = screens.firstObject() else {
            return false;
        };
        let top = primary.frame().size.height;
        let screens: Vec<super::Rect> = screens
            .iter()
            .map(|s| {
                let f = s.frame();
                super::Rect {
                    x: f.origin.x,
                    y: top - f.origin.y - f.size.height,
                    w: f.size.width,
                    h: f.size.height,
                    inset: s.safeAreaInsets().top,
                }
            })
            .collect();
        // SAFETY: "Copy" kuralı: dönen dizi bizim; CFArray ile NSArray köprülüdür.
        let Some(list) = (unsafe { Retained::from_raw(CGWindowListCopyWindowInfo(ON_SCREEN, 0)) })
        else {
            return false;
        };
        list.iter().any(|w| {
            if number(&w, "kCGWindowOwnerPID") != Some(pid) {
                return false;
            }
            let layer = number(&w, "kCGWindowLayer").unwrap_or(-1);
            if layer != 0 && layer < SHIELDING {
                return false;
            }
            let Some(b) = w.objectForKey(&NSString::from_str("kCGWindowBounds")) else {
                return false;
            };
            let mut r = NSRect::ZERO;
            // SAFETY: `b`, pencere listesinin verdiği sınır sözlüğü; `r` yazılabilir.
            if !unsafe { CGRectMakeWithDictionaryRepresentation(&*b, &mut r) } {
                return false;
            }
            let win = (r.origin.x, r.origin.y, r.size.width, r.size.height);
            screens.iter().any(|s| super::covers(win, s))
        })
    }
}

/// Pencere listesinin düzleminde bir ekran; `inset`: üstteki güvenli alan payı (çentik).
#[cfg(target_os = "macos")]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    inset: f64,
}

/// Pencere (x, y, genişlik, yükseklik) ekranı tümden kaplıyor mu: yan yana tam genişlik, üstte
/// en çok güvenli alan payı kadar boşluk, altta hiç boşluk yok.
#[cfg(target_os = "macos")]
fn covers(win: (f64, f64, f64, f64), s: &Rect) -> bool {
    const SLACK: f64 = 1.0;
    let (x, y, w, h) = win;
    (x - s.x).abs() <= SLACK
        && (w - s.w).abs() <= SLACK
        && y >= s.y - SLACK
        && y <= s.y + s.inset + SLACK
        && y + h >= s.y + s.h - SLACK
}

#[cfg(windows)]
mod imp {
    use tauri::AppHandle;
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };

    pub async fn busy(_app: &AppHandle) -> bool {
        let mut state = 0;
        // SAFETY: işlev yalnızca verilen tamsayıya yazar.
        let hr = unsafe { SHQueryUserNotificationState(&mut state) };
        hr >= 0
            && matches!(
                state,
                QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
            )
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use tauri::AppHandle;

    pub async fn busy(_app: &AppHandle) -> bool {
        false
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn full_screen_window_covers_the_display() {
        // 1710×1107 ekran, 34 noktalık çentik payı (ölçülen değerler).
        let s = Rect {
            x: 0.0,
            y: 0.0,
            w: 1710.0,
            h: 1107.0,
            inset: 34.0,
        };
        // Tam ekran: çentiğin altından en alta.
        assert!(covers((0.0, 34.0, 1710.0, 1073.0), &s));
        // Çentiksiz ekranda tam ekran: tümü.
        assert!(covers((0.0, 0.0, 1710.0, 1107.0), &s));
        // Büyütülmüş pencere Dock'un üstünde kalır; gizli Dock da 4 nokta pay bırakır.
        assert!(!covers((0.0, 34.0, 1710.0, 997.0), &s));
        assert!(!covers((0.0, 34.0, 1710.0, 1069.0), &s));
        // Daha dar pencere ya da başka ekrandaki pencere.
        assert!(!covers((0.0, 34.0, 1200.0, 1073.0), &s));
        let right = Rect {
            x: 1710.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
            inset: 0.0,
        };
        assert!(covers((1710.0, 0.0, 1920.0, 1080.0), &right));
        assert!(!covers((0.0, 34.0, 1710.0, 1073.0), &right));
    }
}
