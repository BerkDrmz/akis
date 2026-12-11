//! Cihazlar arası uçtan uca şifreli ayar eşitlemesi (§13 #32).
//!
//! - Taşınabilir `.akis-sync` dosyasını (`0600`) herhangi bir eşitlenen klasöre (iCloud Drive,
//!   Syncthing, Nextcloud, Dropbox, USB) yazıp başka bir Akış cihazından içe aktarır.
//! - Anahtar PBKDF2-HMAC-SHA256 (200.000 yineleme) + 16 bayt rastgele tuz ile türetilir,
//!   yük 12 bayt rastgele nonce + AES-256-GCM ile şifrelenir (başlık AAD olarak doğrulanır).
//! - Sıfır sır sızıntısı: `export_settings()` parolaları, proxy kullanıcı bilgilerini, gizli
//!   başlıkları ve onaylı sertifikaları dışarıda bırakır; içe aktarmada `RunScript` kurallarının
//!   `approved` bayrağı güvenlik gereği `false`'a sıfırlanır.

use std::fs;
use std::num::NonZeroU32;
use std::path::Path;

use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use super::metered::MeteredConfig;
use super::pipeline::{PipelineAction, PipelineRule};
use super::priority::TimeBandProfile;
use super::{Manager, ManagerError, SettingsSummary, now_ms};

const SYNC_HEADER: &[u8; 9] = b"AKISSYNC\x01";
const SYNC_ITERS: u32 = 200_000;
const MIN_PASSPHRASE_LEN: usize = 6;
const MAX_SYNC_BYTES: usize = 4 << 20; // 4 MiB üst sınır

const SYNC_CONFIG_KEY: &str = "encrypted_sync_config";
const SYNC_DEVICE_ID_KEY: &str = "encrypted_sync_device_id";

/// Cihazın son eşitleme meta verisi (parola asla saklanmaz).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncStatus {
    pub device_id: String,
    pub last_path: Option<String>,
    pub last_exported_at: i64,
    pub last_applied_at: i64,
    pub last_remote_device_id: Option<String>,
}

/// Dışa / içe aktarma veya önizleme sonucu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SyncReport {
    pub version: u32,
    pub device_id: String,
    pub updated_at: i64,
    pub bytes: usize,
    pub summary: SettingsSummary,
    pub pipeline_rules: usize,
    pub priority_profiles: usize,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SyncPayload {
    version: u32,
    device_id: String,
    updated_at: i64,
    settings_json: String,
    #[serde(default)]
    pipeline_rules: Vec<PipelineRule>,
    #[serde(default)]
    metered_config: MeteredConfig,
    #[serde(default)]
    priority_profiles: Vec<TimeBandProfile>,
}

fn check_passphrase(passphrase: &str) -> Result<(), ManagerError> {
    if passphrase.chars().count() < MIN_PASSPHRASE_LEN {
        return Err(ManagerError::Refused(format!(
            "Eşitleme parolası en az {MIN_PASSPHRASE_LEN} karakter olmalıdır."
        )));
    }
    Ok(())
}

fn derive_key(passphrase: &str, salt: &[u8; 16]) -> Result<LessSafeKey, ManagerError> {
    let mut key_bytes = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(SYNC_ITERS).unwrap(),
        salt,
        passphrase.as_bytes(),
        &mut key_bytes,
    );
    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| ManagerError::Refused("AES-256-GCM anahtarı kurulamadı.".into()))?;
    Ok(LessSafeKey::new(unbound))
}

fn seal_payload(payload: &SyncPayload, passphrase: &str) -> Result<Vec<u8>, ManagerError> {
    check_passphrase(passphrase)?;
    let rng = SystemRandom::new();
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rng.fill(&mut salt)
        .map_err(|_| ManagerError::Refused("Rastgele tuz üretilemedi.".into()))?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| ManagerError::Refused("Rastgele nonce üretilemedi.".into()))?;

    let key = derive_key(passphrase, &salt)?;
    let mut buf = serde_json::to_vec(payload)
        .map_err(|e| ManagerError::Refused(format!("Eşitleme verisi kodlanamadı: {e}")))?;
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(SYNC_HEADER),
        &mut buf,
    )
    .map_err(|_| ManagerError::Refused("Eşitleme dosyası şifrelenemedi.".into()))?;

    let mut out = Vec::with_capacity(SYNC_HEADER.len() + 16 + 12 + buf.len());
    out.extend_from_slice(SYNC_HEADER);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&buf);
    Ok(out)
}

