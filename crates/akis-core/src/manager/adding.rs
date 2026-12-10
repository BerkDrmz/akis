//! Ekleme penceresinin motor tarafı: bağlantı bilgisi (A04), son adresler ve klasörler (A01, A04),
//! hedef klasör denetimi (boş alan, uzun yol), site girişleri (A01, A11) ve pano süzgeci (A08).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{AddRequest, DuplicatePolicy, Manager, ManagerError};
use crate::categories;
use crate::download::{self, DownloadError, LinkInfo};
use crate::ef2::{self, ListEntry};
use crate::links::{self, Unsupported};
use crate::rules::DownloadSettings;
use crate::secrets::{self, SecretStore};
use crate::state::{DownloadId, QueueId, Record};
use crate::storage;

pub const RECENT_KEY: &str = "recent";
pub const LOGINS_KEY: &str = "logins";
/// Son adres ve klasör listelerinin boyu.
pub const RECENT_MAX: usize = 20;
/// Boş alan hesabında bırakılan pay.
pub const FREE_MARGIN: u64 = 128 * 1024 * 1024;

/// Son kullanılan adresler ve klasörler (en yenisi başta).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    pub urls: Vec<String>,
    pub dirs: Vec<PathBuf>,
}

/// Girişi kayıtlı site; parola anahtar deposunda.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Login {
    /// `https://ornek.com[:port]`
    pub origin: String,
    pub user: String,
}

/// Seçilen klasör ve ad için denetim.
#[derive(Debug, Clone, Serialize)]
pub struct TargetCheck {
    pub dir_exists: bool,
    /// Aynı adda dosya var (indirme numaralı adla kaydedilir).
    pub exists: bool,
    /// Var olan en yakın klasörün diskindeki boş alan.
    pub free: Option<u64>,
    /// Boyut biliniyorsa ve boş alan (pay dahil) yetmiyorsa false.
    pub enough: bool,
    /// Yol veya ad çok uzun.
    pub problem: Option<String>,
}

/// Dosya bilgisi penceresinin ihtiyaç duyduğu her şey.
#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    pub info: LinkInfo,
    /// Önerilen kategori kimliği.
    pub category: Option<String>,
    /// Önerilen klasör (kategori klasörü ya da varsayılan).
    pub dir: PathBuf,
    pub target: TargetCheck,
    /// Bu site için kayıtlı kullanıcı adı.
    pub login: Option<String>,
    /// Aynı adres listede varsa o kayıt.
    pub duplicate: Option<Box<Record>>,
}

/// Okunan liste: indirilebilir öğeler ve desteklenmeyen bağlantılar.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ImportedList {
    pub entries: Vec<ListEntry>,
    pub unsupported: Vec<Unsupported>,
}

/// Toplu eklemenin sonucu.
#[derive(Debug, Clone, Default, Serialize)]
pub struct AddSummary {
    pub added: Vec<DownloadId>,
    /// Listede zaten olduğu için atlanan adresler.
    pub skipped: Vec<String>,
    pub failed: Vec<Unsupported>,
}

/// Toplu eklemenin ortak seçenekleri.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BulkOptions {
    pub dir: Option<PathBuf>,
    /// Kuyruk; yoksa ana kuyruk.
    pub queue_id: Option<QueueId>,
    /// Hemen başlat; değilse kuyruğa ekle.
    pub start: bool,
    /// Listede olan adres yine de (numaralı adla) eklensin.
    pub keep_duplicates: bool,
    pub category: Option<String>,
}

fn header(settings: &DownloadSettings, name: &str) -> Option<String> {
    settings
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}

/// `.ef2` veya düz metin listeyi okur (A12). `.ef2` değilse metindeki bağlantılar ayıklanır.
pub fn read_list(bytes: &[u8]) -> ImportedList {
    let text = ef2::decode_text(bytes);
    let raw = if ef2::looks_like_ef2(&text) {
        ef2::parse_ef2(&text)
    } else {
        let x = links::extract(&text);
        return ImportedList {
            entries: x
                .links
                .into_iter()
                .map(|url| ListEntry {
                    url,
                    ..Default::default()
                })
                .collect(),
            unsupported: x.unsupported,
        };
    };
    let mut out = ImportedList::default();
    for mut e in raw {
        match links::classify(&e.url) {
            Ok(u) => {
                e.url = u;
                out.entries.push(e);
            }
            Err(u) => out.unsupported.push(u),
        }
    }
    out
}

/// Liste öğesinin indirme ayarı: yönlendiren, çerez, UA.
pub fn entry_settings(e: &ListEntry) -> DownloadSettings {
    let mut s = DownloadSettings {
        user_agent: e.user_agent.clone(),
        ..Default::default()
    };
    if let Some(r) = &e.referer {
        s.headers.push(("Referer".into(), r.clone()));
    }
    if let Some(c) = &e.cookie {
        s.headers.push(("Cookie".into(), c.clone()));
    }
    s
}

