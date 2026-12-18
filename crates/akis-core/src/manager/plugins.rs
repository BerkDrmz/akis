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
const TRUSTED_KEYS_KEY: &str = "plugin_trusted_keys";
/// SHA-256 → onaltılık WASM ikilisi; kurulu ve bir önceki sürümler (geri alma için).
const PLUGIN_BLOBS_KEY: &str = "plugin_wasm_blobs";
const MAX_WASM_BYTES: usize = 16 * 1024 * 1024;
/// Kurulabilir eklentinin üst sınırı (veritabanında onaltılık saklanır).
pub const MAX_INSTALL_WASM_BYTES: usize = 4 * 1024 * 1024;
/// Tek dosyalık imzalı eklenti paketinin uzantısı ve biçim etiketi.
pub const PLUGIN_BUNDLE_EXT: &str = "akisplugin";
pub const PLUGIN_BUNDLE_FORMAT: &str = "akis-plugin/1";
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
    /// İçe aktarıcı eklentinin okuduğu liste dosyası uzantıları (`csv`, `semi`; noktasız, küçük
    /// harf). Boşsa yazılmaz: eski imzalı manifestlerin JSON'u ve imzası değişmez.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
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

/// Kullanıcının güvendiği eklenti imzacısı (Ed25519 genel anahtarı).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedPluginKey {
    pub public_key_hex: String,
    pub label: String,
    pub added_at: i64,
}

/// Tek dosyalık imzalı eklenti paketi (`.akisplugin`): imzalı manifest + WASM ikilisi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginBundle {
    pub format: String,
    #[serde(flatten)]
    pub envelope: SignedPluginEnvelope,
    pub wasm_hex: String,
}

