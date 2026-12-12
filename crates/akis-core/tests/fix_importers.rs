//! İçe aktarma düzeltmeleri: CSV sütunları başlıktan (RFC 4180), JDownloader JSON ve blok başına
//! `filename`, aria2 RPC `uris` nesneleri, tanınmayan biçim hatası ve klasör denetimi.

use std::path::PathBuf;

use akis_core::manager::importers::{
    ImportDirRejection, ImportError, ImportIssueKind, ImportSourceKind, ManagerImportBatch,
    import_from_manager_text, vet_import_dir,
};

/// Her test kendi geçici klasöründe; içerik gerçekten dosyadan okunur. Ad süreç kimliği ve
/// sayaçla tekil: paralel testler aynı zaman damgasını alıp birbirinin klasörünü silmesin.
fn tmp_dir(tag: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!(
        "akis-fix-importers-{tag}-{}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn import_file(name: &str, body: &str) -> Result<ManagerImportBatch, ImportError> {
    let d = tmp_dir("file");
    let p = d.join(name);
    std::fs::write(&p, body).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    let out = import_from_manager_text(name, &text);
    let _ = std::fs::remove_dir_all(&d);
    out
}

fn referer(b: &ManagerImportBatch, i: usize) -> Option<&str> {
    b.tasks[i]
        .headers
        .iter()
        .find(|(k, _)| k == "Referer")
        .map(|(_, v)| v.as_str())
}

#[test]
fn csv_columns_chosen_by_header_name() {
    // `tab_url`, `url`'den önce: sayfa adresi indirme adresi sanılmamalı.
    let csv = "Tab_URL,URL,Target_Path\r\n\
               https://portal.example/page,https://dl.example/a.pdf,/Users/x/Downloads/a.pdf\r\n";
    let b = import_file("history.csv", csv).unwrap();
    assert_eq!(b.source, ImportSourceKind::BrowserHistory);
    assert_eq!(b.tasks.len(), 1);
    assert_eq!(b.tasks[0].url, "https://dl.example/a.pdf");
    assert_eq!(b.tasks[0].name.as_deref(), Some("a.pdf"));
    assert_eq!(referer(&b, 0), Some("https://portal.example/page"));
}

#[test]
fn csv_rfc4180_quotes_commas_escapes_and_newlines() {
    let csv = "referrer,filename,url\n\
               \"https://r.example/?a=1,b=2\",\"rapor, \"\"son\"\".pdf\",https://dl.example/r.pdf\n\
               \"https://r.example/x\",\"iki\nsatır.txt\",\"https://dl.example/two\"\n\
               \n\
               https://r.example/y,c.bin,blob:https://dl.example/123\n\
               https://r.example/z,d.bin,\n";
    // Uzantı .txt: başlıktan tanınmalı.
    let b = import_file("export.txt", csv).unwrap();
    assert_eq!(b.source, ImportSourceKind::BrowserHistory);
    assert_eq!(b.tasks.len(), 2, "{:?}", b.tasks);
    assert_eq!(b.tasks[0].url, "https://dl.example/r.pdf");
    assert_eq!(b.tasks[0].name.as_deref(), Some("rapor, \"son\".pdf"));
    assert_eq!(referer(&b, 0), Some("https://r.example/?a=1,b=2"));
    assert_eq!(b.tasks[1].url, "https://dl.example/two");
    assert_eq!(b.tasks[1].name.as_deref(), Some("iki\nsatır.txt"));
    assert_eq!(b.skipped, 2);
    assert!(
        b.issues
            .iter()
            .any(|i| i.kind == ImportIssueKind::UnsupportedUrl)
    );
    assert!(
        b.issues
            .iter()
            .any(|i| i.kind == ImportIssueKind::MissingUrl)
    );
}

#[test]
fn csv_semicolon_and_windows_paths() {
    let csv = "url;target_path\nhttps://dl.example/s.zip;C:\\Users\\x\\Downloads\\s.zip\n";
    let b = import_file("h.csv", csv).unwrap();
    assert_eq!(b.tasks.len(), 1);
    assert_eq!(b.tasks[0].name.as_deref(), Some("s.zip"));
}

#[test]
fn csv_errors_are_explicit() {
    let no_url = import_file("h.csv", "tab_url,filename\nhttps://p.example,a.bin\n");
    assert_eq!(no_url.unwrap_err(), ImportError::CsvMissingUrlColumn);
    let unclosed = import_file("h.csv", "url,filename\n\"https://dl.example/a,a.bin\n");
    assert_eq!(unclosed.unwrap_err(), ImportError::CsvUnclosedQuote);
}

#[test]
fn jdownloader_json_array_and_single_object() {
    let arr = r#"[
        {"text":"https://f.example/one.rar","filename":"bir.rar","downloadFolder":"/tmp/jd","packageName":"Paket","extractPasswords":["s1"]},
        {"text":"https://f.example/a.part1.rar\nhttps://f.example/a.part2.rar","filename":"ayni.rar","packageName":"Çoklu"}
    ]"#;
    let b = import_file("liste.crawljob", arr).unwrap();
    assert_eq!(b.source, ImportSourceKind::JDownloaderCrawljob);
    assert_eq!(b.tasks.len(), 3);
    assert_eq!(b.tasks[0].name.as_deref(), Some("bir.rar"));
    assert_eq!(b.tasks[0].dir.as_deref(), Some("/tmp/jd"));
    assert_eq!(b.tasks[0].package.as_deref(), Some("Paket"));
    assert_eq!(b.tasks[0].archive_passwords, vec!["s1"]);
    // Çok adresli blokta ad verilmez, uyarı düşülür.
    assert_eq!(b.tasks[1].name, None);
    assert_eq!(b.tasks[2].name, None);
    assert_eq!(b.tasks[2].package.as_deref(), Some("Çoklu"));
    assert!(
        b.issues
            .iter()
            .any(|i| i.kind == ImportIssueKind::FilenameIgnored && i.detail == "ayni.rar")
    );

    // Tek nesne; uzantı .json olsa da `text` anahtarından tanınır.
    let one = r#"{"text":"https://f.example/tek.iso","filename":"tek.iso"}"#;
    let b = import_file("job.json", one).unwrap();
    assert_eq!(b.source, ImportSourceKind::JDownloaderCrawljob);
    assert_eq!(b.tasks.len(), 1);
    assert_eq!(b.tasks[0].name.as_deref(), Some("tek.iso"));
}

