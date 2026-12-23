//! Yeni protokoller: WebDAV (`PROPFIND`/`GET`), AWS S3 uyumlu (Signature V4 ve presigned URL),
//! SFTP (`sftp://` seçenek-enjeksiyon korumalı sistem köprüsü) ve SMB (`smb://`) (§13 #16).

use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use ring::hmac;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use url::Url;

/// AWS SigV4 için URI kodlama kümesi (RFC 3986 unreserved: A-Z a-z 0-9 - _ . ~).
const AWS_ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

const AWS_PATH_ENCODE: &AsciiSet = &AWS_ENCODE.remove(b'/');

// ============================================================================
// WebDAV (RFC 4918 PROPFIND + GET)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebDavEntry {
    pub href: String,
    pub url: String,
    pub name: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub content_type: Option<String>,
    pub last_modified: Option<String>,
}

/// `dav://` → `http://`, `davs://` → `https://` dönüştürür.
pub fn normalize_webdav_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("davs://") {
        Ok(format!("https://{rest}"))
    } else if let Some(rest) = trimmed.strip_prefix("dav://") {
        Ok(format!("http://{rest}"))
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Ok(trimmed.to_string())
    } else {
        Err(format!("Desteklenmeyen WebDAV adresi: {raw}"))
    }
}

fn find_tag_blocks<'a>(xml: &'a str, local_name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let lower = xml.to_ascii_lowercase();
    let needle = local_name.to_ascii_lowercase();
    let mut pos = 0usize;
    while pos < xml.len() {
        let Some(lt_rel) = lower[pos..].find('<') else {
            break;
        };
        let start = pos + lt_rel;
        if xml.as_bytes().get(start + 1) == Some(&b'/') {
            pos = start + 2;
            continue;
        }
        let Some(gt_rel) = xml[start..].find('>') else {
            break;
        };
        let tag_inner = &lower[start + 1..start + gt_rel];
        let full_name = tag_inner
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let stripped = full_name.rsplit(':').next().unwrap_or(full_name);
        if stripped != needle {
            pos = start + gt_rel + 1;
            continue;
        }
        if tag_inner.ends_with('/') {
            pos = start + gt_rel + 1;
            continue;
        }
        let body_start = start + gt_rel + 1;
        let close_exact = format!("</{full_name}>");
        let close_local = format!("</{needle}>");
        let end_rel = lower[body_start..]
            .find(&close_exact)
            .or_else(|| lower[body_start..].find(&close_local));
        let Some(er) = end_rel else { break };
        out.push(&xml[body_start..body_start + er]);
        pos = body_start + er + close_local.len();
    }
    out
}

fn first_tag_text(xml: &str, local_name: &str) -> Option<String> {
    find_tag_blocks(xml, local_name)
        .first()
        .map(|s| {
            s.trim()
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
        })
        .filter(|s| !s.is_empty())
}

/// RFC 4918 WebDAV `207 Multi-Status` XML yanıtını dosya/klasör listesine ayrıştırır.
pub fn parse_webdav_multistatus(xml: &str, base_url: &str) -> Vec<WebDavEntry> {
    let base = Url::parse(base_url).ok();
    let mut entries = Vec::new();
    for block in find_tag_blocks(xml, "response") {
        let Some(href) = first_tag_text(block, "href") else {
            continue;
        };
        let resolved = match &base {
            Some(b) => b
                .join(&href)
                .map(|u| u.to_string())
                .unwrap_or_else(|_| href.clone()),
            None => href.clone(),
        };
        let lower_block = block.to_ascii_lowercase();
        let is_dir = lower_block.contains(":collection")
            || lower_block.contains("<collection")
            || href.ends_with('/');
        // `displayname` yoksa ad adresin son parçasıdır; sunucu onu yüzde kodlu gönderir.
        let name = first_tag_text(block, "displayname").unwrap_or_else(|| {
            let last = href
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(&href);
            percent_encoding::percent_decode_str(last)
                .decode_utf8_lossy()
                .into_owned()
        });
        let size = first_tag_text(block, "getcontentlength").and_then(|s| s.parse::<u64>().ok());
        let content_type = first_tag_text(block, "getcontenttype");
        let last_modified = first_tag_text(block, "getlastmodified");
        entries.push(WebDavEntry {
            href,
            url: resolved,
            name,
            is_dir,
            size,
            content_type,
            last_modified,
        });
    }
    entries
}

/// Sunucu 401 döndü: giriş yok ya da yanlış.
pub(super) const LOGIN_REFUSED: &str = "Sunucu giriş istiyor ya da kullanıcı adı ve parolayı \
    kabul etmedi (HTTP 401). Girişi Ayarlar > Hesaplar ve site girişleri'nden ekleyin ya da düzeltin.";

