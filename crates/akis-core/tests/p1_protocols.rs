//! §13 #16: WebDAV (PROPFIND + GET), AWS S3 SigV4 / presigned URL, SFTP & SMB testleri.

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::manager::protocols::{
    S3Config, build_sftp_scp_args, parse_s3_uri, parse_sftp_url, parse_smb_url, presign_s3_get,
    s3_download_object, sign_s3_v4, webdav_download_file, webdav_list,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-p1-proto-{tag}-{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn p1_webdav_propfind_and_download() {
    let dir = tmp_dir("webdav");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut s, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            if req.starts_with("PROPFIND ") {
                let body = r#"<?xml version="1.0" encoding="utf-8"?>
<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/dav/</d:href>
    <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/rapor.pdf</d:href>
    <d:propstat><d:prop>
      <d:displayname>rapor.pdf</d:displayname>
      <d:getcontentlength>15</d:getcontentlength>
      <d:getcontenttype>application/pdf</d:getcontenttype>
    </d:prop></d:propstat>
  </d:response>
</d:multistatus>"#;
                let resp = format!(
                    "HTTP/1.1 207 Multi-Status\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            } else if req.starts_with("GET /dav/rapor.pdf") {
                let payload = b"WebDAV-PDF-DATA";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
                let _ = s.write_all(payload).await;
            }
        }
    });

    let client = reqwest::Client::new();
    let entries = webdav_list(&client, &format!("dav://{addr}/dav/"), None)
        .await
        .unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries[0].is_dir);
    assert!(!entries[1].is_dir);
    assert_eq!(entries[1].name, "rapor.pdf");
    assert_eq!(entries[1].size, Some(15));

    let out = dir.join("rapor.pdf");
    let n = webdav_download_file(&client, &entries[1].url, None, &out)
        .await
        .unwrap();
    assert_eq!(n, 15);
    assert_eq!(fs::read(&out).unwrap(), b"WebDAV-PDF-DATA");

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn p1_s3_sigv4_presigned_url_and_download() {
    let dir = tmp_dir("s3");
    let (bucket, key) = parse_s3_uri("s3://akis-releases/v0.8/app.tar.gz").unwrap();
    assert_eq!(bucket, "akis-releases");
    assert_eq!(key, "v0.8/app.tar.gz");

    // Deterministik SigV4 imza + presigned URL doğrulama.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{addr}"),
        region: "eu-central-1".into(),
        bucket: "my-bucket".into(),
        access_key: "AKIAEXAMPLEKEY".into(),
        secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
        session_token: None,
        path_style: true,
    };

    let signed = sign_s3_v4(&cfg, "GET", "dir/test.bin", &[], "20261211T090000Z").unwrap();
    assert_eq!(signed.signature.len(), 64);
    assert!(signed.headers.iter().any(|(k, v)| k == "Authorization"
        && v.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAEXAMPLEKEY/20261211/eu-central-1/s3/aws4_request"
        )));

    let presigned = presign_s3_get(&cfg, "dir/test.bin", 900, "20261211T090000Z").unwrap();
    assert!(presigned.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
    assert!(presigned.contains("X-Amz-Expires=900"));
    assert!(presigned.contains("X-Amz-Signature="));

    // Canlı S3 mock sunucusu: hem SigV4 header'lı GET hem Presigned URL GET doğrulanır.
    tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut s, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            let authed =
                req.contains("authorization: aws4-hmac-sha256") || req.contains("x-amz-signature=");
            if authed {
                let payload = b"S3-SIGV4-OK";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
                let _ = s.write_all(payload).await;
            } else {
                let _ = s
                    .write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
            }
        }
    });

    let client = reqwest::Client::new();
    let out = dir.join("test.bin");
    let n = s3_download_object(&client, &cfg, "dir/test.bin", &out)
        .await
        .unwrap();
    assert_eq!(n, 11);
    assert_eq!(fs::read(&out).unwrap(), b"S3-SIGV4-OK");

    let pre_resp = client.get(&presigned).send().await.unwrap();
    assert_eq!(pre_resp.status(), 200);
    assert_eq!(pre_resp.bytes().await.unwrap().as_ref(), b"S3-SIGV4-OK");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p1_sftp_and_smb_url_validation_and_option_injection_defense() {
    let sftp =
        parse_sftp_url("sftp://berk@files.example.com:2222/srv/data/archive.tar.zst").unwrap();
    assert_eq!(sftp.user.as_deref(), Some("berk"));
    assert_eq!(sftp.port, 2222);
    assert_eq!(sftp.remote_path, "/srv/data/archive.tar.zst");

    let args = build_sftp_scp_args(&sftp, std::path::Path::new("/tmp/a.tar.zst"), None);
    assert!(args.contains(&"BatchMode=yes".to_string()));
    assert!(args.contains(&"--".to_string()));

    // SSH/SFTP seçenek enjeksiyonu reddedilir!
    assert!(parse_sftp_url("sftp://-oProxyCommand=evil@host/file").is_err());
    assert!(parse_sftp_url("sftp://-evil.host/file").is_err());

    let smb = parse_smb_url("smb://nas.local/media/films/demo.mkv").unwrap();
    assert_eq!(smb.host, "nas.local");
    assert_eq!(smb.port, 445);
    assert_eq!(smb.share, "media");
    assert_eq!(smb.rel_path, "films/demo.mkv");
    // Yol aşımı reddedilir!
    assert!(parse_smb_url("smb://nas.local/media/../../etc/passwd").is_err());
}
