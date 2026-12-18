//! #29: imzalı `.akisplugin` paketini kurma ve site çözücü eklentinin eklemede gerçekten
//! çalışması. Ağ yok: kuyruğa eklenen kayıt başlatılmaz, yalnızca çözülen adrese bakılır.

use std::sync::Arc;

use akis_core::manager::plugins::{
    DEFAULT_WASM_FUEL, PluginCapability, PluginKind, PluginManifest, example_ipfs_resolver_wasm,
    generate_signing_key, reference_plugins, run_wasm_url_rewriter, sign_plugin_bundle,
    signing_key_public_hex,
};
use akis_core::{AddRequest, Manager, ManagerError, Record, Store};

const CID: &str = "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG";

fn manager() -> Arc<Manager> {
    let dir = std::env::temp_dir().join(format!("akis-plugin-install-{}", std::process::id()));
    Manager::new(Arc::new(Store::in_memory().unwrap()), dir).unwrap()
}

fn ipfs_manifest() -> PluginManifest {
    reference_plugins()
        .into_iter()
        .find(|(m, _)| m.kind == PluginKind::SiteResolver)
        .unwrap()
        .0
}

fn bundle(manifest: PluginManifest, wasm: &[u8], key: &[u8]) -> Vec<u8> {
    serde_json::to_vec(&sign_plugin_bundle(manifest, wasm, key).unwrap()).unwrap()
}

fn add_queued(m: &Arc<Manager>, url: &str) -> Result<Record, ManagerError> {
    m.add(AddRequest {
        url: url.into(),
        queue: true,
        ..Default::default()
    })
}

#[test]
fn example_ipfs_resolver_rewrites_only_ipfs_links() {
    let m = ipfs_manifest();
    let wasm = example_ipfs_resolver_wasm();
    let run = |u: &str| {
        run_wasm_url_rewriter(&wasm, &m, u, DEFAULT_WASM_FUEL)
            .unwrap()
            .0
    };
    assert_eq!(
        run(&format!("ipfs://{CID}/klasör/a.bin")),
        format!("https://ipfs.io/ipfs/{CID}/klasör/a.bin")
    );
    assert_eq!(run("https://ornek.com/a.bin"), "");
    assert_eq!(run("ipfs:/"), "");
    assert_eq!(run("ipns://x/y"), "");
}

#[test]
fn signed_resolver_is_installed_only_from_trusted_signer_and_used_when_adding() {
    let m = manager();
    let key = generate_signing_key().unwrap();
    let signer = signing_key_public_hex(&key).unwrap();
    let wasm = example_ipfs_resolver_wasm();
    let pkg = bundle(ipfs_manifest(), &wasm, &key);
    let link = format!("ipfs://{CID}/rapor.pdf");

    // Eklenti yokken şema tanınmaz.
    let e = add_queued(&m, &link).unwrap_err();
    assert!(e.to_string().contains("Desteklenmeyen şema"), "{e}");

    // İnceleme imzayı doğrular ama güven aramaz; kurulum güven ister.
    let info = m.inspect_plugin_bundle(&pkg).unwrap();
    assert!(!info.signer_trusted);
    assert_eq!(info.signer_public_key_hex, signer);
    assert_eq!(info.manifest.id, "akis.ipfs-resolver");
    let e = m.install_plugin_bundle(&pkg).unwrap_err();
    assert!(e.to_string().contains("güvenilir"), "{e}");
    assert!(m.installed_plugins().is_empty());

    m.trust_plugin_key(&signer, "Deneme imzacısı").unwrap();
    assert!(m.inspect_plugin_bundle(&pkg).unwrap().signer_trusted);
    m.install_plugin_bundle(&pkg).unwrap();

    let rec = add_queued(&m, &link).unwrap();
    assert_eq!(rec.url, format!("https://ipfs.io/ipfs/{CID}/rapor.pdf"));
    // Tanınan şemalara eklenti karışmaz.
    assert!(
        add_queued(&m, "https://ornek.com/b.bin")
            .unwrap()
            .url
            .starts_with("https://ornek.com/")
    );

    // Kapalı eklenti çalışmaz.
    m.set_plugin_enabled("akis.ipfs-resolver", false).unwrap();
    assert!(add_queued(&m, &format!("ipfs://{CID}/2")).is_err());
    m.set_plugin_enabled("akis.ipfs-resolver", true).unwrap();
    assert!(add_queued(&m, &format!("ipfs://{CID}/3")).is_ok());

    // İmzacıya güven kalkınca eklenti kurulu kalır ama çalışmaz.
    m.untrust_plugin_key(&signer).unwrap();
    assert_eq!(m.installed_plugins().len(), 1);
    assert!(add_queued(&m, &format!("ipfs://{CID}/4")).is_err());
    m.trust_plugin_key(&signer, "").unwrap();

    // Kaldırınca ikili de gider.
    m.uninstall_plugin("akis.ipfs-resolver").unwrap();
    assert!(m.installed_plugins().is_empty());
    assert!(add_queued(&m, &format!("ipfs://{CID}/5")).is_err());
}