/// WebDAV klasörünü `PROPFIND` (`Depth: 1`) ile listeler.
pub async fn webdav_list(
    client: &reqwest::Client,
    url: &str,
    auth_header: Option<&str>,
) -> Result<Vec<WebDavEntry>, String> {
    let norm = normalize_webdav_url(url)?;
    let method = reqwest::Method::from_bytes(b"PROPFIND").unwrap();
    let mut req = client
        .request(method, &norm)
        .header("Depth", "1")
        .header("Content-Type", "application/xml; charset=utf-8")
        .body(
            r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:displayname/><d:getcontentlength/><d:getcontenttype/><d:getlastmodified/><d:resourcetype/></d:prop></d:propfind>"#,
        );
    if let Some(a) = auth_header {
        req = req.header("Authorization", a);
    }
    let resp = req.send().await.map_err(|e| crate::download::explain(&e))?;
    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(LOGIN_REFUSED.into());
    }
    if status.as_u16() != 207 && !status.is_success() {
        return Err(format!("WebDAV sunucusu HTTP {status} döndü"));
    }
    let text = resp
        .text()
        .await
        .map_err(|e| format!("WebDAV yanıtı okunamadı: {e}"))?;
    Ok(parse_webdav_multistatus(&text, &norm))
}

/// WebDAV kaynağını indirir ve hedef dosyaya yazar.
pub async fn webdav_download_file(
    client: &reqwest::Client,
    url: &str,
    auth_header: Option<&str>,
    dest: &Path,
) -> Result<u64, String> {
    let norm = normalize_webdav_url(url)?;
    let mut req = client.get(&norm);
    if let Some(a) = auth_header {
        req = req.header("Authorization", a);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("WebDAV GET başarısız: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("WebDAV indirme hatası: HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("WebDAV gövdesi okunamadı: {e}"))?;
    let mut f = File::create(dest).map_err(|e| format!("Hedef dosya açılamadı: {e}"))?;
    f.write_all(&bytes)
        .map_err(|e| format!("Hedef dosyaya yazılamadı: {e}"))?;
    Ok(bytes.len() as u64)
}

// ============================================================================
// AWS S3 & S3-uyumlu (R2, MinIO, B2) — AWS Signature Version 4 + Presigned URL
// ============================================================================

#[derive(Debug, Clone)]
pub struct S3Config {
    /// Örn. `https://s3.eu-central-1.amazonaws.com` veya `http://127.0.0.1:9000`
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    pub session_token: Option<String>,
    /// `true`: `endpoint/bucket/key`, `false`: `bucket.host/key`
    pub path_style: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3SignedRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub signature: String,
}

/// `s3://bucket/path/to/file.bin` adresini `(bucket, key)` çiftine ayırır.
pub fn parse_s3_uri(uri: &str) -> Result<(String, String), String> {
    let rest = uri
        .trim()
        .strip_prefix("s3://")
        .ok_or_else(|| format!("Geçerli s3:// adresi değil: {uri}"))?;
    let Some((bucket, key)) = rest.split_once('/') else {
        return Err("s3:// adresinde nesne anahtarı eksik.".into());
    };
    if bucket.is_empty() || key.is_empty() {
        return Err("s3:// kova veya nesne anahtarı boş olamaz.".into());
    }
    Ok((bucket.to_string(), key.to_string()))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    let tag = hmac::sign(&k, data);
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

fn s3_signing_key(secret_key: &str, date_stamp: &str, region: &str) -> [u8; 32] {
    let k_secret = format!("AWS4{secret_key}");
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    hmac_sha256(&k_service, b"aws4_request")
}

fn s3_target_url_and_canonical_uri(
    cfg: &S3Config,
    object_key: &str,
) -> Result<(Url, String, String), String> {
    let base =
        Url::parse(cfg.endpoint.trim()).map_err(|e| format!("Geçersiz S3 uç noktası: {e}"))?;
    let key_clean = object_key.trim_start_matches('/');
    let encoded_key = utf8_percent_encode(key_clean, AWS_PATH_ENCODE).to_string();
    let encoded_bucket = utf8_percent_encode(&cfg.bucket, AWS_ENCODE).to_string();
    // Uç noktanın yol öneki korunur (ör. ters vekil arkasında `https://depo.ornek/s3`);
    // sunucu isteği bu yolla görür, imza da onu kapsar.
    let prefix = base.path().trim_end_matches('/').to_string();

    let (full_url, canonical_uri, host_hdr) = if cfg.path_style {
        let uri = format!("{prefix}/{encoded_bucket}/{encoded_key}");
        let mut u = base.clone();
        u.set_path(&uri);
        let host = match u.port() {
            Some(p) => format!("{}:{p}", u.host_str().unwrap_or("")),
            None => u.host_str().unwrap_or("").to_string(),
        };
        (u, uri, host)
    } else {
        let host_base = base
            .host_str()
            .ok_or("S3 uç noktasında ana bilgisayar adı yok")?;
        let vhost = format!("{}.{host_base}", cfg.bucket);
        let mut u = base.clone();
        u.set_host(Some(&vhost))
            .map_err(|e| format!("S3 sanal sunucu adı kurulamadı: {e}"))?;
        let uri = format!("{prefix}/{encoded_key}");
        u.set_path(&uri);
        let host = match u.port() {
            Some(p) => format!("{vhost}:{p}"),
            None => vhost,
        };
        (u, uri, host)
    };
    Ok((full_url, canonical_uri, host_hdr))
}

fn canonical_query(params: &[(String, String)]) -> String {
    let mut enc: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| {
            (
                utf8_percent_encode(k, AWS_ENCODE).to_string(),
                utf8_percent_encode(v, AWS_ENCODE).to_string(),
            )
        })
        .collect();
    enc.sort();
    enc.into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// AWS Signature Version 4 (`Authorization` başlığı) üretir.
/// `amz_datetime`: `YYYYMMDDTHHMMSSZ` (ör. `"20261211T090000Z"`).
pub fn sign_s3_v4(
    cfg: &S3Config,
    method: &str,
    object_key: &str,
    query: &[(String, String)],
    amz_datetime: &str,
) -> Result<S3SignedRequest, String> {
    if amz_datetime.len() < 16 || !amz_datetime.ends_with('Z') {
        return Err("amz_datetime `YYYYMMDDTHHMMSSZ` biçiminde olmalıdır.".into());
    }
    let date_stamp = &amz_datetime[..8];
    let (mut url, canonical_uri, host_hdr) = s3_target_url_and_canonical_uri(cfg, object_key)?;
    let canon_q = canonical_query(query);
    if !canon_q.is_empty() {
        url.set_query(Some(&canon_q));
    }

    let payload_hash = "UNSIGNED-PAYLOAD";
    let mut hdr_map = vec![
        ("host".to_string(), host_hdr.clone()),
        ("x-amz-content-sha256".to_string(), payload_hash.to_string()),
        ("x-amz-date".to_string(), amz_datetime.to_string()),
    ];
    if let Some(tok) = &cfg.session_token {
        hdr_map.push(("x-amz-security-token".to_string(), tok.clone()));
    }
    hdr_map.sort_by(|a, b| a.0.cmp(&b.0));

    let canonical_headers: String = hdr_map
        .iter()
        .map(|(k, v)| format!("{k}:{}\n", v.trim()))
        .collect();
    let signed_headers: String = hdr_map
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let canonical_req = format!(
        "{}\n{canonical_uri}\n{canon_q}\n{canonical_headers}\n{signed_headers}\n{payload_hash}",
        method.to_ascii_uppercase()
    );
    let canon_hash = hex::encode(Sha256::digest(canonical_req.as_bytes()));
    let scope = format!("{date_stamp}/{}/s3/aws4_request", cfg.region);
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_datetime}\n{scope}\n{canon_hash}");

    let signing_key = s3_signing_key(&cfg.secret_key, date_stamp, &cfg.region);
    let sig = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={sig}",
        cfg.access_key
    );

    let mut out_headers = vec![
        ("Authorization".to_string(), auth),
        ("x-amz-date".to_string(), amz_datetime.to_string()),
        ("x-amz-content-sha256".to_string(), payload_hash.to_string()),
    ];
    if let Some(tok) = &cfg.session_token {
        out_headers.push(("x-amz-security-token".to_string(), tok.clone()));
    }

    Ok(S3SignedRequest {
        url: url.to_string(),
        headers: out_headers,
        signature: sig,
    })
}

