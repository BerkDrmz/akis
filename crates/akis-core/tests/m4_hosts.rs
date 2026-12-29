use std::fs;
use std::sync::Arc;

use akis_core::manager::hosts::{DebridProvider, validate_official_auth_url};
use akis_core::secrets::{EncryptedVault, SecretStore};
use akis_core::{Manager, Store};

#[test]
fn path_scoped_logins_match_longest_prefix_and_vault_hides_secrets() {
    let tmp = std::env::temp_dir().join(format!("akis-m4-hosts-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let vault_path = tmp.join("kasa.enc");
    let vault = Arc::new(EncryptedVault::open(&vault_path, "tasinabilir-sifre").unwrap());
    let store = Arc::new(Store::in_memory().unwrap());
    let mgr = Manager::new(store, tmp.clone()).unwrap();
    mgr.set_secret_store(vault.clone());

    // Kök + yol kapsamlı HTTP ve FTP girişleri (H03)
    mgr.save_login_scoped(
        "https://files.example.org/a",
        None,
        "kok",
        "gizli-parola-0-kasada",
    )
    .unwrap();
    mgr.save_login_scoped(
        "https://files.example.org/",
        Some("/ozel"),
        "ozel_u",
        "gizli-parola-1-kasada",
    )
    .unwrap();
    mgr.save_login_scoped(
        "https://files.example.org/",
        Some("/ozel/derin/"),
        "derin_u",
        "gizli-parola-2-kasada",
    )
    .unwrap();
    mgr.save_login_scoped(
        "ftp://mirror.example.org/",
        Some("/vip"),
        "ftp_vip",
        "gizli-parola-3-kasada",
    )
    .unwrap();

    // En uzun yol öneki kazanır; sınır denetimi `/ozel2`yi `/ozel` ile eşleştirmez!
    assert_eq!(
        mgr.login_for("https://files.example.org/genel.zip")
            .as_deref(),
        Some("kok")
    );
    assert_eq!(
        mgr.login_for("https://files.example.org/ozel2/dosya.zip")
            .as_deref(),
        Some("kok")
    );
    assert_eq!(
        mgr.login_for("https://files.example.org/ozel/rapor.pdf")
            .as_deref(),
        Some("ozel_u")
    );
    assert_eq!(
        mgr.login_for("https://files.example.org/ozel/derin/veri.bin")
            .as_deref(),
        Some("derin_u")
    );
    assert_eq!(
        mgr.login_for("ftp://mirror.example.org/vip/iso.img")
            .as_deref(),
        Some("ftp_vip")
    );
    assert_eq!(mgr.login_for("ftp://mirror.example.org/pub/iso.img"), None);

    // Debrid hesabı kaydedilir (H02): sır SQLite'a değil şifreli kasaya yazılır.
    let acc = mgr
        .save_debrid_account(
            DebridProvider::RealDebrid,
            "Kişisel",
            "SUPER_SECRET_RD_TOKEN_999",
            Some("ali".into()),
            true,
        )
        .unwrap();
    let list_json = serde_json::to_string(&mgr.debrid_accounts()).unwrap();
    assert!(!list_json.contains("SUPER_SECRET_RD_TOKEN_999"));
    assert_eq!(
        vault.get(&format!("debrid:{}", acc.id)).unwrap().as_deref(),
        Some("SUPER_SECRET_RD_TOKEN_999")
    );

    // Kasa dosyasında hiçbir sır düz metin bulunmamalı
    let enc_bytes = fs::read(&vault_path).unwrap();
    let enc_lossy = String::from_utf8_lossy(&enc_bytes);
    assert!(!enc_lossy.contains("SUPER_SECRET_RD_TOKEN_999"));
    assert!(!enc_lossy.contains("gizli-parola-2-kasada"));

    // Resmi olmayan HTTPS dışı adres reddedilir
    assert!(validate_official_auth_url(DebridProvider::TorBox, "https://torbox.app/login").is_ok());
    assert!(
        validate_official_auth_url(DebridProvider::TorBox, "https://evil.example/login").is_err()
    );

    // Silme hem listeden hem kasadan kaldırır
    mgr.delete_debrid_account(&acc.id).unwrap();
    assert!(mgr.debrid_accounts().is_empty());
    assert_eq!(vault.get(&format!("debrid:{}", acc.id)).unwrap(), None);

    let _ = fs::remove_dir_all(&tmp);
}