/// Kurmadan önce gösterilecek paket özeti: ne yapar, kim imzaladı, imzacıya güveniliyor mu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginBundleInfo {
    pub manifest: PluginManifest,
    pub signer_public_key_hex: String,
    pub signer_trusted: bool,
    pub signer_label: Option<String>,
    pub wasm_size: usize,
    /// Bu sürümle kurulu sürüm (varsa).
    pub installed_version: Option<String>,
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
            let wasm = if kind == PluginKind::SiteResolver {
                example_ipfs_resolver_wasm()
            } else {
                build_minimal_wasm_with_export(entry)
            };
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
                extensions: Vec::new(),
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
        if wasm_bytes.len() > MAX_INSTALL_WASM_BYTES {
            return Err(ManagerError::Refused(
                "Eklenti 4 MiB kurulum sınırını aşıyor.".into(),
            ));
        }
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
        let mut blobs = self.plugin_blobs();
        blobs.insert(
            envelope.manifest.wasm_sha256.to_ascii_lowercase(),
            hex::encode(wasm_bytes),
        );
        self.save_plugins(&map, blobs)?;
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
        self.save_plugins(&map, self.plugin_blobs())?;
        Ok(out)
    }

    fn plugin_map(&self) -> HashMap<String, InstalledPlugin> {
        self.store
            .setting::<HashMap<String, InstalledPlugin>>(PLUGINS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn plugin_blobs(&self) -> HashMap<String, String> {
        self.store
            .setting::<HashMap<String, String>>(PLUGIN_BLOBS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Eklenti listesini yazar; artık hiçbir kurulu ya da önceki sürümün kullanmadığı
    /// WASM ikililerini atar.
    fn save_plugins(
        &self,
        map: &HashMap<String, InstalledPlugin>,
        mut blobs: HashMap<String, String>,
    ) -> Result<(), ManagerError> {
        let used: std::collections::HashSet<String> = map
            .values()
            .flat_map(|p| {
                std::iter::once(&p.manifest)
                    .chain(p.previous_manifest.as_ref())
                    .map(|m| m.wasm_sha256.to_ascii_lowercase())
            })
            .collect();
        blobs.retain(|k, _| used.contains(k));
        self.store.set_setting(PLUGIN_BLOBS_KEY, &blobs)?;
        self.store.set_setting(PLUGINS_KEY, map)?;
        Ok(())
    }

    pub fn trusted_plugin_keys(&self) -> Vec<TrustedPluginKey> {
        self.store
            .setting::<Vec<TrustedPluginKey>>(TRUSTED_KEYS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Bir eklenti imzacısına güvenir (32 baytlık Ed25519 genel anahtarı, onaltılık).
    pub fn trust_plugin_key(
        &self,
        public_key_hex: &str,
        label: &str,
    ) -> Result<TrustedPluginKey, ManagerError> {
        let hex_key = public_key_hex.trim().to_ascii_lowercase();
        if hex::decode(&hex_key).map(|b| b.len()) != Ok(32) {
            return Err(ManagerError::Refused(
                "İmzacı anahtarı 64 onaltılık karakterlik bir Ed25519 genel anahtarı olmalı."
                    .into(),
            ));
        }
        let label = label.trim();
        let mut keys = self.trusted_plugin_keys();
        keys.retain(|k| k.public_key_hex != hex_key);
        let key = TrustedPluginKey {
            public_key_hex: hex_key,
            label: if label.is_empty() {
                "İsimsiz imzacı".into()
            } else {
                label.chars().take(80).collect()
            },
            added_at: now_ms(),
        };
        keys.push(key.clone());
        self.store.set_setting(TRUSTED_KEYS_KEY, &keys)?;
        Ok(key)
    }

    /// İmzacıya güveni kaldırır; onun imzaladığı eklentiler kurulu kalır ama çalışmaz.
    pub fn untrust_plugin_key(&self, public_key_hex: &str) -> Result<(), ManagerError> {
        let hex_key = public_key_hex.trim().to_ascii_lowercase();
        let mut keys = self.trusted_plugin_keys();
        let before = keys.len();
        keys.retain(|k| k.public_key_hex != hex_key);
        if keys.len() == before {
            return Err(ManagerError::Refused(
                "Bu imzacı güvenilenler listesinde yok.".into(),
            ));
        }
        self.store.set_setting(TRUSTED_KEYS_KEY, &keys)?;
        Ok(())
    }

    /// `.akisplugin` paketini kurmadan inceler (imza ve özet denetlenir, güven aranmaz).
    pub fn inspect_plugin_bundle(&self, bytes: &[u8]) -> Result<PluginBundleInfo, ManagerError> {
        let (env, wasm) = parse_plugin_bundle(bytes).map_err(ManagerError::Refused)?;
        let signer = env.signer_public_key_hex.trim().to_ascii_lowercase();
        // İmzanın kendisi ve özet: imzacının kendi anahtarıyla doğrulanır.
        verify_signed_plugin(&env, &wasm, std::slice::from_ref(&signer))
            .map_err(ManagerError::Refused)?;
        check_installable_kind(&env.manifest)?;
        let trusted = self
            .trusted_plugin_keys()
            .into_iter()
            .find(|k| k.public_key_hex == signer);
        Ok(PluginBundleInfo {
            installed_version: self
                .plugin_map()
                .get(&env.manifest.id)
                .map(|p| p.manifest.version.clone()),
            manifest: env.manifest,
            signer_public_key_hex: signer,
            signer_trusted: trusted.is_some(),
            signer_label: trusted.map(|k| k.label),
            wasm_size: wasm.len(),
        })
    }

    /// `.akisplugin` paketini yalnızca güvenilen bir imzacı imzaladıysa kurar.
    pub fn install_plugin_bundle(&self, bytes: &[u8]) -> Result<InstalledPlugin, ManagerError> {
        let (env, wasm) = parse_plugin_bundle(bytes).map_err(ManagerError::Refused)?;
        check_installable_kind(&env.manifest)?;
        let trusted: Vec<String> = self
            .trusted_plugin_keys()
            .into_iter()
            .map(|k| k.public_key_hex)
            .collect();
        let signer = env.signer_public_key_hex.trim().to_ascii_lowercase();
        if !trusted.contains(&signer) {
            return Err(ManagerError::Refused(format!(
                "Eklentinin imzacısı güvenilir değil (anahtar {signer}). Yazarını tanıyorsanız \
                 önce bu anahtara güvenin: Eklentiler penceresi ya da `akis plugins trust ANAHTAR`."
            )));
        }
        self.install_signed_plugin(&env, &wasm, &trusted)
    }

    pub fn uninstall_plugin(&self, id: &str) -> Result<(), ManagerError> {
        let mut map = self.plugin_map();
        map.remove(id)
            .ok_or_else(|| ManagerError::Refused("Eklenti bulunamadı.".into()))?;
        self.save_plugins(&map, self.plugin_blobs())
    }

    pub fn set_plugin_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<InstalledPlugin, ManagerError> {
        let mut map = self.plugin_map();
        let p = map
            .get_mut(id)
            .ok_or_else(|| ManagerError::Refused("Eklenti bulunamadı.".into()))?;
        p.enabled = enabled;
        let out = p.clone();
        self.store.set_setting(PLUGINS_KEY, &map)?;
        Ok(out)
    }

    /// Akış'ın tanımadığı bir şemayı açık, imzacısı hâlâ güvenilen site çözücü eklentilerine
    /// sorar. Eklenti `0` uzunluk dönerse bağlantı onun değildir. Çıkan adres HTTPS olmalı ve
    /// eklentinin izinli sunucularından birine gitmeli.
    pub(crate) fn resolve_with_plugins(&self, url: &str) -> Result<Option<String>, ManagerError> {
        let resolvers = self.usable_plugins(PluginKind::SiteResolver);
        if resolvers.is_empty() {
            return Ok(None);
        }
        let mut failure = None;
        for p in resolvers {
            let id = &p.manifest.id;
            match self.run_plugin_text(&p, url) {
                Ok(out) if out.is_empty() || out == url => {}
                Ok(out) => {
                    enforce_http_capability(&p.manifest, &out)
                        .map_err(|e| ManagerError::Refused(format!("`{id}` eklentisi: {e}")))?;
                    return Ok(Some(out));
                }
                Err(e) => failure = Some(e),
            }
        }
        failure.map_or(Ok(None), |e| Err(ManagerError::Refused(e)))
    }

    /// Açık ve imzacısı hâlâ güvenilen, bu türdeki eklentiler.
    fn usable_plugins(&self, kind: PluginKind) -> Vec<InstalledPlugin> {
        let trusted: std::collections::HashSet<String> = self
            .trusted_plugin_keys()
            .into_iter()
            .map(|k| k.public_key_hex.to_ascii_lowercase())
            .collect();
        self.installed_plugins()
            .into_iter()
            .filter(|p| {
                p.enabled
                    && p.manifest.kind == kind
                    && trusted.contains(&p.signer_public_key_hex.to_ascii_lowercase())
            })
            .collect()
    }

    /// Eklentiyi sanal alanda çalıştırır: `input` belleğin başına yazılır, çıktı UTF-8 metin.
    /// Eklentinin dosyaya ve ağa erişimi yoktur; sonsuz döngü yakıt sınırıyla durur.
    fn run_plugin_text(&self, p: &InstalledPlugin, input: &str) -> Result<String, String> {
        let id = &p.manifest.id;
        let sha = p.manifest.wasm_sha256.to_ascii_lowercase();
        let wasm = self
            .plugin_blobs()
            .get(&sha)
            .and_then(|h| hex::decode(h).ok())
            .filter(|w| hex::encode(Sha256::digest(w)) == sha)
            .ok_or_else(|| {
                format!("`{id}` eklentisinin ikilisi eksik ya da bozuk; yeniden kurun.")
            })?;
        match run_wasm_url_rewriter(&wasm, &p.manifest, input, DEFAULT_WASM_FUEL) {
            Ok((out, _)) => Ok(out),
            Err(WasmTrap::MemoryOutOfBounds) if !input.is_empty() => Err(format!(
                "`{id}` eklentisi: girdi eklentinin belleğine sığmadı ya da eklenti belleğin dışına çıktı."
            )),
            Err(trap) => Err(format!("`{id}` eklentisi durduruldu: {trap}")),
        }
    }

    /// Liste dosyasını okur (A12, #29): uzantısını bildiren içe aktarıcı eklenti varsa dosya
    /// ona verilir ve döndürdüğü metindeki bağlantılar alınır; yoksa `.ef2` ya da düz metin.
    /// Eklentinin çıktısı da düz metin gibi ayıklanır: yalnızca desteklenen bağlantılar geçer.
    pub fn read_list_file(
        &self,
        path: &std::path::Path,
    ) -> Result<super::ImportedList, ManagerError> {
        let bytes = std::fs::read(path)
            .map_err(|e| ManagerError::Refused(format!("{}: {e}", path.display())))?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let importer = (!ext.is_empty())
            .then(|| {
                self.usable_plugins(PluginKind::Importer)
                    .into_iter()
                    .find(|p| p.manifest.extensions.contains(&ext))
            })
            .flatten();
        let Some(p) = importer else {
            return Ok(crate::read_list(&bytes));
        };
        let text = crate::ef2::decode_text(&bytes);
        let out = self
            .run_plugin_text(&p, &text)
            .map_err(ManagerError::Refused)?;
        let x = crate::links::extract(&out);
        Ok(super::ImportedList {
            entries: x
                .links
                .into_iter()
                .map(|url| crate::ef2::ListEntry {
                    url,
                    ..Default::default()
                })
                .collect(),
            unsupported: x.unsupported,
        })
    }

    /// Açık içe aktarıcı eklentilerin okuduğu uzantılar (dosya seçicide gösterilir).
    pub fn importer_extensions(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .usable_plugins(PluginKind::Importer)
            .into_iter()
            .flat_map(|p| p.manifest.extensions)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// İşlem hattı eklentisinin önerdiği dosya adı (#29). Eklentiye yalnızca şimdiki ad verilir
    /// (adres, klasör ya da içerik verilmez); boş ya da aynı ad dönerse `None`. Çıktı güvenli bir
    /// dosya adına çevrilir: klasör ayırıcısı ve `..` geçmez.
    pub(crate) fn plugin_rename(&self, id: &str, name: &str) -> Result<Option<String>, String> {
        let p = self
            .usable_plugins(PluginKind::PipelineStep)
            .into_iter()
            .find(|p| p.manifest.id == id)
            .ok_or_else(|| {
                format!("`{id}` işlem hattı eklentisi kurulu değil, kapalı ya da imzacısına artık güvenilmiyor.")
            })?;
        let out = self.run_plugin_text(&p, name)?;
        let out = out.trim();
        if out.is_empty() || out == name {
            return Ok(None);
        }
        crate::name::sanitize(out)
            .filter(|n| n != name)
            .map(Some)
            .ok_or_else(|| format!("`{id}` eklentisi geçersiz bir ad döndürdü."))
    }
}

/// Çalışmayacak bir eklenti kurulmaz: site çözücü, içe aktarıcı (uzantı bildirmeli) ve işlem
/// hattı eklentileri bağlı; bildirim eklentisi ağa erişemeyeceği için desteklenmez.
fn check_installable_kind(m: &PluginManifest) -> Result<(), ManagerError> {
    match m.kind {
        PluginKind::SiteResolver | PluginKind::PipelineStep => Ok(()),
        PluginKind::Importer if m.extensions.is_empty() => Err(ManagerError::Refused(format!(
            "`{}` içe aktarıcı eklentisi hangi dosya uzantılarını okuduğunu bildirmiyor (`extensions`).",
            m.id
        ))),
        PluginKind::Importer => Ok(()),
        PluginKind::NotifyChannel => Err(ManagerError::Refused(format!(
            "`{}` bir bildirim eklentisi; eklentiler ağa erişemediği için bildirim eklentileri desteklenmiyor. Bildirim için Ayarlar → Bildirim kanalları.",
            m.id
        ))),
    }
}

/// Manifest alanlarının biçimi: kimlik küçük harf, rakam, `.`, `-`, `_`; ad ve sürüm dolu;
/// uzantılar noktasız, küçük harf ve rakam (en çok 12 karakter).
pub fn validate_manifest(m: &PluginManifest) -> Result<(), String> {
    if let Some(bad) = m.extensions.iter().find(|e| {
        e.is_empty()
            || e.len() > 12
            || !e
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    }) {
        return Err(format!(
            "Geçersiz uzantı `{bad}`: noktasız, küçük harf ve rakam olmalı."
        ));
    }
    let id_ok = !m.id.is_empty()
        && m.id.len() <= 64
        && m.id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'));
    if !id_ok {
        return Err("Eklenti kimliği küçük harf, rakam, `.`, `-`, `_` olmalı (en çok 64).".into());
    }
    if m.name.trim().is_empty() || m.version.trim().is_empty() || m.entry_export.is_empty() {
        return Err("Eklenti adı, sürümü ve giriş işlevi boş olamaz.".into());
    }
    Ok(())
}

/// Yeni bir Ed25519 imza anahtarı üretir (PKCS#8). Eklenti yazarı bunu gizli tutar.
pub fn generate_signing_key() -> Result<Vec<u8>, String> {
    let rng = ring::rand::SystemRandom::new();
    Ed25519KeyPair::generate_pkcs8(&rng)
        .map(|d| d.as_ref().to_vec())
        .map_err(|_| "İmza anahtarı üretilemedi.".to_string())
}

/// PKCS#8 anahtarının Ed25519 genel anahtarı (onaltılık); güvenmek için paylaşılan değer.
pub fn signing_key_public_hex(pkcs8: &[u8]) -> Result<String, String> {
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8).map_err(|_| "Geçersiz imza anahtarı dosyası.")?;
    Ok(hex::encode(kp.public_key().as_ref()))
}

/// Eklenti yazarı için: manifestin WASM özetini doldurur, denetler, imzalar ve paketler.
pub fn sign_plugin_bundle(
    mut manifest: PluginManifest,
    wasm: &[u8],
    pkcs8: &[u8],
) -> Result<PluginBundle, String> {
    if wasm.len() > MAX_INSTALL_WASM_BYTES {
        return Err("Eklenti 4 MiB kurulum sınırını aşıyor.".into());
    }
    validate_manifest(&manifest)?;
    manifest.wasm_sha256 = hex::encode(Sha256::digest(wasm));
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8).map_err(|_| "Geçersiz imza anahtarı dosyası.")?;
    let envelope = sign_plugin_manifest(manifest, &kp)?;
    verify_signed_plugin(
        &envelope,
        wasm,
        std::slice::from_ref(&envelope.signer_public_key_hex),
    )?;
    Ok(PluginBundle {
        format: PLUGIN_BUNDLE_FORMAT.into(),
        envelope,
        wasm_hex: hex::encode(wasm),
    })
}

/// `.akisplugin` dosyasını çözer; biçim ve boyut denetlenir, imza denetlenmez.
pub fn parse_plugin_bundle(bytes: &[u8]) -> Result<(SignedPluginEnvelope, Vec<u8>), String> {
    if bytes.len() > MAX_INSTALL_WASM_BYTES * 2 + 64 * 1024 {
        return Err("Eklenti paketi çok büyük.".into());
    }
    let b: PluginBundle =
        serde_json::from_slice(bytes).map_err(|e| format!("Geçersiz eklenti paketi: {e}"))?;
    if b.format != PLUGIN_BUNDLE_FORMAT {
        return Err(format!(
            "Desteklenmeyen eklenti paketi biçimi: {}",
            b.format
        ));
    }
    validate_manifest(&b.envelope.manifest)?;
    let wasm = hex::decode(b.wasm_hex.trim()).map_err(|_| "Paketteki WASM onaltılık değil.")?;
    Ok((b.envelope, wasm))
}

/// Örnek site çözücü: `ipfs://CID/yol` → `https://ipfs.io/ipfs/CID/yol`; başka adreste `0`.
/// Elle derlenmiş WASM Core v1 (import yok, 1 sayfa bellek, `resolve_url(ptr, len) -> i32`).
pub fn example_ipfs_resolver_wasm() -> Vec<u8> {
    const SCHEME: &[u8] = b"ipfs://";
    const PREFIX: &[u8] = b"https://ipfs.io/ipfs/";
    let grow = (PREFIX.len() - SCHEME.len()) as u8;
    fn sleb(out: &mut Vec<u8>, v: u8) {
        // i32.const için işaretli LEB128 (0..=127).
        if v < 64 {
            out.push(v);
        } else {
            out.extend_from_slice(&[v | 0x80, 0x00]);
        }
    }
    fn section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
        out.push(id);
        let mut v = body.len() as u32;
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            out.push(if v == 0 { b } else { b | 0x80 });
            if v == 0 {
                break;
            }
        }
        out.extend_from_slice(body);
    }
    let mut c: Vec<u8> = vec![1, 1, 0x7f]; // yerel: i (2)
    // len <= 7 ise 0 dön.
    c.extend_from_slice(&[0x20, 1, 0x41]);
    sleb(&mut c, SCHEME.len() as u8);
    c.extend_from_slice(&[0x4c, 0x04, 0x40, 0x41, 0, 0x0f, 0x0b]);
    // Şema baytları tutmuyorsa 0 dön.
    for (k, &ch) in SCHEME.iter().enumerate() {
        c.extend_from_slice(&[0x20, 0, 0x2d, 0, k as u8, 0x41]);
        sleb(&mut c, ch);
        c.extend_from_slice(&[0x47, 0x04, 0x40, 0x41, 0, 0x0f, 0x0b]);
    }
    // i = len - 1; i >= 7 iken mem[ptr+i+grow] = mem[ptr+i]; i--.
    c.extend_from_slice(&[0x20, 1, 0x41, 1, 0x6b, 0x21, 2]);
    c.extend_from_slice(&[0x02, 0x40, 0x03, 0x40]);
    c.extend_from_slice(&[0x20, 2, 0x41]);
    sleb(&mut c, SCHEME.len() as u8);
    c.extend_from_slice(&[0x48, 0x0d, 1]);
    c.extend_from_slice(&[0x20, 0, 0x20, 2, 0x6a]);
    c.extend_from_slice(&[0x20, 0, 0x20, 2, 0x6a, 0x2d, 0, 0]);
    c.extend_from_slice(&[0x3a, 0, grow]);
    c.extend_from_slice(&[0x20, 2, 0x41, 1, 0x6b, 0x21, 2, 0x0c, 0, 0x0b, 0x0b]);
    // Öneki baştan yaz.
    for (k, &ch) in PREFIX.iter().enumerate() {
        c.extend_from_slice(&[0x20, 0, 0x41]);
        sleb(&mut c, ch);
        c.extend_from_slice(&[0x3a, 0, k as u8]);
    }
    // len + grow dön.
    c.extend_from_slice(&[0x20, 1, 0x41, grow, 0x6a, 0x0b]);

    let mut w = WASM_MAGIC.to_vec();
    w.extend_from_slice(&1u32.to_le_bytes());
    section(&mut w, 1, &[1, 0x60, 2, 0x7f, 0x7f, 1, 0x7f]);
    section(&mut w, 3, &[1, 0]);
    section(&mut w, 5, &[1, 0, 1]);
    let mut exp = vec![1u8, 11];
    exp.extend_from_slice(b"resolve_url");
    exp.extend_from_slice(&[0x00, 0]);
    section(&mut w, 7, &exp);
    let mut code = vec![1u8];
    let mut len = c.len() as u32;
    loop {
        let b = (len & 0x7f) as u8;
        len >>= 7;
        code.push(if len == 0 { b } else { b | 0x80 });
        if len == 0 {
            break;
        }
    }
    code.extend_from_slice(&c);
    section(&mut w, 10, &code);
    w
}

/// Eklenti yazarları için çalışan örnekler: `(dosya adı kökü, imzasız manifest, wasm)`.
/// Site çözücü (ipfs://), içe aktarıcı (`.semi`, noktalı virgüllü liste) ve işlem hattı adımı
/// (dosya adını küçük harfe çevirir).
pub fn example_plugins() -> Vec<(&'static str, PluginManifest, Vec<u8>)> {
    let mk =
        |id: &str, name: &str, kind, entry: &str, desc: &str, caps, exts: &[&str]| PluginManifest {
            id: id.into(),
            name: name.into(),
            version: "1.0.0".into(),
            kind,
            capabilities: caps,
            wasm_sha256: String::new(),
            entry_export: entry.into(),
            description: desc.into(),
            extensions: exts.iter().map(|e| e.to_string()).collect(),
        };
    let ipfs = reference_plugins()
        .into_iter()
        .find(|(m, _)| m.kind == PluginKind::SiteResolver)
        .map(|(mut m, w)| {
            m.wasm_sha256 = String::new();
            ("ipfs-resolver", m, w)
        });
    ipfs.into_iter()
        .chain([
            (
                "semicolon-importer",
                mk(
                    "ornek.semi-liste",
                    "Noktalı virgüllü liste",
                    PluginKind::Importer,
                    "import_list",
                    "`.semi` dosyasındaki `;` ile ayrılmış bağlantıları içe aktarır.",
                    vec![PluginCapability::FsNone],
                    &["semi"],
                ),
                example_semicolon_importer_wasm(),
            ),
            (
                "lowercase-name",
                mk(
                    "ornek.kucuk-ad",
                    "Küçük harfli ad",
                    PluginKind::PipelineStep,
                    "rename",
                    "Biten dosyanın adındaki büyük harfleri küçültür.",
                    vec![PluginCapability::ReadMetadata],
                    &[],
                ),
                example_lowercase_pipeline_wasm(),
            ),
        ])
        .collect()
}

/// `(i32 ptr, i32 len) -> i32` imzalı, tek sayfa bellekli, tek işlevli modül (örnek eklentiler).
fn simple_module(export: &str, locals: u8, body: &[u8]) -> Vec<u8> {
    fn uleb(out: &mut Vec<u8>, mut v: u32) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            out.push(if v == 0 { b } else { b | 0x80 });
            if v == 0 {
                break;
            }
        }
    }
    fn section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
        out.push(id);
        uleb(out, body.len() as u32);
        out.extend_from_slice(body);
    }
    let mut w = WASM_MAGIC.to_vec();
    w.extend_from_slice(&1u32.to_le_bytes());
    section(&mut w, 1, &[1, 0x60, 2, 0x7f, 0x7f, 1, 0x7f]);
    section(&mut w, 3, &[1, 0]);
    section(&mut w, 5, &[1, 0, 1]);
    let mut exp = vec![1u8];
    uleb(&mut exp, export.len() as u32);
    exp.extend_from_slice(export.as_bytes());
    exp.extend_from_slice(&[0x00, 0]);
    section(&mut w, 7, &exp);
    let mut func = if locals > 0 {
        vec![1, locals, 0x7f]
    } else {
        vec![0]
    };
    func.extend_from_slice(body);
    let mut code = vec![1u8];
    uleb(&mut code, func.len() as u32);
    code.extend_from_slice(&func);
    section(&mut w, 10, &code);
    w
}