/// AWS Signature Version 4 sorgu dizgili (query-string) **Presigned GET URL** üretir.
pub fn presign_s3_get(
    cfg: &S3Config,
    object_key: &str,
    expires_secs: u64,
    amz_datetime: &str,
) -> Result<String, String> {
    if amz_datetime.len() < 16 || !amz_datetime.ends_with('Z') {
        return Err("amz_datetime `YYYYMMDDTHHMMSSZ` biçiminde olmalıdır.".into());
    }
    let expires = expires_secs.clamp(1, 604_800);
    let date_stamp = &amz_datetime[..8];
    let (mut url, canonical_uri, host_hdr) = s3_target_url_and_canonical_uri(cfg, object_key)?;
    let scope = format!("{date_stamp}/{}/s3/aws4_request", cfg.region);

    let mut params = vec![
        (
            "X-Amz-Algorithm".to_string(),
            "AWS4-HMAC-SHA256".to_string(),
        ),
        (
            "X-Amz-Credential".to_string(),
            format!("{}/{scope}", cfg.access_key),
        ),
        ("X-Amz-Date".to_string(), amz_datetime.to_string()),
        ("X-Amz-Expires".to_string(), expires.to_string()),
        ("X-Amz-SignedHeaders".to_string(), "host".to_string()),
    ];
    if let Some(tok) = &cfg.session_token {
        params.push(("X-Amz-Security-Token".to_string(), tok.clone()));
    }

    let canon_q = canonical_query(&params);
    let canonical_req =
        format!("GET\n{canonical_uri}\n{canon_q}\nhost:{host_hdr}\n\nhost\nUNSIGNED-PAYLOAD");
    let canon_hash = hex::encode(Sha256::digest(canonical_req.as_bytes()));
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_datetime}\n{scope}\n{canon_hash}");
    let signing_key = s3_signing_key(&cfg.secret_key, date_stamp, &cfg.region);
    let sig = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

    url.set_query(Some(&format!("{canon_q}&X-Amz-Signature={sig}")));
    Ok(url.to_string())
}

