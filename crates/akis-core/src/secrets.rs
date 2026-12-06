//! Site girişleri (A01, A11 kimlik doğrulama). Parolalar veritabanına değil işletim sisteminin
//! anahtar deposuna yazılır: macOS Anahtar Zinciri, Windows Kimlik Bilgileri Yöneticisi, Linux
//! Secret Service (`keyring`). Veritabanında yalnızca girişi olan sitelerin listesi durur.
//!
//! Giriş, kaydedildiği köke (şema + ana bilgisayar + bağlantı noktası) ve yalnızca HTTPS isteğine
//! `Authorization: Basic` olarak eklenir; başka siteye yönlendirmede istemci başlığı düşürür,
//! aynalara gönderilmez.

use std::collections::HashMap;
use std::sync::Mutex;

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
}
