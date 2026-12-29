//! Tarayıcıda dosya bağlantısına tıklandığı anda başlayan, onay bekleyen indirme.
//!
//! Tarayıcı adresi denetleyip yanıtı görmeden indirmeyi uzantıya bildirmez. Akış o arada inmeye
//! başlar ama dosya asıl adını ancak onay ([`Manager::release`]) gelince alır. Tarayıcı indirmeyi
//! engellerse, sayfa açarsa ya da onay [`HOLD_LIMIT`] içinde gelmezse kayıt ve yarım dosya
//! kendiliğinden silinir. Onay beklerken Akış kapanırsa sonraki açılışta da silinir.

use super::*;
use std::sync::atomic::AtomicU8;

const KEY: &str = "held:";
/// Onay bu sürede gelmezse indirme atılır.
pub const HOLD_LIMIT: Duration = Duration::from_secs(25);

const WAITING: u8 = 0;
const RELEASED: u8 = 1;
const DROPPED: u8 = 2;

/// Yayımlamanın önündeki kapı.
#[derive(Debug, Default)]
pub struct Hold {
    state: AtomicU8,
    /// Tarayıcının seçtiği ad (`Content-Disposition` ve sayfanın `download` özniteliğinden).
    name: Mutex<Option<String>>,
    turn: tokio::sync::Notify,
}

impl Hold {
    fn settle(&self, to: u8) -> bool {
        let first = self
            .state
            .compare_exchange(WAITING, to, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        self.turn.notify_waiters();
        first
    }

    /// Onaya kadar bekler. Onaylandıysa tarayıcının seçtiği adla döner; indirme durdurulduysa ya da
    /// atıldıysa `None`.
    pub(crate) async fn approved(&self, cancel: &AtomicBool) -> Option<Option<String>> {
        loop {
            let turn = self.turn.notified();
            match self.state.load(Ordering::SeqCst) {
                RELEASED => return Some(self.name.lock().unwrap().clone()),
                DROPPED => return None,
                _ if cancel.load(Ordering::SeqCst) => return None,
                _ => {}
            }
            // `cancel` haber vermez; ayrıca bakılır.
            let _ = tokio::time::timeout(Duration::from_millis(50), turn).await;
        }
    }
}

impl Manager {
    /// Başlatmadan önce çağrılır. İşaret kalıcıdır: onaysız dosya yeniden açılışta da yayımlanmaz.
    pub(super) fn hold(self: &Arc<Self>, id: DownloadId) -> Result<(), StoreError> {
        self.store.set_setting(&format!("{KEY}{id}"), &id)?;
        self.held.lock().unwrap().insert(id, Arc::default());
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(HOLD_LIMIT).await;
            me.drop_held(id).await;
        });
        Ok(())
    }

    /// Onay bekliyor mu?
    pub fn is_held(&self, id: DownloadId) -> bool {
        self.held.lock().unwrap().contains_key(&id)
    }

    /// Tarayıcı indirmeyi onayladı: dosya bitince (bittiyse hemen) yayımlanır. Kayıt artık onay
    /// beklemiyorsa `false`.
    pub fn release(&self, id: DownloadId, name: Option<&str>) -> bool {
        let Some(h) = self.held.lock().unwrap().remove(&id) else {
            return false;
        };
        *h.name.lock().unwrap() = name.and_then(crate::name::sanitize);
        let ok = h.settle(RELEASED);
        let _ = self.store.remove_setting(&format!("{KEY}{id}"));
        ok
    }

    /// Onaysız kalan indirmeyi yarım dosyasıyla siler. Onaylanmış olana dokunmaz.
    pub async fn drop_held(self: &Arc<Self>, id: DownloadId) -> bool {
        let Some(h) = self.held.lock().unwrap().remove(&id) else {
            return false;
        };
        h.settle(DROPPED);
        self.pause(id);
        let until = Instant::now() + Duration::from_secs(10);
        while self.is_active(id) && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Silinemediyse işaret kalır; sonraki açılışta silinir.
        if self.remove(id, true).is_ok() {
            let _ = self.store.remove_setting(&format!("{KEY}{id}"));
        }
        true
    }

    /// Açılışta: önceki oturumdan onaysız kalanlar.
    pub(super) fn drop_unapproved(&self) {
        let ids: Vec<DownloadId> = self.store.settings_with_prefix(KEY).unwrap_or_default();
        for id in ids {
            let done = self.store.get(id).is_ok_and(|r| r.status == Status::Done);
            if done || self.remove(id, true).is_ok() || self.store.get(id).is_err() {
                let _ = self.store.remove_setting(&format!("{KEY}{id}"));
            }
        }
    }
}
