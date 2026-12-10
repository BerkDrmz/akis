//! Sunucu konumu tablosunu (C03) DB-IP "IP to Country Lite" CSV'sinden üretir.
//!
//! ```text
//! cargo run -p akis-core --example geo_table -- dbip-country-lite-AAAA-AA.csv.gz \
//!     crates/akis-core/data/geo-country.bin.gz dbip-country-lite-AAAA-AA
//! ```
//!
//! Kaynak: <https://db-ip.com/db/download/ip-to-country-lite> (CC BY 4.0, "IP Geolocation by
//! DB-IP" atfı Hakkında → Lisanslar'da). Biçim `build.rs`'te açıklanır: aynı ülkeli komşu
//! aralıklar birleşir, IPv6 /64 önekine indirilir, başlangıçlar farkla (varint) saklanır.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::IpAddr;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, source] = args.as_slice() else {
        eprintln!("kullanım: geo_table GİRDİ.csv[.gz] ÇIKTI.bin.gz KAYNAK-ADI");
        std::process::exit(2);
    };
    let file = std::fs::File::open(input).expect("girdi açılamadı");
    let reader: Box<dyn Read> = if input.ends_with(".gz") {
        Box::new(flate2::read::GzDecoder::new(file))
    } else {
        Box::new(file)
    };
    let mut v4: Vec<(u64, String)> = Vec::new();
    let mut v6: Vec<(u64, String)> = Vec::new();
    for line in BufReader::new(reader).lines() {
        let line = line.expect("okunamadı");
        let mut parts = line.trim().split(',');
        let (Some(start), Some(_end), Some(code)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let start: IpAddr = start.parse().expect("geçersiz adres");
        let code = code.trim_matches('"').to_ascii_uppercase();
        assert!(code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()));
        let (list, key) = match start {
            IpAddr::V4(a) => (&mut v4, u32::from(a) as u64),
            IpAddr::V6(a) => (&mut v6, (u128::from(a) >> 64) as u64),
        };
        match list.last_mut() {
            Some((_, c)) if *c == code => {}
            // /64'ten küçük aralık: aynı önekteki sonraki kayıt öncekinin yerini alır.
            Some((s, c)) if *s == key => *c = code,
            _ => list.push((key, code)),
        }
    }
    let mut codes: Vec<String> = v4.iter().chain(&v6).map(|(_, c)| c.clone()).collect();
    codes.sort();
    codes.dedup();
    assert!(codes.len() <= 256);
    let index = |c: &str| codes.binary_search_by(|x| x.as_str().cmp(c)).unwrap() as u8;

    let mut out = Vec::new();
    out.extend_from_slice(b"AKGEO1\n");
    out.push(source.len() as u8);
    out.extend_from_slice(source.as_bytes());
    out.extend_from_slice(&(codes.len() as u16).to_le_bytes());
    for c in &codes {
        out.extend_from_slice(c.as_bytes());
    }
    for list in [&v4, &v6] {
        out.extend_from_slice(&(list.len() as u32).to_le_bytes());
        let mut prev = 0u64;
        for (start, code) in list {
            varint(&mut out, start - prev);
            prev = *start;
            out.push(index(code));
        }
    }
    let mut gz = flate2::write::GzEncoder::new(
        std::fs::File::create(output).expect("çıktı yazılamadı"),
        flate2::Compression::best(),
    );
    gz.write_all(&out).unwrap();
    gz.finish().unwrap();
    println!(
        "{} ülke, {} IPv4 ve {} IPv6 aralığı → {output}",
        codes.len(),
        v4.len(),
        v6.len()
    );
}

fn varint(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}
