//! #16: WebDAV (`dav://`, `davs://`) ve S3 uyumlu depolama (`s3://kova/anahtar`) adresleri.
//!
//! İkisi de HTTP motoruyla iner (bölümlü indirme, sürdürme, hız sınırı, proxy):
//! - WebDAV adresi eklenirken `http(s)://`'e çevrilir; adresteki parola anahtar deposuna alınır.
//! - S3 kaydında `s3://` adresi kalır; her başlatmada profilden kısa ömürlü imzalı (presigned)
//!   HTTPS adresi üretilir. Gizli anahtar yalnızca anahtar deposunda durur.

use serde::{Deserialize, Serialize};

use super::protocols::{S3Config, current_amz_datetime, parse_s3_uri, presign_s3_get};
use super::{Manager, ManagerError};

/// S3 profilinin ayar anahtarı (gizli anahtar burada değil, anahtar deposunda).
pub const S3_PROFILE_KEY: &str = "s3_profile";
/// İmzalı adresin ömrü: uzun indirme de içinde biter; duraklatıp sürdürünce yenisi üretilir.
const PRESIGN_SECS: u64 = 12 * 3600;

/// S3 uyumlu hizmet profili (AWS, Cloudflare R2, MinIO, Backblaze B2…).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3Profile {
    /// Ör. `https://s3.eu-central-1.amazonaws.com`, `https://<hesap>.r2.cloudflarestorage.com`.
    pub endpoint: String,
    /// Ör. `eu-central-1`; R2 için `auto`.
    pub region: String,
    pub access_key: String,
    /// `true`: `uç/kova/anahtar` (MinIO, R2); `false`: `kova.uç/anahtar` (AWS).
    #[serde(default)]
    pub path_style: bool,
}

impl S3Profile {
    fn secret_account(&self) -> String {
        format!("s3:{}", self.access_key)
    }
}

/// `dav://` → `http://`, `davs://` → `https://`; başka şemada `None`.
pub fn webdav_to_http(url: &url::Url) -> Option<String> {
    let rest = url.as_str().split_once("://")?.1;
    match url.scheme() {
        "davs" => Some(format!("https://{rest}")),
        "dav" => Some(format!("http://{rest}")),
        _ => None,
    }
}

impl Manager {
    /// Kayıtlı S3 profili.
    pub fn s3_profile(&self) -> Option<S3Profile> {
        self.store.setting(S3_PROFILE_KEY).ok().flatten()
    }

    /// S3 profilini kaydeder. `secret` verilirse anahtar deposuna yazılır; verilmezse aynı
    /// erişim anahtarının kayıtlı gizli anahtarı kullanılır.
    pub fn set_s3_profile(
        &self,
        profile: S3Profile,
        secret: Option<&str>,
    ) -> Result<S3Profile, ManagerError> {
        let p = S3Profile {
            endpoint: profile.endpoint.trim().trim_end_matches('/').to_string(),
            region: profile.region.trim().to_string(),
            access_key: profile.access_key.trim().to_string(),
            path_style: profile.path_style,
        };
        let ep = url::Url::parse(&p.endpoint)
            .map_err(|_| ManagerError::Refused("S3 uç noktası geçerli bir adres değil.".into()))?;
        let loopback = ep.host_str().is_some_and(|h| {
            h == "localhost" || h.parse::<std::net::IpAddr>().is_ok_and(|i| i.is_loopback())
        });
        if ep.scheme() != "https" && !(ep.scheme() == "http" && loopback) {
            return Err(ManagerError::Refused(
                "S3 uç noktası HTTPS olmalı (yalnızca bu bilgisayardaki sunucu için HTTP).".into(),
            ));
        }
        if p.region.is_empty()
            || p.access_key.is_empty()
            || p.access_key.contains(char::is_whitespace)
        {
            return Err(ManagerError::Refused(
                "Bölge ve erişim anahtarı gerekli.".into(),
            ));
        }
        let secrets = self.secrets.read().unwrap();
        match secret.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => secrets.set(&p.secret_account(), s).map_err(|e| {
                ManagerError::Refused(format!("Gizli anahtar anahtar deposuna yazılamadı: {e}"))
            })?,
            None => {
                if secrets.get(&p.secret_account()).ok().flatten().is_none() {
                    return Err(ManagerError::Refused("Gizli anahtar gerekli.".into()));
                }
            }
        }
        drop(secrets);
        if let Some(old) = self.s3_profile()
            && old.access_key != p.access_key
        {
            let _ = self.secrets.read().unwrap().delete(&old.secret_account());
        }
        self.store.set_setting(S3_PROFILE_KEY, &p)?;
        Ok(p)
    }

    /// S3 profilini ve gizli anahtarını siler.
    pub fn clear_s3_profile(&self) -> Result<(), ManagerError> {
        if let Some(old) = self.s3_profile() {
            let _ = self.secrets.read().unwrap().delete(&old.secret_account());
        }
        self.store
            .set_setting(S3_PROFILE_KEY, &Option::<S3Profile>::None)?;
        Ok(())
    }

    fn s3_config(&self, bucket: String) -> Result<S3Config, ManagerError> {
        let p = self.s3_profile().ok_or_else(|| {
            ManagerError::Refused(
                "s3:// için önce bir S3 profili kaydedin (uç nokta, bölge, anahtar).".into(),
            )
        })?;
        let secret = self
            .secrets
            .read()
            .unwrap()
            .get(&p.secret_account())
            .ok()
            .flatten()
            .ok_or_else(|| {
                ManagerError::Refused("S3 gizli anahtarı anahtar deposunda yok.".into())
            })?;
        Ok(S3Config {
            endpoint: p.endpoint,
            region: p.region,
            bucket,
            access_key: p.access_key,
            secret_key: secret,
            session_token: None,
            path_style: p.path_style,
        })
    }

    /// `s3://kova/anahtar` için imzalı HTTPS adresi (her çağrıda yeni).
    pub(super) fn presign_s3(&self, raw: &str) -> Result<String, ManagerError> {
        let (bucket, key) = parse_s3_uri(raw).map_err(ManagerError::Refused)?;
        let key = percent_encoding::percent_decode_str(&key)
            .decode_utf8_lossy()
            .into_owned();
        let cfg = self.s3_config(bucket)?;
        presign_s3_get(&cfg, &key, PRESIGN_SECS, &current_amz_datetime())
            .map_err(ManagerError::Refused)
    }
}
