//! Sunucu konumu tablosunu (C03) açar: `data/geo-country.bin.gz` (depoda küçük, farkla
//! saklanmış) → `OUT_DIR` altında doğrudan ikili aramaya hazır diziler. Bunlar `geo.rs`'te
//! `include_bytes!` ile gömülür; çalışırken açma ya da yığında kopya gerekmez, sayfalar
//! yalnızca bakılan yerden belleğe gelir.
//!
//! Girdi biçimi (`examples/geo_table.rs` üretir), sayılar küçük sonlu:
//! `AKGEO1\n`, u8 uzunluk + kaynak adı, u16 ülke sayısı + 2'şer harf, sonra IPv4 ve IPv6 için
//! u32 sayı + (varint başlangıç farkı, u8 ülke sırası) çiftleri. IPv6 başlangıcı /64 önekidir.
//!
//! Çıktı: `geo_source.txt`, `geo_codes.bin` (2'şer harf), `geo_v4.bin` (u32 başlangıçlar),
//! `geo_v4c.bin` (u8 ülke sırası), `geo_v6.bin` (u64), `geo_v6c.bin`.

use std::io::Read;
use std::path::Path;

const INPUT: &str = "data/geo-country.bin.gz";

fn main() {
    println!("cargo:rerun-if-changed={INPUT}");
    println!("cargo:rerun-if-changed=build.rs");
    // Kalıcı deposu Fjall olan platformlar; ötekiler (Linux) SQLite kullanır.
    println!("cargo:rustc-check-cfg=cfg(fjall)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if matches!(os.as_str(), "macos" | "windows") {
        println!("cargo:rustc-cfg=fjall");
    }
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    let out = Path::new(&out);
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(INPUT).expect("konum tablosu yok"))
        .read_to_end(&mut data)
        .expect("konum tablosu açılamadı");
    let mut r = Reader { data: &data, at: 0 };
    assert_eq!(r.take(7), b"AKGEO1\n", "konum tablosu biçimi tanınmadı");
    let n = r.take(1)[0] as usize;
    let source = r.take(n).to_vec();
    let codes = u16::from_le_bytes(r.take(2).try_into().unwrap()) as usize;
    let code_bytes = r.take(codes * 2).to_vec();
    let (v4, v4c) = r.ranges(4);
    let (v6, v6c) = r.ranges(8);
    assert_eq!(r.at, data.len(), "konum tablosunun sonunda fazlalık var");
    for (name, bytes) in [
        ("geo_source.txt", &source),
        ("geo_codes.bin", &code_bytes),
        ("geo_v4.bin", &v4),
        ("geo_v4c.bin", &v4c),
        ("geo_v6.bin", &v6),
        ("geo_v6c.bin", &v6c),
    ] {
        std::fs::write(out.join(name), bytes).expect("yazılamadı");
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> &[u8] {
        let s = &self.data[self.at..self.at + n];
        self.at += n;
        s
    }

    fn varint(&mut self) -> u64 {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.take(1)[0];
            n |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return n;
            }
        }
        panic!("konum tablosunda bozuk sayı");
    }

    /// `width` baytlık küçük sonlu başlangıçlar ve ülke sıraları.
    fn ranges(&mut self, width: usize) -> (Vec<u8>, Vec<u8>) {
        let count = u32::from_le_bytes(self.take(4).try_into().unwrap()) as usize;
        let (mut starts, mut codes) =
            (Vec::with_capacity(count * width), Vec::with_capacity(count));
        let mut at = 0u64;
        for _ in 0..count {
            at += self.varint();
            starts.extend_from_slice(&at.to_le_bytes()[..width]);
            codes.push(self.take(1)[0]);
        }
        (starts, codes)
    }
}