fn push_front<T: PartialEq>(list: &mut Vec<T>, v: T) {
    list.retain(|x| *x != v);
    list.insert(0, v);
    list.truncate(RECENT_MAX);
}

impl Manager {
    /// Bağlantının adını, boyutunu, türünü öğrenir; kategori ve klasör önerir. 401 dönerse
    /// [`ManagerError::LoginRequired`].
    pub async fn inspect(
        &self,
        url: &str,
        settings: DownloadSettings,
        name: Option<String>,
    ) -> Result<Inspection, ManagerError> {
        let url = self.check_url(url)?;
        settings.validate()?;
        let mut opts = self.options_for(&url, self.default_dir.clone(), &settings);
        opts.name = name.as_deref().and_then(crate::name::sanitize);
        let info = match download::inspect(&opts).await {
            Ok(i) => i,
            Err(DownloadError::Status(401)) => {
                return Err(ManagerError::LoginRequired(self.login_for(&url)));
            }
            Err(e) => return Err(e.into()),
        };
        let parsed = url::Url::parse(&info.url).ok();
        let cats = self.categories();
        let cat = categories::classify(&cats, Some(&info.name), parsed.as_ref());
        let prefs = self.preferences();
        let dir = cat
            .filter(|_| prefs.category_folders)
            .and_then(|c| c.dir.clone())
            .unwrap_or_else(|| self.default_dir.clone());
        let target = self.check_target(&dir, &info.name, info.size);
        Ok(Inspection {
            category: cat.map(|c| c.id.clone()),
            target,
            login: self.login_for(&url),
            duplicate: self
                .store
                .find_by_url(&url)?
                .into_iter()
                .next()
                .map(Box::new),
            dir,
            info,
        })
    }

    /// Klasör var mı, aynı adda dosya var mı, yer yetiyor mu, yol çok mu uzun.
    pub fn check_target(&self, dir: &Path, name: &str, size: Option<u64>) -> TargetCheck {
        let free = storage::free_space(dir).ok().map(|(_, n)| n);
        TargetCheck {
            dir_exists: dir.is_dir(),
            exists: !name.is_empty() && dir.join(name).exists(),
            enough: match (free, size) {
                (Some(f), Some(s)) => f >= s.saturating_add(FREE_MARGIN),
                _ => true,
            },
            free,
            problem: storage::path_problem(dir, name),
        }
    }

