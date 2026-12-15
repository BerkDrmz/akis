//! N01: Uzaktan kontrol sunucusunun kendinden imzalı TLS sertifikası (ECDSA P-256).
//!
//! Sertifika `ring` ile elle DER olarak kurulur (ek bağımlılık yok). Telefon ve diğer Akış
//! cihazları onu bir sertifika yetkilisine değil, eşleştirmede gördükleri SHA-256 parmak izine
//! sabitler; QR kod bu parmak izini taşır.

use ring::rand::{SecureRandom as _, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair as _};

const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];

fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let n = content.len();
    if n < 0x80 {
        out.push(n as u8);
    } else {
        let bytes: Vec<u8> = n
            .to_be_bytes()
            .into_iter()
            .skip_while(|b| *b == 0)
            .collect();
        out.push(0x80 | bytes.len() as u8);
        out.extend_from_slice(&bytes);
    }
    out.extend_from_slice(content);
    out
}

fn seq(parts: &[&[u8]]) -> Vec<u8> {
    tlv(0x30, &parts.concat())
}

/// Kendinden imzalı sertifika üretir: `(sertifika DER, PKCS#8 özel anahtar)`.
pub(crate) fn self_signed_p256(common_name: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng)
        .map_err(|_| "TLS anahtarı üretilemedi.".to_string())?;
    let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
        .map_err(|_| "TLS anahtarı okunamadı.".to_string())?;

    let mut serial = [0u8; 16];
    rng.fill(&mut serial)
        .map_err(|_| "Rastgele sayı üretilemedi.".to_string())?;
    // Pozitif ve en kısa biçimde (ilk bayt 0x40..=0x7f).
    serial[0] = (serial[0] & 0x3f) | 0x40;

    let alg = seq(&[&tlv(0x06, OID_ECDSA_SHA256)]);
    let cn: String = common_name.chars().take(64).collect();
    let name = seq(&[&tlv(
        0x31,
        &seq(&[&tlv(0x06, OID_COMMON_NAME), &tlv(0x0c, cn.as_bytes())]),
    )]);
    let validity = seq(&[&tlv(0x17, b"250101000000Z"), &tlv(0x17, b"491231235959Z")]);
    let mut point = vec![0u8];
    point.extend_from_slice(key.public_key().as_ref());
    let spki = seq(&[
        &seq(&[&tlv(0x06, OID_EC_PUBLIC_KEY), &tlv(0x06, OID_P256)]),
        &tlv(0x03, &point),
    ]);
    let version = tlv(0xa0, &tlv(0x02, &[0x02]));
    let tbs = seq(&[
        &version,
        &tlv(0x02, &serial),
        &alg,
        &name,
        &validity,
        &name,
        &spki,
    ]);
    let sig = key
        .sign(&rng, &tbs)
        .map_err(|_| "Sertifika imzalanamadı.".to_string())?;
    let mut sig_bits = vec![0u8];
    sig_bits.extend_from_slice(sig.as_ref());
    let cert = seq(&[&tbs, &alg, &tlv(0x03, &sig_bits)]);
    Ok((cert, pkcs8.as_ref().to_vec()))
}

/// SHA-256 parmak izinin gösterim biçimi: `AB:CD:…` (64 onaltılık karakter, iki noktalı).
pub(crate) fn display_fingerprint(cert_der: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    Sha256::digest(cert_der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Sunucu TLS ayarı (ring sağlayıcısı, TLS 1.2 ve 1.3).
pub(crate) fn server_config(
    cert_der: &[u8],
    pkcs8: &[u8],
) -> Result<std::sync::Arc<rustls::ServerConfig>, String> {
    #[allow(deprecated)] // reqwest de ring sağlayıcısını kullanır; aynısı.
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from(cert_der.to_vec())],
            rustls::pki_types::PrivateKeyDer::Pkcs8(pkcs8.to_vec().into()),
        )
        .map_err(|e| format!("TLS sertifikası kullanılamadı: {e}"))?;
    Ok(std::sync::Arc::new(cfg))
}