/// Örnek içe aktarıcı (#29): noktalı virgülle ayrılmış bağlantı listesini satırlara böler
/// (`;` → satır sonu). Giriş işlevi `import_list`.
pub fn example_semicolon_importer_wasm() -> Vec<u8> {
    // yerel 2: i
    let body = [
        0x41, 0, 0x21, 2, // i = 0
        0x02, 0x40, 0x03, 0x40, // block loop
        0x20, 2, 0x20, 1, 0x4f, 0x0d, 1, // i >= len ise çık
        0x20, 0, 0x20, 2, 0x6a, 0x2d, 0, 0, 0x41, 59, 0x46, // mem[p+i] == ';'
        0x04, 0x40, 0x20, 0, 0x20, 2, 0x6a, 0x41, 10, 0x3a, 0, 0, 0x0b, // ise '\n' yaz
        0x20, 2, 0x41, 1, 0x6a, 0x21, 2, 0x0c, 0, // i++
        0x0b, 0x0b, // loop block sonu
        0x20, 1, 0x0b, // len dön
    ];
    simple_module("import_list", 1, &body)
}

/// Örnek işlem hattı adımı (#29): dosya adındaki ASCII büyük harfleri küçültür
/// (`Rapor.PDF` → `rapor.pdf`). Giriş işlevi `rename`.
pub fn example_lowercase_pipeline_wasm() -> Vec<u8> {
    // yerel 2: i, yerel 3: bayt
    let body = [
        0x41, 0, 0x21, 2, // i = 0
        0x02, 0x40, 0x03, 0x40, // block loop
        0x20, 2, 0x20, 1, 0x4f, 0x0d, 1, // i >= len ise çık
        0x20, 0, 0x20, 2, 0x6a, 0x2d, 0, 0, 0x21, 3, // b = mem[p+i]
        0x20, 3, 0x41, 0xc1, 0x00, 0x4f, // b >= 'A'
        0x20, 3, 0x41, 0xda, 0x00, 0x4d, // b <= 'Z'
        0x71, 0x04, 0x40, // ikisi de ise
        0x20, 0, 0x20, 2, 0x6a, 0x20, 3, 0x41, 32, 0x6a, 0x3a, 0, 0,    // mem[p+i] = b + 32
        0x0b, // if sonu
        0x20, 2, 0x41, 1, 0x6a, 0x21, 2, 0x0c, 0, // i++
        0x0b, 0x0b, // loop block sonu
        0x20, 1, 0x0b, // len dön
    ];
    simple_module("rename", 2, &body)
}