#[test]
fn jdownloader_legacy_filename_only_for_its_own_block() {
    let jd = "\
text=https://f.example/tek.bin
filename=ozel.bin
downloadFolder=/tmp/a

text=https://f.example/x1 https://f.example/x2
filename=hepsi.bin
packageName=Çoklu
";
    let b = import_file("eski.crawljob", jd).unwrap();
    assert_eq!(b.tasks.len(), 3);
    assert_eq!(b.tasks[0].name.as_deref(), Some("ozel.bin"));
    assert_eq!(b.tasks[0].dir.as_deref(), Some("/tmp/a"));
    assert_eq!(b.tasks[1].name, None);
    assert_eq!(b.tasks[2].name, None);
    assert_eq!(b.tasks[1].dir, None, "klasör önceki bloktan sızmamalı");
    assert_eq!(b.tasks[1].package.as_deref(), Some("Çoklu"));
}

#[test]
fn aria2_rpc_uri_objects_and_plain_strings() {
    let rpc = r#"{"jsonrpc":"2.0","id":"1","result":[
        {"gid":"a1","dir":"/dl","files":[{"path":"/dl/film.mkv","uris":[
            {"uri":"https://mirror2.example/film.mkv","status":"waiting"},
            {"uri":"https://mirror1.example/film.mkv","status":"used"}]}]},
        {"gid":"a2","uris":[{"uri":"https://x.example/b.zip","status":"used"}],"out":"b.zip"},
        {"gid":"a3","uris":["https://x.example/c.zip"]},
        {"gid":"a4","files":[{"path":"","uris":[]}]}
    ]}"#;
    let b = import_file("aria2.json", rpc).unwrap();
    assert_eq!(b.source, ImportSourceKind::MotrixJson);
    assert_eq!(b.tasks.len(), 3);
    assert_eq!(b.tasks[0].url, "https://mirror1.example/film.mkv");
    assert_eq!(b.tasks[0].name.as_deref(), Some("film.mkv"));
    assert_eq!(b.tasks[0].dir.as_deref(), Some("/dl"));
    assert_eq!(b.tasks[1].url, "https://x.example/b.zip");
    assert_eq!(b.tasks[2].url, "https://x.example/c.zip");
    assert_eq!(b.skipped, 1);
    assert_eq!(b.issues[0].kind, ImportIssueKind::MissingUrl);

    // Motrix dışa aktarımı: `tasks` altında `uris` nesneleri.
    let motrix =
        r#"{"tasks":[{"uris":[{"uri":"https://m.example/d.iso","status":"used"}],"dir":"/m"}]}"#;
    let b = import_file("motrix.json", motrix).unwrap();
    assert_eq!(b.tasks.len(), 1);
    assert_eq!(b.tasks[0].url, "https://m.example/d.iso");
}