#[test]
fn tampered_or_wrong_kind_bundles_are_refused() {
    let m = manager();
    let key = generate_signing_key().unwrap();
    m.trust_plugin_key(&signing_key_public_hex(&key).unwrap(), "")
        .unwrap();
    let wasm = example_ipfs_resolver_wasm();

    // WASM baytı değişmiş paket.
    let mut b: serde_json::Value =
        serde_json::from_slice(&bundle(ipfs_manifest(), &wasm, &key)).unwrap();
    let mut hexw = b["wasm_hex"].as_str().unwrap().to_string();
    let last = hexw.pop().unwrap();
    hexw.push(if last == '0' { '1' } else { '0' });
    b["wasm_hex"] = hexw.into();
    let e = m
        .install_plugin_bundle(&serde_json::to_vec(&b).unwrap())
        .unwrap_err();
    assert!(e.to_string().contains("SHA-256"), "{e}");

    // İmzadan sonra izinleri genişletilmiş manifest.
    let mut b: serde_json::Value =
        serde_json::from_slice(&bundle(ipfs_manifest(), &wasm, &key)).unwrap();
    b["manifest"]["capabilities"][0]["hosts"] = serde_json::json!(["*.com"]);
    let e = m
        .install_plugin_bundle(&serde_json::to_vec(&b).unwrap())
        .unwrap_err();
    assert!(e.to_string().contains("imza"), "{e}");

    // Çalışamayacak tür (bildirim: eklentiler ağa erişemez) kurulmaz.
    let mut notify = ipfs_manifest();
    notify.id = "deneme.bildirim".into();
    notify.kind = PluginKind::NotifyChannel;
    let e = m
        .install_plugin_bundle(&bundle(notify, &wasm, &key))
        .unwrap_err();
    assert!(e.to_string().contains("bildirim"), "{e}");
    assert!(m.installed_plugins().is_empty());
}

#[test]
fn resolver_cannot_send_downloads_outside_its_allowed_hosts() {
    let m = manager();
    let key = generate_signing_key().unwrap();
    m.trust_plugin_key(&signing_key_public_hex(&key).unwrap(), "")
        .unwrap();
    let mut mf = ipfs_manifest();
    mf.capabilities = vec![PluginCapability::HttpFetch {
        hosts: vec!["ornek.org".into()],
    }];
    m.install_plugin_bundle(&bundle(mf, &example_ipfs_resolver_wasm(), &key))
        .unwrap();
    let e = add_queued(&m, &format!("ipfs://{CID}/a")).unwrap_err();
    assert!(e.to_string().contains("erişim yetkisi yok"), "{e}");
}

/// Sonsuz döngüdeki eklenti yakıt bitince durdurulur; ekleme anlaşılır hatayla reddedilir.
#[test]
fn runaway_resolver_is_stopped_by_fuel_limit() {
    let mut w = b"\0asm\x01\0\0\0".to_vec();
    w.extend_from_slice(&[1, 7, 1, 0x60, 2, 0x7f, 0x7f, 1, 0x7f]); // tür
    w.extend_from_slice(&[3, 2, 1, 0]); // işlev
    w.extend_from_slice(&[5, 3, 1, 0, 1]); // bellek
    w.extend_from_slice(&[7, 15, 1, 11]);
    w.extend_from_slice(b"resolve_url");
    w.extend_from_slice(&[0, 0]);
    // gövde: loop { br 0 } ; i32.const 0
    let body = [0u8, 0x03, 0x40, 0x0c, 0, 0x0b, 0x41, 0, 0x0b];
    w.extend_from_slice(&[10, body.len() as u8 + 2, 1, body.len() as u8]);
    w.extend_from_slice(&body);

    let m = manager();
    let key = generate_signing_key().unwrap();
    m.trust_plugin_key(&signing_key_public_hex(&key).unwrap(), "")
        .unwrap();
    m.install_plugin_bundle(&bundle(ipfs_manifest(), &w, &key))
        .unwrap();
    let t = std::time::Instant::now();
    let e = add_queued(&m, &format!("ipfs://{CID}/a")).unwrap_err();
    assert!(e.to_string().contains("durduruldu"), "{e}");
    assert!(t.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn rollback_restores_previous_working_binary() {
    let m = manager();
    let key = generate_signing_key().unwrap();
    m.trust_plugin_key(&signing_key_public_hex(&key).unwrap(), "")
        .unwrap();
    m.install_plugin_bundle(&bundle(
        ipfs_manifest(),
        &example_ipfs_resolver_wasm(),
        &key,
    ))
    .unwrap();
    // 1.1.0: hiçbir şeyi çözmeyen (her zaman 0 dönen) sürüm.
    let mut w = b"\0asm\x01\0\0\0".to_vec();
    w.extend_from_slice(&[1, 7, 1, 0x60, 2, 0x7f, 0x7f, 1, 0x7f]);
    w.extend_from_slice(&[3, 2, 1, 0]);
    w.extend_from_slice(&[5, 3, 1, 0, 1]);
    w.extend_from_slice(&[7, 15, 1, 11]);
    w.extend_from_slice(b"resolve_url");
    w.extend_from_slice(&[0, 0]);
    w.extend_from_slice(&[10, 6, 1, 4, 0, 0x41, 0, 0x0b]);
    let mut v2 = ipfs_manifest();
    v2.version = "1.1.0".into();
    m.install_plugin_bundle(&bundle(v2, &w, &key)).unwrap();
    assert!(add_queued(&m, &format!("ipfs://{CID}/a")).is_err());

    m.rollback_plugin("akis.ipfs-resolver").unwrap();
    assert_eq!(
        add_queued(&m, &format!("ipfs://{CID}/b")).unwrap().url,
        format!("https://ipfs.io/ipfs/{CID}/b")
    );
}
