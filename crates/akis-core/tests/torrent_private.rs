//! Özel torrent (BEP 27) yalnızca kendi tracker'larına duyurulur: genel ve kullanıcının
//! listesindeki tracker'lar eklenmez (ağ kullanılmaz; torrentler duraklatılmış eklenir).

use std::sync::Arc;

use akis_core::manager::torrent::{TorrentAddOptions, TorrentSettings, create_torrent};
use akis_core::{Manager, Store};

const OWN: &str = "https://ozel.example.org/announce";
const PUBLIC: &str = "udp://genel.example.net:1337/announce";
const CUSTOM: &str = "https://benim.example.com/announce";

#[tokio::test]
async fn private_torrents_keep_only_their_own_trackers() {
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::new(
        Arc::new(Store::in_memory().unwrap()),
        dir.path().to_path_buf(),
    )
    .unwrap();
    m.set_torrent_settings(TorrentSettings {
        public_trackers: vec![PUBLIC.into()],
        custom_trackers: vec![CUSTOM.into()],
        ..Default::default()
    })
    .unwrap();
    let add = |name: &str, private: bool| {
        let src = dir.path().join(name);
        std::fs::write(&src, name.repeat(1000)).unwrap();
        let (bytes, _) = create_torrent(&src, &[OWN.into()], None, private, None).unwrap();
        let opts = TorrentAddOptions {
            start_paused: true,
            save_dir: Some(dir.path().join("inen")),
            ..Default::default()
        };
        m.add_torrent_bytes(&bytes, opts).unwrap().id
    };
    let urls = |id: u64| -> Vec<String> {
        let list = m.list_torrents();
        let t = list.iter().find(|t| t.id == id).unwrap();
        t.trackers.iter().map(|t| t.url.clone()).collect()
    };
    let private = add("ozel.bin", true);
    let open = add("acik.bin", false);
    assert_eq!(urls(private), [OWN]);
    assert_eq!(urls(open), [OWN, CUSTOM, PUBLIC]);

    // Eski sürümün eklediği genel tracker, motor başlarken kayıttan çıkar.
    m.add_torrent_tracker(private, PUBLIC).unwrap();
    assert_eq!(urls(private), [OWN, PUBLIC]);
    m.run_torrent_engine();
    assert_eq!(urls(private), [OWN]);
    assert_eq!(urls(open), [OWN, CUSTOM, PUBLIC]);
}
