//! Elle deneme için FTPS sunucusu (A14): `deneme` / `parola` girişli, şifreli (AUTH TLS),
//! bağlantı başına 3 MB/sn hızlı 48 MB'lık dosya. Adresi ve sertifika parmak izini yazar,
//! Ctrl-C'ye kadar açık kalır.
//!
//! `cargo run -p akis-lab --example ftp` — `-- --anonim` verilirse giriş istemez; uygulamada
//! denerken parola anahtar zincirine yazılmasın diye bunu kullanın.

use akis_lab::content;
use akis_lab::ftp::{FtpFaults, HOME, Tls, start};

#[tokio::main]
async fn main() {
    let anon = std::env::args().any(|a| a == "--anonim");
    let lab = start(
        vec![(&format!("{HOME}/pub/deneme.bin"), content(48 << 20))],
        FtpFaults {
            login: (!anon).then(|| ("deneme".into(), "parola".into())),
            tls: Tls::Required,
            rate: 3 << 20,
            ..Default::default()
        },
    )
    .await;
    let fp: String = {
        use std::io::Write;
        let mut c = std::process::Command::new("shasum")
            .args(["-a", "256"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("shasum");
        c.stdin.take().unwrap().write_all(&lab.cert_der).unwrap();
        let out = c.wait_with_output().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string()
    };
    println!("{}", lab.url("ftpes", "pub/deneme.bin"));
    if anon {
        println!("giriş: anonim");
    } else {
        println!("giriş: deneme / parola");
    }
    println!("parmak izi: {fp}");
    tokio::signal::ctrl_c().await.ok();
}