fn open_payload(raw: &[u8], passphrase: &str) -> Result<SyncPayload, ManagerError> {
    check_passphrase(passphrase)?;
    if raw.len() > MAX_SYNC_BYTES {
        return Err(ManagerError::Refused(
            "Eşitleme dosyası 4 MiB sınırını aşıyor.".into(),
        ));
    }
    if raw.len() < SYNC_HEADER.len() + 16 + 12 + 16 || &raw[..SYNC_HEADER.len()] != SYNC_HEADER {
        return Err(ManagerError::Refused(
            "Geçersiz Akış şifreli eşitleme dosyası biçimi.".into(),
        ));
    }
    let salt: [u8; 16] = raw[9..25].try_into().unwrap();
    let nonce_bytes: [u8; 12] = raw[25..37].try_into().unwrap();
    let key = derive_key(passphrase, &salt)?;
    let mut in_out = raw[37..].to_vec();
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(SYNC_HEADER),
            &mut in_out,
        )
        .map_err(|_| {
            ManagerError::Refused(
                "Eşitleme parolası yanlış veya dosya bütünlüğü bozulmuş.".into(),
            )
        })?;
    let payload: SyncPayload = serde_json::from_slice(plain)
        .map_err(|e| ManagerError::Refused(format!("Eşitleme içeriği okunamadı: {e}")))?;
    if payload.version != 1 {
        return Err(ManagerError::Refused(format!(
            "Desteklenmeyen eşitleme sürümü: {}",
            payload.version
        )));
    }
    Ok(payload)
}

