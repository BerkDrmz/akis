//! İzlenen klasör (K01): `.torrent` dosyaları kendiliğinden eklenir.

mod support;

use std::fs;
use std::path::Path;
use std::sync::Arc;

use akis_core::manager::torrent::{TorrentSettings, TorrentState, create_torrent};
use akis_core::{Manager, Store};

fn torrent(root: &Path, name: &str) -> Vec<u8> {
    let src = root.join(name);
    fs::write(&src, name.repeat(5000)).unwrap();
    create_torrent(&src, &[], Some(16 * 1024), false, None)
        .unwrap()
        .0
}

fn watch(m: &Manager, dir: &Path, paused: bool) {
    m.set_torrent_settings(TorrentSettings {
        watch_dir: Some(dir.to_string_lossy().into_owned()),
        watch_start_paused: paused,
        ..Default::default()
    })
    .unwrap();
}

#[test]
fn dropped_torrents_are_added_once_and_files_stay() {
    let f = support::fixture("watch");
    let root = f.path();
    let dir = root.join("izlenen");
    let dl = root.join("inen");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&dl).unwrap();
    let store = Arc::new(Store::in_memory().unwrap());
    let m = Manager::new(store.clone(), dl.clone()).unwrap();

    // Kapalıyken (varsayılan) hiçbir klasöre bakılmaz; olmayan klasör seçilemez.
    assert_eq!(m.torrent_settings().watch_dir, None);
    assert_eq!(m.torrent_watch_tick(), 0);
    assert!(
        m.set_torrent_settings(TorrentSettings {
            watch_dir: Some(root.join("yok").to_string_lossy().into_owned()),
            ..Default::default()
        })
        .is_err()
    );
    assert_eq!(m.torrent_settings().watch_dir, None);

    // Seçim anında duranlar eklenmez.
    fs::write(dir.join("eski.torrent"), torrent(root, "eski")).unwrap();
    watch(&m, &dir, true);
    m.torrent_watch_tick();
    m.torrent_watch_tick();
    assert!(m.list_torrents().is_empty());

    // Yarım kopyalanan dosya beklenir, bitince alınır; başka uzantı ve yan dosya alınmaz.
    let bytes = torrent(root, "yeni");
    fs::write(dir.join("yeni.torrent"), &bytes[..bytes.len() / 2]).unwrap();
    fs::write(dir.join("._yeni.torrent"), b"yan").unwrap();
    fs::write(dir.join("not.txt"), b"not").unwrap();
    assert_eq!(m.torrent_watch_tick(), 0);
    fs::write(dir.join("yeni.torrent"), &bytes).unwrap();
    assert_eq!(
        m.torrent_watch_tick(),
        0,
        "boyut değişti, bir bakış daha beklenir"
    );
    assert_eq!(m.torrent_watch_tick(), 1);
    let list = m.list_torrents();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "yeni");
    assert_eq!(list[0].state, TorrentState::Paused);
    let st = m.torrent_watch_status();
    assert_eq!((st.added, st.last_added.as_deref()), (1, Some("yeni")));
    assert!(st.errors.is_empty());
    assert_eq!(fs::read(dir.join("yeni.torrent")).unwrap(), bytes);

    // Listeden silinen geri gelmez; yeniden açılışta da.
    m.delete_torrent(list[0].id, false).unwrap();
    m.torrent_watch_tick();
    m.torrent_watch_tick();
    assert!(m.list_torrents().is_empty());
    drop(m);
    let m = Manager::new(store, dl).unwrap();
    m.torrent_watch_tick();
    m.torrent_watch_tick();
    assert!(m.list_torrents().is_empty());

    // Akış kapalıyken atılan, açılınca alınır. Bozuk dosya bir kez bildirilir, düzelince alınır.
    fs::write(dir.join("kapaliyken.TORRENT"), torrent(root, "kapaliyken")).unwrap();
    fs::write(dir.join("bozuk.torrent"), b"torrent degil").unwrap();
    m.torrent_watch_tick();
    assert_eq!(m.torrent_watch_tick(), 1);
    assert_eq!(m.torrent_watch_status().errors.len(), 1);
    let e = &m.torrent_watch_status().errors[0];
    assert_eq!((e.file.as_str(), e.invalid), ("bozuk.torrent", true));
    assert_eq!(m.torrent_watch_tick(), 0);
    assert_eq!(m.torrent_watch_status().errors.len(), 1);
    fs::write(dir.join("bozuk.torrent"), torrent(root, "duzelen")).unwrap();
    m.torrent_watch_tick();
    assert_eq!(m.torrent_watch_tick(), 1);
    assert!(m.torrent_watch_status().errors.is_empty());

    // Klasör ortadan kalkarsa söylenir; kapatınca durum sıfırlanır.
    fs::remove_dir_all(&dir).unwrap();
    m.torrent_watch_tick();
    assert!(m.torrent_watch_status().dir_error.is_some());
    m.set_torrent_settings(TorrentSettings::default()).unwrap();
    m.torrent_watch_tick();
    assert_eq!(m.torrent_watch_status(), Default::default());
}

#[cfg(unix)]
#[test]
fn symlinks_in_watched_folder_are_ignored() {
    let f = support::fixture("watch-link");
    let root = f.path();
    let dir = root.join("izlenen");
    fs::create_dir_all(&dir).unwrap();
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), root.to_path_buf()).unwrap();
    watch(&m, &dir, false);
    let real = root.join("asil.torrent");
    fs::write(&real, torrent(root, "bag")).unwrap();
    std::os::unix::fs::symlink(&real, dir.join("bag.torrent")).unwrap();
    m.torrent_watch_tick();
    assert_eq!(m.torrent_watch_tick(), 0);
    assert!(m.list_torrents().is_empty());
}
