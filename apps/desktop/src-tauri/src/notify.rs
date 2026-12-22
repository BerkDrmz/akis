//! Masaüstü bildirimleri.
//!
//! - macOS: `UNUserNotificationCenter` (yeni özellik 5). İndirme bitince "Aç" ve "Klasörde göster",
//!   başarısız olunca "Yeniden dene" düğmeleri; bildirime tıklayınca Akış öne gelir. İzin ilk
//!   açılışta sistem penceresiyle istenir; kullanıcı Sistem Ayarları > Bildirimler'den değiştirir.
//!   Paket kimliği olmayan çalıştırmada (ör. `cargo run`) eklentiye düşer.
//! - Windows ve Linux: `tauri-plugin-notification`.

use std::path::PathBuf;

use akis_core::DownloadId;
use serde::Serialize;
use tauri::AppHandle;

/// Bildirimin türü; eylem düğmelerini belirler.
#[derive(Debug, Clone)]
pub enum Kind {
    Done { id: DownloadId },
    Failed { id: DownloadId },
    Queue,
}

/// Bildirim izni (Genel penceresinde gösterilir).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    Granted,
    Denied,
    /// Henüz sorulmadı.
    Unknown,
    /// macOS izin istemeyi geri çevirdi ama kullanıcı reddetmiş de değil: paket büyük
    /// olasılıkla geliştirici sertifikasıyla imzalı değil (ad-hoc).
    Unsigned,
    /// Sistem izin sormuyor (Windows, Linux, paketsiz macOS).
    Always,
}

/// Bildirim eylemi: kimlikteki indirme için.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Show,
    Open(DownloadId),
    Reveal(DownloadId),
    Retry(DownloadId),
}

/// İstek kimliği: `akis:<tür>:<indirme>:<sıra>`; eylem yanıtında indirme buradan okunur.
fn request_id(kind: &Kind, n: u64) -> String {
    match kind {
        Kind::Done { id } => format!("akis:done:{id}:{n}"),
        Kind::Failed { id } => format!("akis:failed:{id}:{n}"),
        Kind::Queue => format!("akis:queue:0:{n}"),
    }
}

/// Yanıttaki eylem ve istek kimliğinden yapılacak iş.
pub fn parse_action(action: &str, request: &str) -> Action {
    let id = request
        .split(':')
        .nth(2)
        .and_then(|s| s.parse::<DownloadId>().ok())
        .filter(|&id| id > 0);
    match (action, id) {
        ("open", Some(id)) => Action::Open(id),
        ("reveal", Some(id)) => Action::Reveal(id),
        ("retry", Some(id)) => Action::Retry(id),
        _ => Action::Show,
    }
}

