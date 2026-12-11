//! Site girişleri (A01, A11 kimlik doğrulama). Parolalar veritabanına değil işletim sisteminin
//! anahtar deposuna yazılır: macOS Anahtar Zinciri, Windows Kimlik Bilgileri Yöneticisi, Linux
//! Secret Service (`keyring`). Veritabanında yalnızca girişi olan sitelerin listesi durur.
//!
//! Giriş, kaydedildiği köke (şema + ana bilgisayar + bağlantı noktası) ve yalnızca HTTPS isteğine
//! `Authorization: Basic` olarak eklenir; başka siteye yönlendirmede istemci başlığı düşürür,
//! aynalara gönderilmez.

use std::collections::HashMap;
use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};

/// Anahtar deposundaki hizmet adı.
pub const SERVICE: &str = "Akış";

/// Sır deposu; testlerde bellekteki sürümü kullanılır.
pub trait SecretStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, account: &str) -> Result<(), String>;
}

/// İşletim sisteminin anahtar deposu.
pub struct SystemKeyring;

impl SecretStore for SystemKeyring {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        let e = keyring::Entry::new(SERVICE, account).map_err(|e| e.to_string())?;
        match e.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        keyring::Entry::new(SERVICE, account)
            .and_then(|e| e.set_password(secret))
            .map_err(|e| e.to_string())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        let e = keyring::Entry::new(SERVICE, account).map_err(|e| e.to_string())?;
        match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Bellekte duran depo (testler).
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(account.into(), secret.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

/// Taşınabilir kip için şifreli kasa dosyası (`<akis-data>/kasa.enc`, `0600`, H03).
/// Biçim: `"AKISV1\0\0"` (8B) || salt (16B) || nonce (12B) || AES-256-GCM(JSON + 16B tag).
/// Anahtar PBKDF2-HMAC-SHA256 (200.000 yineleme) ile türetilir.
pub struct EncryptedVault {
    path: PathBuf,
    passphrase: String,
    cache: Mutex<HashMap<String, String>>,
}

const VAULT_MAGIC: &[u8; 8] = b"AKISV1\0\0";
const VAULT_ITERS: u32 = 200_000;

impl EncryptedVault {
    /// Mevcut kasayı açar ve çözer; dosya henüz yoksa boş kasa başlatır.
    pub fn open(path: impl Into<PathBuf>, passphrase: impl Into<String>) -> Result<Self, String> {
        let path = path.into();
        let passphrase = passphrase.into();
        if passphrase.is_empty() {
            return Err("Kasa parolası boş olamaz.".into());
        }
        let cache = if path.exists() {
            let raw = fs::read(&path).map_err(|e| format!("Kasa okunamadı: {e}"))?;
            Self::decrypt_map(&raw, &passphrase)?
        } else {
            HashMap::new()
        };
        Ok(Self {
            path,
            passphrase,
            cache: Mutex::new(cache),
        })
    }

    fn derive_key(passphrase: &str, salt: &[u8; 16]) -> Result<LessSafeKey, String> {
        let mut key_bytes = [0u8; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(VAULT_ITERS).unwrap(),
            salt,
            passphrase.as_bytes(),
            &mut key_bytes,
        );
        let unbound =
            UnboundKey::new(&AES_256_GCM, &key_bytes).map_err(|_| "AES anahtarı kurulamadı")?;
        Ok(LessSafeKey::new(unbound))
    }

    fn decrypt_map(raw: &[u8], passphrase: &str) -> Result<HashMap<String, String>, String> {
        if raw.len() < 8 + 16 + 12 + 16 || &raw[..8] != VAULT_MAGIC {
            return Err("Şifreli kasa biçimi geçersiz.".into());
        }
        let salt: [u8; 16] = raw[8..24].try_into().unwrap();
        let nonce_bytes: [u8; 12] = raw[24..36].try_into().unwrap();
        let key = Self::derive_key(passphrase, &salt)?;
        let mut in_out = raw[36..].to_vec();
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(VAULT_MAGIC),
                &mut in_out,
            )
            .map_err(|_| "Kasa parolası yanlış veya dosya bozuk.")?;
        serde_json::from_slice(plain).map_err(|e| format!("Kasa içeriği bozuk: {e}"))
    }

    fn flush(&self, map: &HashMap<String, String>) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let rng = SystemRandom::new();
        let mut salt = [0u8; 16];
        let mut nonce_bytes = [0u8; 12];
        rng.fill(&mut salt)
            .map_err(|_| "Rastgele tuz üretilemedi")?;
        rng.fill(&mut nonce_bytes)
            .map_err(|_| "Rastgele nonce üretilemedi")?;
        let key = Self::derive_key(&self.passphrase, &salt)?;
        let mut buf = serde_json::to_vec(map).map_err(|e| e.to_string())?;
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(VAULT_MAGIC),
            &mut buf,
        )
        .map_err(|_| "Kasa şifrelenemedi")?;