/// Geçerli UTC zamanını `YYYYMMDDTHHMMSSZ` biçiminde verir.
pub fn current_amz_datetime() -> String {
    jiff::Timestamp::now()
        .strftime("%Y%m%dT%H%M%SZ")
        .to_string()
}

/// S3 / S3-uyumlu nesneyi SigV4 ile imzalayıp indirir.
pub async fn s3_download_object(
    client: &reqwest::Client,
    cfg: &S3Config,
    object_key: &str,
    dest: &Path,
) -> Result<u64, String> {
    let signed = sign_s3_v4(cfg, "GET", object_key, &[], &current_amz_datetime())?;
    let mut req = client.get(&signed.url);
    for (k, v) in &signed.headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("S3 GET isteği başarısız: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("S3 sunucusu HTTP {} döndü", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("S3 gövdesi okunamadı: {e}"))?;
    let mut f = File::create(dest).map_err(|e| format!("Hedef dosya açılamadı: {e}"))?;
    f.write_all(&bytes)
        .map_err(|e| format!("Hedef dosyaya yazılamadı: {e}"))?;
    Ok(bytes.len() as u64)
}

// ============================================================================
// SFTP (`sftp://`) ve SMB (`smb://`) — Seçenek Enjeksiyon Korumalı Ayrıştırıcılar
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpTarget {
    pub user: Option<String>,
    pub host: String,
    pub port: u16,
    pub remote_path: String,
}

fn has_unsafe_cli_chars(s: &str) -> bool {
    s.is_empty()
        || s.starts_with('-')
        || s.chars()
            .any(|c| c == '\0' || c == '\r' || c == '\n' || (c as u32) < 0x20)
}

/// `sftp://[kullanici@]sunucu[:port]/uzak/yol` adresini seçenek enjeksiyonuna karşı doğrulayarak ayrıştırır.
pub fn parse_sftp_url(raw: &str) -> Result<SftpTarget, String> {
    let u = Url::parse(raw.trim()).map_err(|e| format!("Geçersiz SFTP adresi: {e}"))?;
    if u.scheme() != "sftp" {
        return Err("SFTP adresi `sftp://` ile başlamalıdır.".into());
    }
    let host = u
        .host_str()
        .ok_or("SFTP adresinde sunucu adı yok.")?
        .to_string();
    if has_unsafe_cli_chars(&host) {
        return Err("Güvensiz SFTP sunucu adı reddedildi.".into());
    }
    let user = if u.username().is_empty() {
        None
    } else {
        if has_unsafe_cli_chars(u.username()) {
            return Err("Güvensiz SFTP kullanıcı adı reddedildi.".into());
        }
        Some(u.username().to_string())
    };
    let remote_path = percent_encoding::percent_decode_str(u.path())
        .decode_utf8_lossy()
        .into_owned();
    if remote_path.is_empty()
        || remote_path == "/"
        || remote_path.contains('\0')
        || remote_path.contains('\n')
        || remote_path.contains('\r')
    {
        return Err("SFTP uzak dosya yolu geçersiz.".into());
    }
    Ok(SftpTarget {
        user,
        host,
        port: u.port().unwrap_or(22),
        remote_path,
    })
}

/// `scp` / `sftp` için kabuksuz, seçenek enjeksiyonuna karşı `--` korumalı argüman listesi üretir.
pub fn build_sftp_scp_args(
    target: &SftpTarget,
    dest: &Path,
    identity_file: Option<&Path>,
) -> Vec<String> {
    let mut args = vec![
        "-s".into(), // OpenSSH 9+ SFTP alt sistemi
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        // Bilinmeyen sunucu anahtarı kabul edilmez ve known_hosts'a yazılmaz.
        "StrictHostKeyChecking=yes".into(),
        "-P".into(),
        target.port.to_string(),
    ];
    if let Some(id) = identity_file {
        args.push("-i".into());
        args.push(id.to_string_lossy().into_owned());
    }
    let remote = match &target.user {
        Some(u) => format!("{u}@{}:{}", target.host, target.remote_path),
        None => format!("{}:{}", target.host, target.remote_path),
    };
    args.push("--".into());
    args.push(remote);
    args.push(dest.to_string_lossy().into_owned());
    args
}

/// Sistem `scp` (SFTP protokolü `-s`) ikilisini kabuksuz ve temizlenmiş ortamla çalıştırır.
pub fn sftp_download_via_system(
    target: &SftpTarget,
    dest: &Path,
    identity_file: Option<&Path>,
) -> Result<PathBuf, String> {
    let args = build_sftp_scp_args(target, dest, identity_file);
    let mut cmd = Command::new("scp");
    cmd.env_clear();
    for var in ["PATH", "HOME", "USER", "SSH_AUTH_SOCK"] {
        if let Ok(v) = std::env::var(var) {
            cmd.env(var, v);
        }
    }
    let out = cmd
        .args(&args)
        .output()
        .map_err(|e| format!("Sistem `scp`/SFTP çalıştırılamadı: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("SFTP indirme başarısız: {}", stderr.trim()));
    }
    Ok(dest.to_path_buf())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmbTarget {
    pub user: Option<String>,
    pub host: String,
    pub port: u16,
    pub share: String,
    pub rel_path: String,
}

/// `smb://[kullanici@]sunucu[:port]/paylasim/yol` adresini ayrıştırır (yol aşımı korumalı).
pub fn parse_smb_url(raw: &str) -> Result<SmbTarget, String> {
    let raw_trimmed = raw.trim();
    // WHATWG Url::parse `..` parçalarını normalleştirmeden önce ham ve çözünmüş yolda denetle.
    if let Some(after_scheme) = raw_trimmed.strip_prefix("smb://")
        && let Some((_, raw_path)) = after_scheme.split_once('/')
    {
        let raw_decoded = percent_encoding::percent_decode_str(raw_path)
            .decode_utf8_lossy()
            .into_owned();
        if raw_decoded
            .split(['/', '\\'])
            .any(|s| s == ".." || s.contains('\0'))
        {
            return Err("SMB dosya yolunda `..` geçişi reddedildi.".into());
        }
    }
    let u = Url::parse(raw_trimmed).map_err(|e| format!("Geçersiz SMB adresi: {e}"))?;
    if u.scheme() != "smb" {
        return Err("SMB adresi `smb://` ile başlamalıdır.".into());
    }
    let host = u
        .host_str()
        .ok_or("SMB adresinde sunucu adı yok.")?
        .to_string();
    if has_unsafe_cli_chars(&host) {
        return Err("Güvensiz SMB sunucu adı reddedildi.".into());
    }
    let user = if u.username().is_empty() {
        None
    } else {
        if has_unsafe_cli_chars(u.username()) {
            return Err("Güvensiz SMB kullanıcı adı reddedildi.".into());
        }
        Some(u.username().to_string())
    };
    let decoded = percent_encoding::percent_decode_str(u.path())
        .decode_utf8_lossy()
        .into_owned();
    let mut segs = decoded.trim_start_matches('/').splitn(2, '/');
    let share = segs.next().unwrap_or("").to_string();
    let rel_path = segs.next().unwrap_or("").to_string();
    if share.is_empty() || rel_path.is_empty() {
        return Err("SMB adresinde paylaşım adı ve dosya yolu gereklidir.".into());
    }
    if rel_path
        .split(['/', '\\'])
        .any(|s| s == ".." || s.contains('\0'))
    {
        return Err("SMB dosya yolunda `..` geçişi reddedildi.".into());
    }
    Ok(SmbTarget {
        user,
        host,
        port: u.port().unwrap_or(445),
        share,
        rel_path,
    })
}
