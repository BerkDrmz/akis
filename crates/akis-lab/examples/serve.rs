//! Elle deneme için iki HTTPS test sunucusu: biri adı `Content-Disposition` ile, SHA-256 özetini
//! `Repr-Digest` ile veren 24 MB'lık dosya, öbürü `deneme` / `parola` girişi isteyen dosya. Adresleri ve sertifika parmak izlerini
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

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[tokio::main]
async fn main() {
    let body = content(24_000_000);
    let digest = base64(&hex_bytes(&fingerprint(&body)));
    let file = start_tls(
        body,
        Faults {
            disposition: Some("Yıllık rapor 2026.pdf".into()),
            extra_headers: vec![("Repr-Digest".into(), format!("sha-256=:{digest}:"))],
            // Arayüzde süren durumları görmek için yavaşlatılabilir.
            rate: std::env::var("AKIS_LAB_RATE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4_000_000),
            ..Default::default()
        },
    )
    .await;
    // Küçük resim denemesi için gerçek bir resim.
    let image = start_tls(
        include_bytes!("../../../apps/desktop/src-tauri/icons/128x128@2x.png").to_vec(),
        Faults::default(),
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
        "RESIM {} {}",
        image.url("simge.png"),
        fingerprint(&image.cert_der)
    );
    println!(
        "GIRIS {} {}",
        locked.url("ozel/arsiv.zip"),
        fingerprint(&locked.cert_der)
    );
    tokio::signal::ctrl_c().await.ok();
}