        let mut out = Vec::with_capacity(8 + 16 + 12 + buf.len());
        out.extend_from_slice(VAULT_MAGIC);
        out.extend_from_slice(&salt);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&buf);

        let tmp = self.path.with_extension("enc.tmp");
        write_0600(&tmp, &out).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
}

fn write_0600(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

impl SecretStore for EncryptedVault {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self.cache.lock().unwrap().get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        let mut g = self.cache.lock().unwrap();
        g.insert(account.into(), secret.into());
        self.flush(&g)
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        let mut g = self.cache.lock().unwrap();
        if g.remove(account).is_some() {
            self.flush(&g)?;
        }
        Ok(())
    }
}

/// Girişin anahtarı: `https://ornek.com` ya da `https://ornek.com:8443`.
pub fn origin(url: &url::Url) -> Option<String> {
    let host = url.host_str()?.to_ascii_lowercase();
    Some(match url.port() {
        Some(p) => format!("{}://{host}:{p}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    })
}

/// `user:password` için `Basic …` değeri.
pub fn basic_auth(user: &str, password: &str) -> String {
    format!(
        "Basic {}",
        crate::links::base64_encode(format!("{user}:{password}").as_bytes())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_and_basic_header() {
        let u = url::Url::parse("https://Files.Example:8443/a?b").unwrap();
        assert_eq!(origin(&u).unwrap(), "https://files.example:8443");
        let u = url::Url::parse("https://files.example/a").unwrap();
        assert_eq!(origin(&u).unwrap(), "https://files.example");
        // RFC 7617 örneği.
        assert_eq!(
            basic_auth("Aladdin", "open sesame"),
            "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="
        );
    }

    #[test]
    fn encrypted_vault_roundtrip_and_wrong_passphrase() {
        let tmp = std::env::temp_dir().join(format!("akis-vault-{}.enc", std::process::id()));
        let _ = fs::remove_file(&tmp);
        {
            let v = EncryptedVault::open(&tmp, "ana-parola-123").unwrap();
            v.set("https://ornek.com/ozel", "gizli-sifre").unwrap();
            assert_eq!(
                v.get("https://ornek.com/ozel").unwrap().as_deref(),
                Some("gizli-sifre")
            );
        }
        // Ham dosyada düz metin sır bulunmamalı
        let raw = fs::read(&tmp).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("gizli-sifre"));
        // Yanlış parola reddedilir
        assert!(EncryptedVault::open(&tmp, "yanlis-parola").is_err());
        // Doğru parola açar ve silme kalıcıdır
        let v2 = EncryptedVault::open(&tmp, "ana-parola-123").unwrap();
        assert_eq!(
            v2.get("https://ornek.com/ozel").unwrap().as_deref(),
            Some("gizli-sifre")
        );
        v2.delete("https://ornek.com/ozel").unwrap();
        assert_eq!(v2.get("https://ornek.com/ozel").unwrap(), None);
        let _ = fs::remove_file(&tmp);
    }
}