#[test]
fn unrecognized_formats_error_instead_of_silent_zero() {
    for (name, body) in [
        (
            "notlar.txt",
            "merhaba dünya\nbu bir indirme listesi değil\n",
        ),
        ("x.json", r#"{"foo": 1, "bar": [1, 2]}"#),
        ("y.json", r#"[{"a": 1}, {"b": 2}]"#),
        ("bos.crawljob", "# yalnızca yorum\nautoStart=true\n"),
    ] {
        let e = import_file(name, body).unwrap_err();
        assert_eq!(e, ImportError::Unrecognized, "{name}");
        assert!(e.to_string().contains("Bu dosya biçimi tanınmadı"));
        assert!(e.message(true).contains("not recognized"));
    }
    assert_eq!(
        import_file("a.txt", "  \n").unwrap_err(),
        ImportError::Empty
    );
    assert!(matches!(
        import_file("a.json", "{bozuk").unwrap_err(),
        ImportError::InvalidJson(_)
    ));
}

#[test]
fn aria2_session_still_works_and_picks_supported_mirror() {
    let s =
        "sftp://eski.example/a.iso\thttps://yeni.example/a.iso\n  out=a.iso\nfile:///etc/passwd\n";
    let b = import_file("aria2.session", s).unwrap();
    assert_eq!(b.source, ImportSourceKind::Aria2Session);
    assert_eq!(b.tasks.len(), 1);
    assert_eq!(b.tasks[0].url, "https://yeni.example/a.iso");
    assert_eq!(b.skipped, 1);
}

#[test]
fn vet_import_dir_rules() {
    let root = tmp_dir("dir");
    let default = root.join("indirilenler");
    let other = root.join("baska");
    std::fs::create_dir_all(&default).unwrap();
    std::fs::create_dir_all(&other).unwrap();

    assert_eq!(
        vet_import_dir("goreli/klasor", &default),
        Err(ImportDirRejection::Relative)
    );
    let dotdot = format!("{}/../baska", default.display());
    assert_eq!(
        vet_import_dir(&dotdot, &default),
        Err(ImportDirRejection::ParentRef)
    );
    let missing = root.join("yok");
    assert_eq!(
        vet_import_dir(missing.to_str().unwrap(), &default),
        Err(ImportDirRejection::Missing)
    );
    let file = root.join("dosya.txt");
    std::fs::write(&file, b"x").unwrap();
    assert_eq!(
        vet_import_dir(file.to_str().unwrap(), &default),
        Err(ImportDirRejection::Missing)
    );
    let hidden = root.join(".gizli");
    std::fs::create_dir_all(&hidden).unwrap();
    assert_eq!(
        vet_import_dir(hidden.to_str().unwrap(), &default),
        Err(ImportDirRejection::Protected)
    );
    #[cfg(unix)]
    assert_eq!(
        vet_import_dir("/etc", &default),
        Err(ImportDirRejection::Protected)
    );

    let ok = vet_import_dir(other.to_str().unwrap(), &default).unwrap();
    assert_eq!(ok, std::fs::canonicalize(&other).unwrap());
    assert!(
        std::fs::read_dir(&other).unwrap().next().is_none(),
        "yazma denemesi dosya bırakmamalı"
    );
    assert!(vet_import_dir(default.to_str().unwrap(), &default).is_ok());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro = root.join("salt-okunur");
        std::fs::create_dir_all(&ro).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
        // root kullanıcısı izinleri aşar; o durumda bu denetim anlamsız.
        let can_write = std::fs::write(ro.join("t"), b"x").is_ok();
        if !can_write {
            assert_eq!(
                vet_import_dir(ro.to_str().unwrap(), &default),
                Err(ImportDirRejection::NotWritable)
            );
        }
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let _ = std::fs::remove_dir_all(&root);
}
