use std::fs;
use std::path::Path;

use akis_core::manager::tools::{
    ToolKind, ToolUseGuard, install_verified_binary, is_tool_in_use, rollback_binary,
};
use akis_core::manager::video::{
    ClipMode, VideoChapter, build_chapter_split_args, build_clip_args, clip_filename_suffix,
    estimate_clip_size, looks_like_video_url, parse_ytdlp_json, shorten_title_for_path, vtt_to_srt,
};
use serde_json::json;
use sha2::{Digest as _, Sha256};

#[test]
fn i11_tool_sha256_install_in_use_lock_and_rollback() {
    let tmp = std::env::temp_dir().join(format!("akis-m6-tools-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let v1 = b"#!/bin/sh\necho v1\n";
    let v2 = b"#!/bin/sh\necho v2\n";
    let sha1 = hex::encode(Sha256::digest(v1));
    let sha2 = hex::encode(Sha256::digest(v2));

    // Yanlış özet reddedilir
    assert!(install_verified_binary(ToolKind::YtDlp, &tmp, v1, &"0".repeat(64)).is_err());

    // v1 kurulumu
    let path = install_verified_binary(ToolKind::YtDlp, &tmp, v1, &sha1).unwrap();
    assert_eq!(fs::read(&path).unwrap(), v1);

    // Kullanımdayken güncelleme reddedilir!
    {
        let _guard = ToolUseGuard::acquire(ToolKind::YtDlp);
        assert!(is_tool_in_use(ToolKind::YtDlp));
        assert!(install_verified_binary(ToolKind::YtDlp, &tmp, v2, &sha2).is_err());
    }
    assert!(!is_tool_in_use(ToolKind::YtDlp));

    // Serbest kalınca v2 kurulur, geri alınca v1 döner
    install_verified_binary(ToolKind::YtDlp, &tmp, v2, &sha2).unwrap();
    assert_eq!(fs::read(&path).unwrap(), v2);
    rollback_binary(ToolKind::YtDlp, &tmp).unwrap();
    assert_eq!(fs::read(&path).unwrap(), v1);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn i01_to_i14_video_metadata_drm_subtitles_chapters_clips_and_paths() {
    assert!(looks_like_video_url(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
    ));
    assert!(looks_like_video_url("https://vimeo.com/123456"));
    assert!(!looks_like_video_url("https://example.org/archive.zip"));

    let mut subs = serde_json::Map::new();
    for i in 0..22 {
        subs.insert(
            format!("l{i}"),
            json!([{ "ext": "vtt", "url": "https://s/x.vtt" }]),
        );
    }
    let sample = json!({
        "id": "abc123",
        "webpage_url": "https://youtu.be/abc123",
        "title": "Çok Uzun Bir Video Başlığı: 4K HDR Test",
        "uploader": "Kanal",
        "duration": 600.0,
        "is_live": false,
        "_has_drm": true,
        "formats": [
            {
                "format_id": "137",
                "ext": "mp4",
                "width": 1920,
                "height": 1080,
                "fps": 60.0,
                "vcodec": "avc1.640028",
                "acodec": "none",
                "filesize": 120000000
            },
            {
                "format_id": "251",
                "ext": "webm",
                "vcodec": "none",
                "acodec": "opus",
                "language": "tr",
                "tbr": 160.0
            },
            {
                "format_id": "315",
                "ext": "webm",
                "width": 3840,
                "height": 2160,
                "fps": 60.0,
                "vcodec": "vp9.2",
                "acodec": "none",
                "dynamic_range": "HDR10",
                "filesize_approx": 500000000
            }
        ],
        "subtitles": subs,
        "chapters": [
            { "title": "Giriş", "start_time": 0.0, "end_time": 45.0 },
            { "title": "Ana Bölüm", "start_time": 45.0, "end_time": 600.0 }
        ]
    });

    let info = parse_ytdlp_json(&sample, Path::new("/tmp"), None).unwrap();
    assert!(info.drm_protected);
    assert!(info.subtitle_count_warning); // > 20 altyazı uyarısı (I05)
    assert_eq!(info.audio_languages, vec!["tr"]);
    assert_eq!(info.chapters.len(), 2);
    assert!(info.formats[0].compatible_h264_aac);
    assert!(!info.formats[0].filesize_estimated);
    assert!(info.formats[1].audio_only && info.formats[1].filesize_estimated);
    assert!(info.formats[2].hdr && info.formats[2].filesize_estimated);

    // I05: VTT → SRT
    let srt = vtt_to_srt(
        "WEBVTT\n\n00:01.200 --> 00:04.500\nMerhaba dünya\n\n01:02:03.000 --> 01:02:05.500\nİkinci satır\n",
    );
    assert!(srt.contains("1\n00:00:01,200 --> 00:00:04,500\nMerhaba dünya"));
    assert!(srt.contains("2\n01:02:03,000 --> 01:02:05,500\nİkinci satır"));

    // I07: Kesim boyutu ve dosya adı soneki
    assert_eq!(
        estimate_clip_size(Some(600_000), Some(600.0), None, 60.0, 120.0),
        Some(60_000)
    );
    assert_eq!(clip_filename_suffix(75.0, 220.0), " [01-15..03-40]");

    // I06 + I07 FFmpeg argümanları
    let split = build_chapter_split_args(
        Path::new("/tmp/in.mp4"),
        &VideoChapter {
            index: 1,
            title: "Giriş".into(),
            start_secs: 0.0,
            end_secs: 45.0,
        },
        Path::new("/tmp/01.mp4"),
    );
    assert!(split.contains(&"copy".to_string()));
    let exact = build_clip_args(
        Path::new("/tmp/in.mp4"),
        10.0,
        20.0,
        ClipMode::ExactReencode,
        Path::new("/tmp/c.mp4"),
    );
    assert!(exact.contains(&"libx264".to_string()));

    // I14: Uzun başlık güvenli kısaltma (UTF-8 sınırı bozulmaz)
    let long = "ş".repeat(300);
    let short = shorten_title_for_path(&long, Path::new("/Users/test/Downloads"), "mp4");
    assert!(short.len() <= 160);
    assert!(!short.is_empty());
}