fn write_atomic_0600(path: &Path, bytes: &[u8]) -> Result<(), ManagerError> {
    use std::io::Write as _;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| ManagerError::Refused(format!("Klasör oluşturulamadı: {e}")))?;
    }
    let tmp = path.with_extension("akis-sync.tmp");
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&tmp)
        .map_err(|e| ManagerError::Refused(format!("Geçici dosya açılamadı: {e}")))?;
    f.write_all(bytes)
        .map_err(|e| ManagerError::Refused(format!("Eşitleme dosyası yazılamadı: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)
        .map_err(|e| ManagerError::Refused(format!("Eşitleme dosyası kaydedilemedi: {e}")))?;
    Ok(())
}

fn gen_device_id() -> String {
    let rng = SystemRandom::new();
    let mut b = [0u8; 12];
    let _ = rng.fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Dış cihazdan gelen betik kurallarının yerel yürütme onayını sıfırlar (§10).
fn sanitize_imported_rules(rules: &mut [PipelineRule]) -> usize {
    let mut reset = 0;
    for r in rules {
        for a in &mut r.actions {
            if let PipelineAction::RunScript { approved, .. } = a
                && *approved
            {
                *approved = false;
                reset += 1;
            }
        }
    }
    reset
}

impl Manager {
    fn sync_device_id(&self) -> String {
        if let Ok(Some(id)) = self.store.setting::<String>(SYNC_DEVICE_ID_KEY)
            && !id.is_empty()
        {
            return id;
        }
        let id = gen_device_id();
        let _ = self.store.set_setting(SYNC_DEVICE_ID_KEY, &id);
        id
    }

    /// Bu cihazın eşitleme durumunu döner.
    pub fn sync_status(&self) -> SyncStatus {
        let mut st = self
            .store
            .setting::<SyncStatus>(SYNC_CONFIG_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        if st.device_id.is_empty() {
            st.device_id = self.sync_device_id();
        }
        st
    }

    /// §13 #32: Ayarları (sıfır sır), kural hattını, ölçülü ağ ve öncelik profillerini
    /// AES-256-GCM + PBKDF2-HMAC-SHA256 ile şifreleyip `.akis-sync` dosyasına (`0600`) yazar.
    pub fn export_encrypted_sync(
        &self,
        path: &Path,
        passphrase: &str,
    ) -> Result<SyncReport, ManagerError> {
        let (settings_json, summary) = self.export_settings();
        let device_id = self.sync_device_id();
        let updated_at = now_ms();
        let pipeline_rules = self.pipeline_rules();
        let metered_config = self.metered_config();
        let priority_profiles = self.priority_profiles();

        let payload = SyncPayload {
            version: 1,
            device_id: device_id.clone(),
            updated_at,
            settings_json,
            pipeline_rules,
            metered_config,
            priority_profiles,
        };
        let sealed = seal_payload(&payload, passphrase)?;
        write_atomic_0600(path, &sealed)?;

        let mut st = self.sync_status();
        st.device_id = device_id.clone();
        st.last_path = Some(path.to_string_lossy().into_owned());
        st.last_exported_at = updated_at;
        let _ = self.store.set_setting(SYNC_CONFIG_KEY, &st);

        let notes = summary.notes.clone();
        Ok(SyncReport {
            version: payload.version,
            device_id,
            updated_at,
            bytes: sealed.len(),
            summary,
            pipeline_rules: payload.pipeline_rules.len(),
            priority_profiles: payload.priority_profiles.len(),
            notes,
        })
    }

    /// §13 #32: Şifreli eşitleme dosyasını uygulamadan önce çözüp özetini gösterir.
    pub fn inspect_encrypted_sync(
        &self,
        path: &Path,
        passphrase: &str,
    ) -> Result<SyncReport, ManagerError> {
        let raw = fs::read(path)
            .map_err(|e| ManagerError::Refused(format!("Eşitleme dosyası okunamadı: {e}")))?;
        let payload = open_payload(&raw, passphrase)?;
        let summary = self.inspect_settings(&payload.settings_json)?;
        let notes = summary.notes.clone();
        Ok(SyncReport {
            version: payload.version,
            device_id: payload.device_id,
            updated_at: payload.updated_at,
            bytes: raw.len(),
            summary,
            pipeline_rules: payload.pipeline_rules.len(),
            priority_profiles: payload.priority_profiles.len(),
            notes,
        })
    }

    /// §13 #32: Şifreli eşitleme dosyasını çözer, çakışma (zaman damgası) denetimi yapar ve uygular.
    /// `force = false` iken son uygulanandan daha eski veya aynı zaman damgalı dosya reddedilir.
    pub fn import_encrypted_sync(
        &self,
        path: &Path,
        passphrase: &str,
        force: bool,
    ) -> Result<SyncReport, ManagerError> {
        let raw = fs::read(path)
            .map_err(|e| ManagerError::Refused(format!("Eşitleme dosyası okunamadı: {e}")))?;
        let mut payload = open_payload(&raw, passphrase)?;
        let mut st = self.sync_status();
        if !force && st.last_applied_at > 0 && payload.updated_at <= st.last_applied_at {
            return Err(ManagerError::Refused(
                "Eşitleme dosyası bu cihazda uygulanan son sürümden daha yeni değil (zorla uygulamak için 'zorla' seçeneğini kullanın).".into(),
            ));
        }

        let summary = self.import_settings(&payload.settings_json)?;
        let mut notes = summary.notes.clone();

        let reset_scripts = sanitize_imported_rules(&mut payload.pipeline_rules);
        if reset_scripts > 0 {
            notes.push(format!(
                "Güvenlik gereği {reset_scripts} betik kuralının yerel çalıştırma onayı sıfırlandı; Kural Motoru ekranından yeniden onaylayın."
            ));
        }
        self.set_pipeline_rules(payload.pipeline_rules.clone())?;
        self.set_metered_config(payload.metered_config)?;
        self.set_priority_profiles(payload.priority_profiles.clone())?;

        st.last_path = Some(path.to_string_lossy().into_owned());
        st.last_applied_at = payload.updated_at;
        st.last_remote_device_id = Some(payload.device_id.clone());
        let _ = self.store.set_setting(SYNC_CONFIG_KEY, &st);

        Ok(SyncReport {
            version: payload.version,
            device_id: payload.device_id,
            updated_at: payload.updated_at,
            bytes: raw.len(),
            summary,
            pipeline_rules: payload.pipeline_rules.len(),
            priority_profiles: payload.priority_profiles.len(),
            notes,
        })
    }
}
