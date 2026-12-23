//! Ekleme penceresinin motoru: bağlantı bilgisi, site girişi, son listeler, pano süzgeci, UA
//! (MDM A01, A04, A08, A15). Hepsi yerel test sunucusuna karşı; parolalar bellekteki depoda.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use akis_core::manager::UaMode;
use akis_core::secrets::MemoryStore;
use akis_core::{DownloadSettings, Manager, ManagerError, Preferences, Store};
use akis_lab::{Faults, content, start, start_tls};
use sha2::{Digest, Sha256};

mod support;

fn manager(dir: &std::path::Path) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m.set_secret_store(Arc::new(MemoryStore::default()));
    m
}

#[tokio::test(flavor = "multi_thread")]
async fn inspect_reports_name_size_type_and_folder() {
    let lab = start(
        content(300_000),
        Faults {
            disposition: Some("Yıllık rapor.pdf".into()),
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("adding-inspect");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let i = m
        .inspect(&lab.url("dl?id=7"), DownloadSettings::default(), None)
        .await
        .unwrap();
    assert_eq!(i.info.name, "Yıllık rapor.pdf");
    assert_eq!(i.info.size, Some(300_000));
    assert!(i.info.resumable);
    assert!(!i.info.html);
    assert_eq!(i.category.as_deref(), Some("documents"));
    assert_eq!(i.dir, dir);
    assert!(i.target.dir_exists && !i.target.exists && i.target.enough);
    assert!(i.target.free.unwrap() > 0);
    assert!(i.duplicate.is_none() && i.login.is_none());
    // Yalnızca tek bayt istendi.
    assert!(lab.sent.load(Ordering::Relaxed) <= 1);

    // Kullanıcının verdiği ad sunucununkinden önce gelir.
    let i = m
        .inspect(
            &lab.url("dl"),
            DownloadSettings::default(),
            Some("x.zip".into()),
        )
        .await
        .unwrap();
    assert_eq!(i.info.name, "x.zip");

    // Aynı ad klasörde varsa bildirilir; yer yetmezse "enough" false.
    std::fs::write(dir.join("x.zip"), b"1").unwrap();
    let t = m.check_target(&dir, "x.zip", Some(u64::MAX / 2));
    assert!(t.exists && !t.enough);
    let t = m.check_target(&dir.join("yok/alt"), &"a".repeat(300), None);
    assert!(!t.dir_exists && t.free.is_some());
    assert!(t.problem.unwrap().contains("Dosya adı çok uzun"));
}

#[tokio::test(flavor = "multi_thread")]
async fn login_is_asked_saved_and_sent_only_to_its_site() {
    let other = start(content(1000), Faults::default()).await;
    let base = format!("http://{}", other.addr);
    let lab = start_tls(
        content(5000),
        Faults {
            require_auth: Some(akis_core::secrets::basic_auth("ali", "s3cr:et")),
            redirect_to: Some(base),
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("adding-login");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    m.trust_certificate("127.0.0.1", &hex::encode(Sha256::digest(&lab.cert_der)))
        .unwrap();
    let url = lab.url("gizli.bin");

    let e = m
        .inspect(&url, DownloadSettings::default(), None)
        .await
        .unwrap_err();
    assert!(matches!(e, ManagerError::LoginRequired(None)), "{e}");

    // Şifresiz siteye parola kaydedilmez.
    assert!(m.save_login(&other.url("a"), "ali", "x").is_err());
    m.save_login(&url, " ali ", "s3cr:et").unwrap();
    let list = m.logins();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].user, "ali");
    assert!(list[0].origin.starts_with("https://127.0.0.1:"));
    // Listede parola yok.
    assert!(!serde_json::to_string(&list).unwrap().contains("s3cr"));

    let i = m
        .inspect(&url, DownloadSettings::default(), None)
        .await
        .unwrap();
    assert_eq!(i.info.size, Some(5000));
    assert_eq!(i.login.as_deref(), Some("ali"));

    // Başka siteye yönlendirilince giriş bilgisi gitmez.
    let i = m
        .inspect(&lab.url("go/acik.bin"), DownloadSettings::default(), None)
        .await
        .unwrap();
    assert!(i.info.url.starts_with("http://"));
    let reqs = other.requests();
    assert!(!reqs.is_empty());
    assert!(reqs.iter().all(|r| r.header("authorization").is_none()));

    // Unutulunca yine giriş istenir.
    m.forget_login(&list[0].origin).unwrap();
    assert!(m.logins().is_empty());
    assert!(matches!(
        m.inspect(&url, DownloadSettings::default(), None).await,
        Err(ManagerError::LoginRequired(None))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn recent_lists_keep_twenty_newest_first() {
    let fixture = support::fixture("adding-recent");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    for i in 0..25 {
        m.remember_recent(
            Some(&format!("https://a.example/{i}")),
            Some(&dir.join(format!("d{}", i % 3))),
        )
        .unwrap();
    }
    m.remember_recent(Some("https://a.example/3"), None)
        .unwrap();
    let r = m.recent();
    assert_eq!(r.urls.len(), 20);
    assert_eq!(r.urls[0], "https://a.example/3");
    assert_eq!(r.urls[1], "https://a.example/24");
    assert_eq!(
        r.urls
            .iter()
            .filter(|u| *u == "https://a.example/3")
            .count(),
        1
    );
    assert_eq!(r.dirs, [dir.join("d0"), dir.join("d2"), dir.join("d1")]);
    m.clear_recent().unwrap();
    assert!(m.recent().urls.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn clipboard_keeps_only_file_links() {
    let fixture = support::fixture("adding-clip");
    let m = manager(fixture.path());
    let text = "bak: https://a.example/haber.html ve https://a.example/setup.dmg, https://a.example/ \
                https://a.example/Film.MKV?x=1 https://a.example/arsiv.tar.gz";
    assert_eq!(
        m.clipboard_links(text),
        [
            "https://a.example/setup.dmg",
            "https://a.example/Film.MKV?x=1",
            "https://a.example/arsiv.tar.gz"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn user_agent_follows_the_preference() {
    let lab = start(content(1000), Faults::default()).await;
    let fixture = support::fixture("adding-ua");
    let m = manager(fixture.path());
    let ua = |lab: &akis_lab::Lab| {
        lab.requests()
            .last()
            .and_then(|r| r.header("user-agent").map(str::to_string))
            .unwrap()
    };
    let s = DownloadSettings::default;

    m.inspect(&lab.url("a"), s(), None).await.unwrap();
    assert!(ua(&lab).starts_with("Mozilla/5.0 ("), "{}", ua(&lab));

    m.set_preferences(Preferences {
        user_agent: UaMode::Akis,
        ..m.preferences()
    })
    .unwrap();
    m.inspect(&lab.url("a"), s(), None).await.unwrap();
    assert!(ua(&lab).starts_with("Akis/"));

    m.set_preferences(Preferences {
        user_agent: UaMode::Custom {
            value: "Benim/2".into(),
        },
        ..m.preferences()
    })
    .unwrap();
    m.inspect(&lab.url("a"), s(), None).await.unwrap();
    assert_eq!(ua(&lab), "Benim/2");

    // İndirmenin kendi UA'sı tercihten önce gelir.
    let own = DownloadSettings {
        user_agent: Some("Kendi/1".into()),
        ..Default::default()
    };
    m.inspect(&lab.url("a"), own, None).await.unwrap();
    assert_eq!(ua(&lab), "Kendi/1");
}

#[tokio::test(flavor = "multi_thread")]
async fn list_import_export_and_bulk_add() {
    let lab = start(content(2000), Faults::default()).await;
    let fixture = support::fixture("adding-bulk");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let ef2 = format!(
        "<\r\n{}\r\nreferer: https://site.example/\r\ncookie: oturum=1\r\nfilename: bir.bin\r\n>\r\n<\r\n{}\r\n>\r\n<\r\nmagnet:?xt=urn:btih:abc\r\n>\r\n",
        lab.url("1.bin"),
        lab.url("2.bin")
    );
    let list = akis_core::read_list(ef2.as_bytes());
    assert_eq!(list.entries.len(), 2);
    assert_eq!(list.unsupported.len(), 1);

    let sum = m.add_many(
        list.entries.clone(),
        akis_core::BulkOptions {
            dir: Some(dir.join("alt")),
            ..Default::default()
        },
    );
    assert_eq!(sum.added.len(), 2, "{sum:?}");
    // Aynı liste ikinci kez: hepsi atlanır.
    let again = m.add_many(list.entries, Default::default());
    assert_eq!(again.skipped.len(), 2);
    assert!(again.added.is_empty());

    let r = m.store().get(sum.added[0]).unwrap();
    assert_eq!(r.name.as_deref(), Some("bir.bin"));
    assert_eq!(r.dir, dir.join("alt"));
    assert_eq!(r.status, akis_core::Status::Queued);

    let out = m.export_list(&sum.added, true, false).unwrap();
    assert!(out.contains("referer: https://site.example/") && out.contains("filename: bir.bin"));
    assert!(!out.contains("oturum"));
    assert!(
        m.export_list(&sum.added, true, true)
            .unwrap()
            .contains("cookie: oturum=1")
    );
    assert_eq!(
        m.export_list(&sum.added, false, false).unwrap(),
        format!("{}\n{}\n", lab.url("1.bin"), lab.url("2.bin"))
    );

    // Düz metin listesinden ayıklama.
    let plain = akis_core::read_list(
        format!(
            "şunlar:\n{}\nve ftp://x.example/a magnet:?xt=urn:btih:abc",
            lab.url("3.bin")
        )
        .as_bytes(),
    );
    assert_eq!(plain.entries.len(), 2, "ftp de alınır");
    assert_eq!(plain.unsupported.len(), 1);
}

/// B02: sütun düzeni tercihlerde saklanır; yinelenen/aşırı değerler ayıklanır, yeniden açılışta geri gelir.
#[test]
fn column_layout_is_sanitized_and_persisted() {
    use akis_core::manager::ColumnPref;
    let col = |id: &str, visible: bool, width: Option<u32>| ColumnPref {
        id: id.into(),
        visible,
        width,
    };
    let fixture = support::fixture("adding-columns");
    let dir = fixture.path().to_path_buf();
    let store = Arc::new(Store::in_memory().unwrap());
    let m = Manager::new(store.clone(), dir.clone()).unwrap();
    m.set_preferences(Preferences {
        columns: vec![
            col("name", true, Some(5)),
            col("queue", true, None),
            col("size", true, Some(99_999)),
            col("queue", false, None),
            col("", true, None),
            col(&"x".repeat(40), true, None),
        ],
        ..m.preferences()
    })
    .unwrap();
    drop(m);

    let again = Manager::new(store, dir).unwrap();
    let cols = again.preferences().columns;
    let got: Vec<_> = cols
        .iter()
        .map(|c| (c.id.as_str(), c.visible, c.width))
        .collect();
    assert_eq!(
        got,
        [
            ("name", true, Some(40)),
            ("queue", true, None),
            ("size", true, Some(2000))
        ]
    );
}
