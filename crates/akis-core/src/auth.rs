//! Basic dışındaki giriş yöntemleri: Digest (RFC 7616; modem, NAS, kamera, eski web sunucuları)
//! ve NTLM (MS-NLMP, NTLMv2; şirket içi Windows sunucuları). Kullanıcı adı ve parola isteğin
//! `Authorization: Basic` başlığından okunur; sunucu başka yöntem isterse yanıt burada hesaplanır.
//! Kerberos yok: biletini işletim sistemi verir.

use std::sync::Mutex;

use md5::{Digest as _, Md5};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue, WWW_AUTHENTICATE};
use sha2::Sha256;

use crate::links::{base64_decode, base64_encode};

pub(crate) struct Login {
    user: String,
    password: String,
}

impl Login {
    /// `Authorization: Basic …` başlığından.
    pub(crate) fn of(headers: &HeaderMap) -> Option<Self> {
        let v = headers.get(AUTHORIZATION)?.to_str().ok()?;
        let (kind, data) = v.split_once(' ')?;
        if !kind.eq_ignore_ascii_case("basic") {
            return None;
        }
        let text = String::from_utf8(base64_decode(data.trim())?).ok()?;
        let (user, password) = text.split_once(':')?;
        Some(Self {
            user: user.into(),
            password: password.into(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Scheme {
    Digest(Challenge),
    /// `NTLM` ya da (yalnızca o sunuluyorsa) `Negotiate`.
    Ntlm(&'static str),
    /// Şifresiz sunucu yalnızca bunu kabul ediyor.
    Basic,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Challenge {
    realm: String,
    nonce: String,
    opaque: Option<String>,
    sha256: bool,
    session: bool,
    /// `qop=auth`; eski sunucular hiç göndermez.
    qop: bool,
}

/// `WWW-Authenticate` başlıklarındaki yöntemler: (ad, parametreler). Tek başlıkta birden çok
/// yöntem virgülle ayrılmış olabilir.
fn offers(headers: &HeaderMap) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for v in headers.get_all(WWW_AUTHENTICATE) {
        let text = String::from_utf8_lossy(v.as_bytes()).into_owned();
        // Virgülden böl; tırnak içindeki virgül ayırmaz.
        let (mut items, mut quoted, mut escaped) = (vec![String::new()], false, false);
        for c in text.chars() {
            match c {
                _ if escaped => escaped = false,
                '\\' if quoted => escaped = true,
                '"' => quoted = !quoted,
                ',' if !quoted => {
                    items.push(String::new());
                    continue;
                }
                _ => {}
            }
            if let Some(last) = items.last_mut() {
                last.push(c);
            }
        }
        for item in items.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            // `Digest realm="…"`: boşluktan önce `=` yoksa yeni yöntem başlar.
            let head = item.split_whitespace().next().unwrap_or("");
            let rest = if head.contains('=') && !out.is_empty() {
                item
            } else {
                out.push((head.to_ascii_lowercase(), Vec::new()));
                item[head.len()..].trim()
            };
            if let (Some((k, v)), Some(last)) = (rest.split_once('='), out.last_mut()) {
                let v = v.trim();
                let v = match v.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                    Some(q) => q.replace("\\\"", "\"").replace("\\\\", "\\"),
                    None => v.to_string(),
                };
                last.1.push((k.trim().to_ascii_lowercase(), v));
            }
        }
    }
    out
}

impl Scheme {
    /// Sunucunun istediği, bilinen en güçlü yöntem. `basic_sent`: Basic zaten gönderildi; sunucu
    /// onu kabul ediyorsa bilgiler yanlıştır, `None`.
    pub(crate) fn offered(headers: &HeaderMap, basic_sent: bool) -> Option<Self> {
        let offers = offers(headers);
        let has = |n: &str| offers.iter().any(|(k, _)| k == n);
        if basic_sent && has("basic") {
            return None;
        }
        let digest = offers
            .iter()
            .filter(|(k, _)| k == "digest")
            .filter_map(|(_, p)| challenge(p))
            .max_by_key(|c| c.sha256);
        match digest {
            Some(c) => Some(Self::Digest(c)),
            None if has("ntlm") => Some(Self::Ntlm("NTLM")),
            None if has("negotiate") => Some(Self::Ntlm("Negotiate")),
            None if has("basic") => Some(Self::Basic),
            None => None,
        }
    }
}

fn challenge(params: &[(String, String)]) -> Option<Challenge> {
    let get = |k: &str| params.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let algorithm = get("algorithm").unwrap_or_default().to_ascii_lowercase();
    let (base, session) = match algorithm.strip_suffix("-sess") {
        Some(b) => (b, true),
        None => (algorithm.as_str(), false),
    };
    let qop = get("qop");
    let auth = qop
        .as_deref()
        .is_some_and(|q| q.split(',').any(|x| x.trim().eq_ignore_ascii_case("auth")));
    // Yalnızca `auth-int` isteyen sunucuya yanıt verilemez.
    if !matches!(base, "" | "md5" | "sha-256") || qop.is_some() && !auth {
        return None;
    }
    Some(Challenge {
        realm: get("realm")?,
        nonce: get("nonce")?,
        opaque: get("opaque"),
        sha256: base == "sha-256",
        session,
        qop: auth,
    })
}

impl Challenge {
    fn hash(&self, s: &str) -> String {
        match self.sha256 {
            true => hex::encode(Sha256::digest(s)),
            false => hex::encode(Md5::digest(s)),
        }
    }

    fn answer(&self, login: &Login, uri: &str, count: u32, cnonce: &str) -> String {
        let mut ha1 = self.hash(&format!("{}:{}:{}", login.user, self.realm, login.password));
        if self.session {
            ha1 = self.hash(&format!("{ha1}:{}:{cnonce}", self.nonce));
        }
        let ha2 = self.hash(&format!("GET:{uri}"));
        let nc = format!("{count:08x}");
        let response = match self.qop {
            true => self.hash(&format!("{ha1}:{}:{nc}:{cnonce}:auth:{ha2}", self.nonce)),
            false => self.hash(&format!("{ha1}:{}:{ha2}", self.nonce)),
        };
        let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let mut out = format!(
            "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\", algorithm={}{}, response=\"{response}\"",
            q(&login.user),
            q(&self.realm),
            q(&self.nonce),
            if self.sha256 { "SHA-256" } else { "MD5" },
            if self.session { "-sess" } else { "" },
        );
        if self.qop {
            out.push_str(&format!(", qop=auth, nc={nc}, cnonce=\"{cnonce}\""));
        }
        if let Some(o) = &self.opaque {
            out.push_str(&format!(", opaque=\"{}\"", q(o)));
        }
        out
    }
}

/// Bir indirmede sunucunun istediği öğrenilen yöntem: sonraki bağlantılar önce reddedilmez.
#[derive(Default)]
pub(crate) struct Known(Mutex<Option<(String, Scheme, u32)>>);

fn site(url: &url::Url) -> String {
    url.origin().ascii_serialization()
}

impl Known {
    pub(crate) fn learn(&self, url: &url::Url, scheme: Scheme) {
        *self.0.lock().unwrap() = Some((site(url), scheme, 0));
    }

    /// Basic bu siteye gönderildi mi (sunucunun 401'i bilgilerin yanlış olduğunu mu söylüyor)?
    pub(crate) fn basic_sent(&self, url: &url::Url) -> bool {
        match &*self.0.lock().unwrap() {
            Some((at, scheme, _)) if *at == site(url) => *scheme == Scheme::Basic,
            _ => url.scheme() != "http",
        }
    }

    /// Bu siteye gidecek isteğin `Authorization` başlığını öğrenilen yönteme çevirir. Şifresiz
    /// bağlantıda parola, sunucu sormadan gönderilmez: çoğu Digest ister, o zaman ağdan hiç
    /// geçmez.
    pub(crate) fn apply(&self, url: &url::Url, mut headers: HeaderMap) -> HeaderMap {
        let mut known = self.0.lock().unwrap();
        let Some(login) = Login::of(&headers) else {
            return headers;
        };
        let Some((_, scheme, count)) = known.as_mut().filter(|k| k.0 == site(url)) else {
            if url.scheme() == "http" {
                headers.remove(AUTHORIZATION);
            }
            return headers;
        };
        if *scheme == Scheme::Basic {
            return headers;
        }
        headers.remove(AUTHORIZATION);
        // NTLM bağlantıya aittir: girilmiş bağlantı başlıksız kabul eder, yenisi 401 ile sorar.
        if let Scheme::Digest(c) = scheme {
            *count += 1;
            let uri = &url[url::Position::BeforePath..url::Position::AfterQuery];
            let value = c.answer(&login, uri, *count, &hex::encode(random()));
            if let Ok(v) = HeaderValue::from_bytes(value.as_bytes()) {
                headers.insert(AUTHORIZATION, v);
            }
        }
        headers
    }
}

fn random() -> [u8; 8] {
    use ring::rand::SecureRandom as _;
    let mut out = [0u8; 8];
    let _ = ring::rand::SystemRandom::new().fill(&mut out);
    out
}

// ---- NTLM ----

const NTLM_FLAGS: u32 = 0xa008_8207;

/// İlk ileti: istemcinin yetenekleri.
pub(crate) fn ntlm_hello(name: &str) -> String {
    let mut m = b"NTLMSSP\0\x01\0\0\0".to_vec();
    m.extend(NTLM_FLAGS.to_le_bytes());
    m.extend([0u8; 16]);
    format!("{name} {}", base64_encode(&m))
}

/// Sunucunun sorusuna (2. ileti) yanıt (3. ileti).
pub(crate) fn ntlm_answer(name: &str, headers: &HeaderMap, login: &Login) -> Option<String> {
    let question = headers.get_all(WWW_AUTHENTICATE).iter().find_map(|v| {
        let (kind, data) = v.to_str().ok()?.split_once(' ')?;
        kind.eq_ignore_ascii_case(name)
            .then(|| base64_decode(data.trim()))
            .flatten()
    })?;
    // 1601'den beri 100 ns; sunucu kendi saatini verdiyse o kullanılır.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000);
    let m = ntlm_reply(&question, login, random(), now)?;
    Some(format!("{name} {}", base64_encode(&m)))
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn ntlm_reply(question: &[u8], login: &Login, client: [u8; 8], now: u64) -> Option<Vec<u8>> {
    if question.get(..12)? != b"NTLMSSP\0\x02\0\0\0" {
        return None;
    }
    let flags = u32::from_le_bytes(question.get(20..24)?.try_into().ok()?);
    let server: [u8; 8] = question.get(24..32)?.try_into().ok()?;
    let info = match question.get(40..48) {
        Some(f) => {
            let len = usize::from(u16::from_le_bytes([f[0], f[1]]));
            let at = u32::from_le_bytes([f[4], f[5], f[6], f[7]]) as usize;
            // Boş alanın konumu iletinin dışını gösterebilir.
            match len {
                0 => &[],
                _ => question.get(at..at.checked_add(len)?)?,
            }
        }
        None => &[],
    };
    let (domain, user) = login.user.split_once('\\').unwrap_or(("", &login.user));
    let key = ntlm_key(user, domain, &login.password);
    let stamp = server_time(info);
    let mut blob = vec![1u8, 1, 0, 0, 0, 0, 0, 0];
    blob.extend(stamp.unwrap_or(now).to_le_bytes());
    blob.extend(client);
    blob.extend([0u8; 4]);
    blob.extend(info);
    blob.extend([0u8; 4]);
    let mut nt = hmac_md5(&key, &[&server, &blob]).to_vec();
    nt.extend(&blob);
    // Sunucu saatini verdiyse eski (LM) yanıt boş gönderilir (MS-NLMP 3.1.5.1.2).
    let mut lm = vec![0u8; 24];
    if stamp.is_none() {
        lm[..16].copy_from_slice(&hmac_md5(&key, &[&server, &client]));
        lm[16..].copy_from_slice(&client);
    }
    let parts = [lm, nt, utf16(domain), utf16(user), Vec::new(), Vec::new()];
    let mut m = b"NTLMSSP\0\x03\0\0\0".to_vec();
    let mut at = 64u32;
    for p in &parts {
        let len = u16::try_from(p.len()).ok()?.to_le_bytes();
        m.extend(len);
        m.extend(len);
        m.extend(at.to_le_bytes());
        at += p.len() as u32;
    }
    m.extend((flags & NTLM_FLAGS | 1).to_le_bytes());
    m.extend(parts.concat());
    Some(m)
}

/// Hedef bilgisindeki sunucu saati (`MsvAvTimestamp`).
fn server_time(mut info: &[u8]) -> Option<u64> {
    while let Some(h) = info.get(..4) {
        let (id, len) = (
            u16::from_le_bytes([h[0], h[1]]),
            usize::from(u16::from_le_bytes([h[2], h[3]])),
        );
        let value = info.get(4..4 + len)?;
        match id {
            0 => return None,
            7 => return value.try_into().ok().map(u64::from_le_bytes),
            _ => info = &info[4 + len..],
        }
    }
    None
}

fn ntlm_key(user: &str, domain: &str, password: &str) -> [u8; 16] {
    let who = utf16(&format!("{}{domain}", user.to_uppercase()));
    hmac_md5(&md4(&utf16(password)), &[&who])
}

fn hmac_md5(key: &[u8; 16], parts: &[&[u8]]) -> [u8; 16] {
    let pad = |x: u8| {
        let mut p = [x; 64];
        for (a, b) in p.iter_mut().zip(key) {
            *a ^= b;
        }
        p
    };
    let mut inner = Md5::new_with_prefix(pad(0x36));
    for p in parts {
        inner.update(p);
    }
    Md5::new_with_prefix(pad(0x5c))
        .chain_update(inner.finalize())
        .finalize()
        .into()
}

/// MD4 (RFC 1320). Yalnızca NTLM'in parola özeti için: başka hiçbir yerde güvenli değildir.
fn md4(data: &[u8]) -> [u8; 16] {
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend((data.len() as u64 * 8).to_le_bytes());
    let mut s = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    const ORDER: [[usize; 16]; 3] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15],
        [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15],
    ];
    const SHIFT: [[u32; 4]; 3] = [[3, 7, 11, 19], [3, 5, 9, 13], [3, 9, 11, 15]];
    for block in m.as_chunks::<64>().0 {
        let x: Vec<u32> = block
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect();
        let old = s;
        for round in 0..3 {
            for (i, &k) in ORDER[round].iter().enumerate() {
                let [a, b, c, d] = s;
                let (f, add) = match round {
                    0 => ((b & c) | (!b & d), 0),
                    1 => ((b & c) | (b & d) | (c & d), 0x5a82_7999),
                    _ => (b ^ c ^ d, 0x6ed9_eba1u32),
                };
                let v = a
                    .wrapping_add(f)
                    .wrapping_add(x[k])
                    .wrapping_add(add)
                    .rotate_left(SHIFT[round][i % 4]);
                s = [d, v, b, c];
            }
        }
        for (a, b) in s.iter_mut().zip(old) {
            *a = a.wrapping_add(b);
        }
    }
    let mut out = [0u8; 16];
    for (o, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(s) {
        *o = v.to_le_bytes();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(values: &[&str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in values {
            h.append(WWW_AUTHENTICATE, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    /// RFC 7616 §3.9.1 örneği.
    #[test]
    fn digest_matches_the_rfc() {
        let rest = "realm=\"http-auth@example.org\", qop=\"auth, auth-int\", nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\"";
        let login = Login {
            user: "Mufasa".into(),
            password: "Circle of Life".into(),
        };
        let cnonce = "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ";
        for (algorithm, want) in [
            ("MD5", "8ca523f5e9506fed4657c9700eebdbec"),
            (
                "SHA-256",
                "753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1",
            ),
        ] {
            let h = asks(&[&format!("Digest {rest}, algorithm={algorithm}")]);
            let Some(Scheme::Digest(c)) = Scheme::offered(&h, true) else {
                panic!("tanınmadı");
            };
            let a = c.answer(&login, "/dir/index.html", 1, cnonce);
            assert!(a.contains(&format!("response=\"{want}\"")), "{a}");
            assert!(a.contains("nc=00000001") && a.contains("opaque=\"FQhe"));
        }
    }

    #[test]
    fn strongest_known_method_is_chosen() {
        let two = asks(&[
            "Digest realm=\"a, b\", nonce=\"1\", Digest realm=\"a, b\", nonce=\"2\", algorithm=SHA-256",
        ]);
        let Some(Scheme::Digest(c)) = Scheme::offered(&two, true) else {
            panic!();
        };
        assert_eq!(
            (c.realm.as_str(), c.nonce.as_str(), c.sha256),
            ("a, b", "2", true)
        );
        assert_eq!(
            Scheme::offered(&asks(&["Negotiate", "NTLM"]), true),
            Some(Scheme::Ntlm("NTLM"))
        );
        // Basic kabul eden sunucu reddettiyse parola yanlıştır; tanınmayan yöntem denenmez.
        assert_eq!(
            Scheme::offered(&asks(&["Basic realm=\"x\"", "NTLM"]), true),
            None
        );
        assert_eq!(Scheme::offered(&asks(&["Bearer"]), true), None);
        assert_eq!(
            Scheme::offered(
                &asks(&["Digest realm=\"x\", nonce=\"1\", qop=\"auth-int\""]),
                true
            ),
            None
        );
    }

    /// RFC 1320 ve MS-NLMP §4.2.4 örnekleri.
    #[test]
    fn ntlm_matches_the_specification() {
        assert_eq!(hex::encode(md4(b"")), "31d6cfe0d16ae931b73c59d7e0c089c0");
        assert_eq!(
            hex::encode(md4(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            )),
            "e33b4ddc9c38f2199c3e7b164fcc0536"
        );
        assert_eq!(
            hex::encode(ntlm_key("User", "Domain", "Password")),
            "0c868a403bfd7a93a3001ef22ef02e3f"
        );
        let mut info = vec![2u8, 0, 12, 0];
        info.extend(utf16("Domain"));
        info.extend([1u8, 0, 12, 0]);
        info.extend(utf16("Server"));
        info.extend([0u8; 4]);
        let mut q = b"NTLMSSP\0\x02\0\0\0".to_vec();
        q.extend([0u8; 8]);
        q.extend(NTLM_FLAGS.to_le_bytes());
        q.extend([0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
        q.extend([0u8; 8]);
        q.extend((info.len() as u16).to_le_bytes());
        q.extend((info.len() as u16).to_le_bytes());
        q.extend(48u32.to_le_bytes());
        q.extend(&info);
        let login = Login {
            user: "Domain\\User".into(),
            password: "Password".into(),
        };
        let m = ntlm_reply(&q, &login, [0xaa; 8], 0).unwrap();
        assert_eq!(hex::encode(&m[64..80]), "86c35097ac9cec102554764a57cccc19");
        assert_eq!(hex::encode(&m[88..104]), "68cd0ab851e51c96aabc927bebef6a1c");
        // Kısa ya da bozuk soru çökertmez.
        for n in 0..q.len() {
            let _ = ntlm_reply(&q[..n], &login, [0; 8], 0);
        }
    }
}