/// Eylemi uygular (bildirim düğmesine basılınca).
fn perform(app: &AppHandle, action: Action) {
    use tauri::Manager as _;
    let m = app.state::<crate::Mgr>().inner().clone();
    let path = |id| -> Option<PathBuf> { m.store().get(id).ok()?.path };
    match action {
        Action::Show => crate::shell::show_main(app),
        Action::Open(id) => match path(id) {
            Some(p) if p.exists() => {
                let _ = akis_core::power::open_path(&p);
            }
            _ => crate::shell::show_main(app),
        },
        Action::Reveal(id) => match path(id) {
            Some(p) if p.exists() => {
                let _ = crate::reveal(&p);
            }
            _ => crate::shell::show_main(app),
        },
        Action::Retry(id) => {
            let m = m.clone();
            tauri::async_runtime::spawn(async move {
                let _ = m.resume(id);
            });
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, ProtocolObject};
    use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
    use objc2_foundation::{
        NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSSet, NSString,
    };
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent,
        UNNotification, UNNotificationAction, UNNotificationActionOptions, UNNotificationCategory,
        UNNotificationCategoryOptions, UNNotificationPresentationOptions, UNNotificationRequest,
        UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
        UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };
    use tauri::AppHandle;

    use super::{Kind, Permission, parse_action, perform, request_id};

    pub struct Ivars {
        app: AppHandle,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "AkisNotificationDelegate"]
        #[ivars = Ivars]
        pub struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                // Akış öndeyken bildirim zaten gönderilmez; gönderildiyse afiş olarak gösterilsin.
                completion.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                completion: &block2::DynBlock<dyn Fn()>,
            ) {
                let action = response.actionIdentifier().to_string();
                let request = response.notification().request().identifier().to_string();
                perform(&self.ivars().app, parse_action(&action, &request));
                completion.call(());
            }
        }
    );

    impl Delegate {
        fn new(app: AppHandle) -> Retained<Self> {
            let this = Self::alloc().set_ivars(Ivars { app });
            unsafe { msg_send![super(this), init] }
        }
    }

    static READY: OnceLock<bool> = OnceLock::new();
    /// İzin isteği UNErrorCodeNotificationsNotAllowed (1) ile döndü.
    static NOT_ALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static SEQ: AtomicU64 = AtomicU64::new(0);

    /// Paket kimliği var mı (yoksa `currentNotificationCenter` istisna fırlatır).
    pub fn available() -> bool {
        *READY.get_or_init(|| NSBundle::mainBundle().bundleIdentifier().is_some())
    }

    fn action(id: &str, title: &str) -> Retained<UNNotificationAction> {
        UNNotificationAction::actionWithIdentifier_title_options(
            &NSString::from_str(id),
            &NSString::from_str(title),
            UNNotificationActionOptions::empty(),
        )
    }

    fn category(
        id: &str,
        actions: &[Retained<UNNotificationAction>],
    ) -> Retained<UNNotificationCategory> {
        let refs: Vec<&UNNotificationAction> = actions.iter().map(|a| &**a).collect();
        UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
            &NSString::from_str(id),
            &NSArray::from_slice(&refs),
            &NSArray::new(),
            UNNotificationCategoryOptions::empty(),
        )
    }

    pub fn set_categories(en: bool) {
        if !available() {
            return;
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let done = category(
            "akis.done",
            &[
                action("open", if en { "Open" } else { "Aç" }),
                action(
                    "reveal",
                    if en {
                        "Show in Finder"
                    } else {
                        "Klasörde göster"
                    },
                ),
            ],
        );
        let failed = category(
            "akis.failed",
            &[action(
                "retry",
                if en { "Try again" } else { "Yeniden dene" },
            )],
        );
        center.setNotificationCategories(&NSSet::from_slice(&[&*done, &*failed]));
    }

    /// Temsilci, eylem kategorileri; `ask` ise izin ister (ilk kez sistem penceresi açılır).
    pub fn init(app: &AppHandle, ask: bool, en: bool) {
        if !available() {
            return;
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let delegate = Delegate::new(app.clone());
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // Merkez temsilciyi zayıf tutar; uygulama boyunca yaşasın.
        std::mem::forget(delegate);
        set_categories(en);
        if ask {
            let block = RcBlock::new(|granted: Bool, err: *mut NSError| {
                if let Some(e) = unsafe { err.as_ref() } {
                    if e.code() == 1 {
                        NOT_ALLOWED.store(true, Ordering::Relaxed);
                    }
                    log::warn!(
                        target: "akis",
                        "bildirim izni alınamadı ({}): {}",
                        e.code(),
                        e.localizedDescription()
                    );
                } else if !granted.as_bool() {
                    log::warn!(target: "akis", "bildirim izni verilmedi");
                }
            });
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &block,
            );
        }
    }

    pub fn show(title: &str, body: &str, kind: &Kind) {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        let (cat, thread) = match kind {
            Kind::Done { .. } => ("akis.done", "downloads"),
            Kind::Failed { .. } => ("akis.failed", "downloads"),
            Kind::Queue => ("", "queues"),
        };
        if !cat.is_empty() {
            content.setCategoryIdentifier(&NSString::from_str(cat));
        }
        content.setThreadIdentifier(&NSString::from_str(thread));
        if matches!(kind, Kind::Failed { .. }) {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        let id = request_id(kind, SEQ.fetch_add(1, Ordering::Relaxed));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&id),
            &content,
            None,
        );
        let done = RcBlock::new(|err: *mut NSError| {
            if let Some(e) = unsafe { err.as_ref() } {
                log::warn!(target: "akis", "bildirim gönderilemedi: {}", e.localizedDescription());
            }
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, Some(&done));
    }

    /// macOS'un bildirdiği durum esastır: izin kapalıyken izin isteği de
    /// UNErrorCodeNotificationsNotAllowed (1) ile döner, bu yüzden hata tek başına
    /// "imzasız" demek değildir. Kullanıcı izni sonradan açarsa durum da güncellenir.
    pub(super) fn permission_from(status: UNAuthorizationStatus, not_allowed: bool) -> Permission {
        match status {
            UNAuthorizationStatus::Authorized | UNAuthorizationStatus::Provisional => {
                Permission::Granted
            }
            UNAuthorizationStatus::Denied => Permission::Denied,
            _ if not_allowed => Permission::Unsigned,
            _ => Permission::Unknown,
        }
    }

    /// İzin durumu; yanıt kanaldan gelir (blok `await` boyunca tutulmasın).
    pub fn permission() -> tokio::sync::oneshot::Receiver<Permission> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let tx = std::sync::Mutex::new(Some(tx));
        let block = RcBlock::new(move |s: std::ptr::NonNull<UNNotificationSettings>| {
            let status = unsafe { s.as_ref() }.authorizationStatus();
            let p = permission_from(status, NOT_ALLOWED.load(Ordering::Relaxed));
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(p);
            }
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .getNotificationSettingsWithCompletionHandler(&block);
        rx
    }
}

