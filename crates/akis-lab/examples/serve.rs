//! Elle deneme için iki HTTPS test sunucusu: biri adı `Content-Disposition` ile veren 24 MB'lık
//! dosya, öbürü `deneme` / `parola` girişi isteyen dosya. Adresleri ve sertifika parmak izlerini
//! yazar, Ctrl-C'ye kadar açık kalır.
//!
//! `cargo run -p akis-lab --example serve`

use akis_lab::{Faults, content, start_tls};

fn fingerprint(der: &[u8]) -> String {
    // SHA-256 için ek bağımlılık almamak adına `shasum` kullanılır.
    use std::io::Write;
    let mut c = std::process::Command::new("shasum")
        .args(["-a", "256"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("shasum");
    c.stdin.take().unwrap().write_all(der).unwrap();
    let out = c.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string()
}

#[tokio::main]
async fn main() {
    let file = start_tls(
        content(24_000_000),
        Faults {
            disposition: Some("Yıllık rapor 2026.pdf".into()),
            rate: 4_000_000,
            ..Default::default()
        },
    )
    .await;
    // "deneme:parola" base64 ile.
    let locked = start_tls(
        content(3_000_000),
        Faults {
            require_auth: Some("Basic ZGVuZW1lOnBhcm9sYQ==".into()),
            ..Default::default()
        },
    )
    .await;
    println!(
        "DOSYA {} {}",
        file.url("indir?id=42"),
        fingerprint(&file.cert_der)
    );
    println!(
        "GIRIS {} {}",
        locked.url("ozel/arsiv.zip"),
        fingerprint(&locked.cert_der)
    );
    tokio::signal::ctrl_c().await.ok();
}
