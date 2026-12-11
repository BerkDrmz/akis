//! WASM eklenti sistemi çekirdeği (§7, §13 #29):
//! - WebAssembly Core & Component Model ikili biçim ve dışa aktarım (`export`) doğrulayıcı
//! - Yetenek tabanlı izin modeli (`http:fetch(host listesi)`, `fs:none`, `notify`...)
//! - Ed25519 imzalı eklenti kataloğu doğrulama (`ring::signature::ED25519`)
//! - Sürüm sabitleme, önceki sürüme geri alma (rollback) ve 3 yerleşik örnek eklenti

use std::collections::HashMap;

use ring::signature::{ED25519, Ed25519KeyPair, KeyPair as _, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use url::Url;

use super::cnl::is_public_ip;
pub use super::wasm_vm::{
    DEFAULT_WASM_FUEL, MAX_WASM_PAGES, WASM_PAGE_SIZE, WasmExecResult, WasmSandbox, WasmTrap,
    execute_wasm_plugin, run_wasm_url_rewriter,
};
use super::{Manager, ManagerError, now_ms};

const PLUGINS_KEY: &str = "installed_plugins";
const MAX_WASM_BYTES: usize = 16 * 1024 * 1024;
const WASM_MAGIC: &[u8; 4] = b"\0asm";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    SiteResolver,
    PipelineStep,
    NotifyChannel,
    Importer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cap", rename_all = "snake_case")]
pub enum PluginCapability {
    HttpFetch { hosts: Vec<String> },
    FsNone,
    FsReadOutput,
    Notify,
    ReadMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: PluginKind,
    pub capabilities: Vec<PluginCapability>,
    pub wasm_sha256: String,
    pub entry_export: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedPluginEnvelope {
    pub manifest: PluginManifest,
    pub signer_public_key_hex: String,
    pub signature_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmModuleInfo {
    pub is_component: bool,
    pub version: u32,
    pub size_bytes: usize,
    pub sha256: String,
    pub exports: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub enabled: bool,
    pub pinned_version: Option<String>,
    pub previous_manifest: Option<PluginManifest>,
    pub signer_public_key_hex: String,
    pub installed_at: i64,
}

fn read_uleb128(data: &[u8], pos: &mut usize) -> Result<u32, String> {
    let mut result = 0u32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let &b = data.get(*pos).ok_or("WASM LEB128 beklenmedik son")?;
        *pos += 1;
        result |= u32::from(b & 0x7F) << shift;
        if (b & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
    }
    Err("WASM LEB128 taşması".into())
}

/// WebAssembly Core (sürüm 1) veya Component Model ikilisini ayrıştırıp doğrular, `export` adlarını çıkarır.
pub fn inspect_wasm_module(bytes: &[u8]) -> Result<WasmModuleInfo, String> {
    if bytes.len() > MAX_WASM_BYTES {
        return Err("WASM eklentisi 16 MiB üst sınırını aşıyor.".into());
    }
    if bytes.len() < 8 || &bytes[..4] != WASM_MAGIC {
        return Err("Geçersiz WebAssembly ikili başlığı (`\\0asm` yok).".into());
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    // Core modül: 0x00000001; Component Model: layer 0x01, sürüm 0x000d (0x0001_000d).
    let is_component = match version {
        1 => false,
        0x0001_000d => true,
        other => return Err(format!("Desteklenmeyen WASM sürümü: 0x{other:08x}")),
    };

    let mut exports = Vec::new();
    let mut pos = 8usize;
    while pos < bytes.len() {
        let sec_id = bytes[pos];
        pos += 1;
        let sec_len = read_uleb128(bytes, &mut pos)? as usize;
        if pos + sec_len > bytes.len() {
            return Err("WASM bölüm uzunluğu dosya sonunu aşıyor.".into());
        }
        let sec_end = pos + sec_len;
        // Core Export bölümü (id = 7)
        if !is_component && sec_id == 7 {
            let mut cur = pos;
            let count = read_uleb128(bytes, &mut cur)?;
            for _ in 0..count {
                let name_len = read_uleb128(bytes, &mut cur)? as usize;
                if cur + name_len + 1 > sec_end {
                    return Err("WASM export girdisi bozuk.".into());
                }
                let name = std::str::from_utf8(&bytes[cur..cur + name_len])
                    .map_err(|_| "WASM export adı geçersiz UTF-8")?
                    .to_string();
                cur += name_len;
                let _kind = bytes[cur];
                cur += 1;
                let _idx = read_uleb128(bytes, &mut cur)?;
                exports.push(name);
            }
        }
        pos = sec_end;
    }

    Ok(WasmModuleInfo {
        is_component,
        version,
        size_bytes: bytes.len(),
        sha256: hex::encode(Sha256::digest(bytes)),
        exports,
    })
}

/// Test ve katalog aracı için tek bir boş işlev dışa aktaran geçerli minimal WASM ikilisi üretir.
pub fn build_minimal_wasm_with_export(export_name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(WASM_MAGIC);
    out.extend_from_slice(&1u32.to_le_bytes());
    // Section 1 (Type): 1 func type () -> ()
    out.extend_from_slice(&[1, 4, 1, 0x60, 0, 0]);
    // Section 3 (Function): 1 func with type 0
    out.extend_from_slice(&[3, 2, 1, 0]);
    // Section 7 (Export): 1 func export
    let nb = export_name.as_bytes();
    let mut exp_body = Vec::new();
    exp_body.push(1); // count = 1
    exp_body.push(nb.len() as u8);
    exp_body.extend_from_slice(nb);
    exp_body.push(0x00); // kind = func
    exp_body.push(0x00); // index = 0
    out.push(7);
    out.push(exp_body.len() as u8);
    out.extend_from_slice(&exp_body);
    // Section 10 (Code): 1 empty body
    out.extend_from_slice(&[10, 4, 1, 2, 0, 0x0b]);
    out
}

/// Manifesti Ed25519 anahtar çiftiyle imzalar.
pub fn sign_plugin_manifest(
    manifest: PluginManifest,
    keypair: &Ed25519KeyPair,
) -> Result<SignedPluginEnvelope, String> {
    let canonical = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
    let sig = keypair.sign(&canonical);
    Ok(SignedPluginEnvelope {
        manifest,
        signer_public_key_hex: hex::encode(keypair.public_key().as_ref()),
        signature_hex: hex::encode(sig.as_ref()),
    })
}

/// İmzalı eklenti zarfını güvenilir Ed25519 genel anahtar listesine ve WASM SHA-256 özetine göre doğrular.
pub fn verify_signed_plugin(
    envelope: &SignedPluginEnvelope,
    wasm_bytes: &[u8],
    trusted_pubkeys_hex: &[String],
) -> Result<WasmModuleInfo, String> {
    let pk_hex = envelope.signer_public_key_hex.trim().to_ascii_lowercase();
    if !trusted_pubkeys_hex
        .iter()
        .any(|t| t.trim().eq_ignore_ascii_case(&pk_hex))
    {
        return Err("Eklenti imzacısı güvenilir katalog anahtarları arasında değil.".into());
    }
    let pk_bytes = hex::decode(&pk_hex).map_err(|_| "Geçersiz genel anahtar hex biçimi.")?;
    let sig_bytes =
        hex::decode(envelope.signature_hex.trim()).map_err(|_| "Geçersiz imza hex biçimi.")?;
    let canonical = serde_json::to_vec(&envelope.manifest).map_err(|e| e.to_string())?;
    UnparsedPublicKey::new(&ED25519, &pk_bytes)
        .verify(&canonical, &sig_bytes)
        .map_err(|_| "Eklenti Ed25519 imzası doğrulanamadı (kurcalanmış manifest).".to_string())?;

    let info = inspect_wasm_module(wasm_bytes)?;
    if !info
        .sha256
        .eq_ignore_ascii_case(envelope.manifest.wasm_sha256.trim())
    {
        return Err("WASM ikilisi manifestteki SHA-256 özetiyle uyuşmuyor.".into());
    }
    if !info.is_component && !info.exports.contains(&envelope.manifest.entry_export) {
        return Err(format!(
            "WASM modülü beklenen `{}` giriş işlevini dışa aktarmıyor.",
            envelope.manifest.entry_export
        ));
    }
    Ok(info)
}

/// Yetenek tabanlı ağ izin denetimi (§7): eklenti yalnızca manifestte onaylı HTTPS alan adlarına erişebilir.
pub fn enforce_http_capability(manifest: &PluginManifest, target_url: &str) -> Result<(), String> {
    let u = Url::parse(target_url).map_err(|e| format!("Geçersiz eklenti URL'si: {e}"))?;
    if u.scheme() != "https" {
        return Err("Eklentiler yalnızca HTTPS adreslerine erişebilir.".into());
    }
    let host = u
        .host_str()
        .ok_or("URL'de sunucu adı yok.")?
        .to_ascii_lowercase();
    if host == "localhost"
        || host.ends_with(".local")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| !is_public_ip(ip))
    {
        return Err("Eklenti yerel ağ / loopback adresine erişemez (SSRF koruması).".into());
    }
    for cap in &manifest.capabilities {
        if let PluginCapability::HttpFetch { hosts } = cap {
            for allowed in hosts {
                let pat = allowed.trim().to_ascii_lowercase();
                if pat == host {
                    return Ok(());
                }
                if let Some(suffix) = pat.strip_prefix("*.")
                    && (host == suffix || host.ends_with(&format!(".{suffix}")))
                {
                    return Ok(());
                }
            }
        }
    }
    Err(format!(
        "`{}` eklentisinin `{host}` sunucusuna erişim yetkisi yok.",
        manifest.id
    ))
}

/// Örnek site çözücü eklentisi: `ipfs://<cid>[/yol]` adresini güvenilir HTTPS geçidine çevirir.
pub fn resolve_ipfs_reference(uri: &str, gateway: &str) -> Result<String, String> {
    let rest = uri
        .trim()
        .strip_prefix("ipfs://")
        .ok_or("Geçerli `ipfs://` adresi değil.")?;
    let cid = rest.split('/').next().unwrap_or("");
    if cid.len() < 10
        || !cid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Geçersiz IPFS CID.".into());
    }
    let base = gateway.trim_end_matches('/');
    Ok(format!("{base}/ipfs/{rest}"))
}

/// §7 / M5: 3 örnek eklenti manifesti (site çözücü / IPFS, işlem hattı adımı, bildirim kanalı) ve WASM ikilileri.
pub fn reference_plugins() -> Vec<(PluginManifest, Vec<u8>)> {
    let items = [
        (
            "akis.ipfs-resolver",
            "IPFS Ağ Geçidi Çözücü",
            "1.0.0",
            PluginKind::SiteResolver,
            vec![
                PluginCapability::HttpFetch {
                    hosts: vec!["ipfs.io".into(), "*.dweb.link".into()],
                },
                PluginCapability::FsNone,
            ],
            "resolve_url",
            "ipfs:// bağlantılarını güvenli HTTPS IPFS ağ geçitlerine çevirir.",
        ),
        (
            "akis.media-tagger",
            "Medya Etiketleyici",
            "1.0.0",
            PluginKind::PipelineStep,
            vec![
                PluginCapability::FsReadOutput,
                PluginCapability::ReadMetadata,
            ],
            "on_download_done",
            "İndirilen medya dosyalarına kaynak üst verisini işler.",
        ),
        (
            "akis.matrix-notify",
            "Matrix Bildirim Kanalı",
            "1.0.0",
            PluginKind::NotifyChannel,
            vec![
                PluginCapability::HttpFetch {
                    hosts: vec!["matrix.org".into()],
                },
                PluginCapability::Notify,
            ],
            "send_notice",
            "Tamamlanan indirmeleri Matrix odasına bildirir.",
        ),
    ];

    items
        .into_iter()
        .map(|(id, name, version, kind, capabilities, entry, desc)| {
            let wasm = build_minimal_wasm_with_export(entry);
            let sha = hex::encode(Sha256::digest(&wasm));
            let manifest = PluginManifest {
                id: id.into(),
                name: name.into(),
                version: version.into(),
                kind,
                capabilities,
                wasm_sha256: sha,
                entry_export: entry.into(),
                description: desc.into(),
            };
            (manifest, wasm)
        })
        .collect()
}

impl Manager {
    pub fn installed_plugins(&self) -> Vec<InstalledPlugin> {
        let mut list: Vec<InstalledPlugin> = self
            .store
            .setting::<HashMap<String, InstalledPlugin>>(PLUGINS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
            .into_values()
            .collect();
        list.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        list
    }

    /// İmzalı bir WASM eklentisini doğrular, sürüm sabitleme denetimi yapar ve kurar/günceller.
    pub fn install_signed_plugin(
        &self,
        envelope: &SignedPluginEnvelope,
        wasm_bytes: &[u8],
        trusted_pubkeys_hex: &[String],
    ) -> Result<InstalledPlugin, ManagerError> {
        verify_signed_plugin(envelope, wasm_bytes, trusted_pubkeys_hex)
            .map_err(ManagerError::Refused)?;
        let mut map = self
            .store
            .setting::<HashMap<String, InstalledPlugin>>(PLUGINS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();

        let id = envelope.manifest.id.clone();
        let prev = map.get(&id).cloned();
        if let Some(ref existing) = prev
            && let Some(ref pinned) = existing.pinned_version
            && pinned != &envelope.manifest.version
        {
            return Err(ManagerError::Refused(format!(
                "`{id}` eklentisi {pinned} sürümüne sabitlenmiş; {} sürümü kurulmadı.",
                envelope.manifest.version
            )));
        }

        let record = InstalledPlugin {
            manifest: envelope.manifest.clone(),
            enabled: prev.as_ref().map(|p| p.enabled).unwrap_or(true),
            pinned_version: prev.as_ref().and_then(|p| p.pinned_version.clone()),
            previous_manifest: prev.map(|p| p.manifest),
            signer_public_key_hex: envelope.signer_public_key_hex.clone(),
            installed_at: now_ms(),
        };
        map.insert(id, record.clone());
        self.store.set_setting(PLUGINS_KEY, &map)?;
        Ok(record)
    }

    /// Eklentiyi belirli bir sürüme sabitler (`None` ile sabitlemeyi kaldırır).
    pub fn pin_plugin_version(
        &self,
        id: &str,
        version: Option<String>,
    ) -> Result<InstalledPlugin, ManagerError> {
        let mut map = self
            .store
            .setting::<HashMap<String, InstalledPlugin>>(PLUGINS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        let p = map
            .get_mut(id)
            .ok_or_else(|| ManagerError::Refused("Eklenti bulunamadı.".into()))?;
        p.pinned_version = version;
        let out = p.clone();
        self.store.set_setting(PLUGINS_KEY, &map)?;
        Ok(out)
    }

    /// Eklentiyi önceki sürümüne geri alır (rollback).
    pub fn rollback_plugin(&self, id: &str) -> Result<InstalledPlugin, ManagerError> {
        let mut map = self
            .store
            .setting::<HashMap<String, InstalledPlugin>>(PLUGINS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        let p = map
            .get_mut(id)
            .ok_or_else(|| ManagerError::Refused("Eklenti bulunamadı.".into()))?;
        let prev = p
            .previous_manifest
            .take()
            .ok_or_else(|| ManagerError::Refused("Geri alınacak önceki sürüm yok.".into()))?;
        p.manifest = prev;
        p.installed_at = now_ms();
        let out = p.clone();
        self.store.set_setting(PLUGINS_KEY, &map)?;
        Ok(out)
    }
}