    pub fn recent(&self) -> Recent {
        self.store
            .setting(RECENT_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Ekleme penceresinden eklenen adresi ve seçilen klasörü listenin başına koyar.
    pub fn remember_recent(
        &self,
        url: Option<&str>,
        dir: Option<&Path>,
    ) -> Result<Recent, ManagerError> {
        let mut r = self.recent();
        if let Some(u) = url.map(str::trim).filter(|u| !u.is_empty()) {
            push_front(&mut r.urls, u.to_string());
        }
        if let Some(d) = dir {
            push_front(&mut r.dirs, d.to_path_buf());
        }
        self.store.set_setting(RECENT_KEY, &r)?;
        Ok(r)
    }

    pub fn clear_recent(&self) -> Result<(), ManagerError> {
        self.store.set_setting(RECENT_KEY, &Recent::default())?;
        Ok(())
    }

    /// Testlerde gerçek anahtar deposu yerine bellekteki depo.
    pub fn set_secret_store(&self, s: Arc<dyn SecretStore>) {
        *self.secrets.write().unwrap() = s;
    }

    pub fn logins(&self) -> Vec<Login> {
        self.store
            .setting(LOGINS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn origin_of(url: &str) -> Result<String, ManagerError> {
        let u = url::Url::parse(url.trim())
            .map_err(|_| ManagerError::Refused("Geçersiz bağlantı.".into()))?;
        if u.scheme() != "https" && !crate::ftp::is_ftp(u.scheme()) {
            return Err(ManagerError::Refused(
                "Parola yalnızca HTTPS sitelerine gönderilir; şifresiz bağlantıda açık gider."
                    .into(),
            ));
        }
        secrets::origin(&u).ok_or_else(|| ManagerError::Refused("Adreste site yok.".into()))
    }

    /// Bu sitenin kayıtlı kullanıcı adı.
    pub fn login_for(&self, url: &str) -> Option<String> {
        let origin = url::Url::parse(url)
            .ok()
            .as_ref()
            .and_then(secrets::origin)?;
        self.logins()
            .into_iter()
            .find(|l| l.origin == origin)
            .map(|l| l.user)
    }

    /// Siteye giriş kaydeder: parola anahtar deposuna, kullanıcı adı listeye.
    pub fn save_login(&self, url: &str, user: &str, password: &str) -> Result<Login, ManagerError> {
        let origin = Self::origin_of(url)?;
        let user = user.trim();
        if user.is_empty() || user.contains(':') {
            return Err(ManagerError::Refused(
                "Kullanıcı adı boş olamaz ve “:” içeremez.".into(),
            ));
        }
        self.secrets
            .read()
            .unwrap()
            .set(&origin, password)
            .map_err(|e| {
                ManagerError::Refused(format!("Parola anahtar deposuna yazılamadı: {e}"))
            })?;
        let login = Login {
            origin: origin.clone(),
            user: user.to_string(),
        };
        let mut list = self.logins();
        list.retain(|l| l.origin != origin);
        list.push(login.clone());
        list.sort_by(|a, b| a.origin.cmp(&b.origin));
        self.store.set_setting(LOGINS_KEY, &list)?;
        Ok(login)
    }

    pub fn forget_login(&self, origin: &str) -> Result<(), ManagerError> {
        let mut list = self.logins();
        list.retain(|l| l.origin != origin);
        self.store.set_setting(LOGINS_KEY, &list)?;
        self.secrets.read().unwrap().delete(origin).map_err(|e| {
            ManagerError::Refused(format!("Parola anahtar deposundan silinemedi: {e}"))
        })
    }

    /// FTP adresindeki parola veritabanına yazılmaz: anahtar deposuna site girişi olarak
    /// alınır, adreste yalnızca kullanıcı adı kalır (A14).
    pub(super) fn keep_ftp_password(&self, raw: String) -> Result<String, ManagerError> {
        let Ok(mut u) = url::Url::parse(&raw) else {
            return Ok(raw);
        };
        let Some(pass) = u.password().map(str::to_string) else {
            return Ok(raw);
        };
        if !crate::ftp::is_ftp(u.scheme()) {
            return Ok(raw);
        }
        let dec = |s: &str| {
            percent_encoding::percent_decode_str(s)
                .decode_utf8_lossy()
                .into_owned()
        };
        let user = dec(u.username());
        self.save_login(&raw, &user, &dec(&pass))?;
        let _ = u.set_password(None);
        let _ = u.set_username("");
        Ok(u.into())
    }

    /// İstek için `Authorization` değeri (yalnızca HTTPS ve girişi kayıtlı köke).
    pub(super) fn authorization(&self, url: &url::Url) -> Option<String> {
        // FTP'de başlık gönderilmez: ftp.rs kullanıcı adı ve parolayı buradan alır.
        if url.scheme() != "https" && !crate::ftp::is_ftp(url.scheme()) {
            return None;
        }
        let origin = secrets::origin(url)?;
        let login = self.logins().into_iter().find(|l| l.origin == origin)?;
        let password = self.secrets.read().unwrap().get(&origin).ok().flatten()?;
        Some(secrets::basic_auth(&login.user, &password))
    }

    /// Seçili indirmeleri `.ef2` ya da düz metin olarak yazar. Çerezler yalnızca istenirse.
    pub fn export_list(
        &self,
        ids: &[DownloadId],
        ef2_format: bool,
        cookies: bool,
    ) -> Result<String, ManagerError> {
        let mut entries = Vec::with_capacity(ids.len());
        for &id in ids {
            let r = self.store.get(id)?;
            entries.push(ListEntry {
                referer: header(&r.settings, "referer"),
                user_agent: r.settings.user_agent.clone(),
                cookie: header(&r.settings, "cookie"),
                name: r.name.clone(),
                url: r.url,
            });
        }
        Ok(if ef2_format {
            ef2::write_ef2(&entries, cookies)
        } else {
            ef2::write_text(&entries)
        })
    }

    /// Birçok adresi aynı seçeneklerle ekler (toplu ekleme, şablon, içe aktarma).
    pub fn add_many(self: &Arc<Self>, entries: Vec<ListEntry>, o: BulkOptions) -> AddSummary {
        let mut sum = AddSummary::default();
        for e in entries {
            let settings = entry_settings(&e);
            let req = AddRequest {
                url: e.url.clone(),
                dir: o.dir.clone(),
                name: e.name.clone(),
                settings,
                queue: !o.start,
                queue_id: Some(o.queue_id.unwrap_or(crate::state::MAIN_QUEUE)),
                category: o.category.clone(),
                on_duplicate: Some(if o.keep_duplicates {
                    DuplicatePolicy::Number
                } else {
                    DuplicatePolicy::Ask
                }),
                ..Default::default()
            };
            match self.add(req) {
                Ok(r) => sum.added.push(r.id),
                Err(ManagerError::Duplicate(_)) => sum.skipped.push(e.url),
                Err(err) => sum.failed.push(Unsupported {
                    link: e.url,
                    reason: err.to_string(),
                }),
            }
        }
        sum
    }

    /// Pano metninden, türü bir kategoriye uyan (Genel hariç) indirilebilir bağlantılar (A08).
    pub fn clipboard_links(&self, text: &str) -> Vec<String> {
        let cats = self.categories();
        links::extract(text)
            .links
            .into_iter()
            .filter(|u| {
                let Some(name) = url::Url::parse(u)
                    .ok()
                    .as_ref()
                    .and_then(categories::name_from_url)
                else {
                    return false;
                };
                categories::extensions_of(&name).iter().any(|e| {
                    cats.iter()
                        .any(|c| c.id != categories::GENERAL && c.extensions.contains(e))
                })
            })
            .collect()
    }
}