/// Uygulama açılırken bir kez. `ask`: bildirim tercihlerinden biri açıksa izin istenir.
pub fn init(app: &AppHandle, ask: bool, en: bool) {
    #[cfg(target_os = "macos")]
    mac::init(app, ask, en);
    #[cfg(not(target_os = "macos"))]
    let _ = (app, ask, en);
}

/// Bildirim düğmelerinin dilini günceller (macOS).
pub fn set_language(en: bool) {
    #[cfg(target_os = "macos")]
    mac::set_categories(en);
    #[cfg(not(target_os = "macos"))]
    let _ = en;
}

pub fn show(app: &AppHandle, title: &str, body: &str, kind: Kind) {
    #[cfg(target_os = "macos")]
    if mac::available() {
        mac::show(title, body, &kind);
        return;
    }
    let _ = kind;
    use tauri_plugin_notification::NotificationExt;
    let _ = app.notification().builder().title(title).body(body).show();
}

#[tauri::command]
pub async fn notification_permission() -> Permission {
    #[cfg(target_os = "macos")]
    if mac::available() {
        let rx = mac::permission();
        return rx.await.unwrap_or(Permission::Unknown);
    }
    Permission::Always
}

/// Sistem Ayarları > Bildirimler (macOS); izin reddedildiyse kullanıcı oradan açar.
#[tauri::command]
pub fn open_notification_settings() {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.Notifications-Settings.extension")
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// İzin kapalıyken istek "izin verilmiyor" hatasıyla döner; bu "imzasız" sayılmamalı.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_refused_permission_is_not_reported_as_unsigned() {
        use objc2_user_notifications::UNAuthorizationStatus as S;
        assert_eq!(mac::permission_from(S::Denied, true), Permission::Denied);
        assert_eq!(
            mac::permission_from(S::Authorized, true),
            Permission::Granted
        );
        assert_eq!(
            mac::permission_from(S::NotDetermined, true),
            Permission::Unsigned
        );
        assert_eq!(
            mac::permission_from(S::NotDetermined, false),
            Permission::Unknown
        );
    }

    #[test]
    fn actions_round_trip_through_the_request_id() {
        let done = request_id(&Kind::Done { id: 42 }, 7);
        assert_eq!(parse_action("open", &done), Action::Open(42));
        assert_eq!(parse_action("reveal", &done), Action::Reveal(42));
        let failed = request_id(&Kind::Failed { id: 9 }, 1);
        assert_eq!(parse_action("retry", &failed), Action::Retry(9));
        // Bildirimin kendisine tıklamak veya bilinmeyen eylem: Akış'ı göster.
        assert_eq!(
            parse_action("com.apple.UNNotificationDefaultActionIdentifier", &done),
            Action::Show
        );
        assert_eq!(
            parse_action("open", &request_id(&Kind::Queue, 1)),
            Action::Show
        );
    }
}
