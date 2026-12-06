//! Kategoriler (MDM F01, F02): dosya türüne ve siteye göre sınıflandırma, kategori klasörü.
//!
//! Yerleşik kategoriler yeniden adlandırılabilir, türleri değiştirilebilir, silinebilir;
//! "yerleşikleri geri yükle" eksik olanları varsayılan haliyle geri ekler. Hiçbirine uymayan
//! dosya [`GENERAL`] kategorisine düşer (o kategori silinmişse kategorisiz kalır).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::rules::site_matches;

/// Hiçbir kategoriye uymayan dosyaların kategorisi.
pub const GENERAL: &str = "general";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    /// Kalıcı kimlik (yerleşiklerde sabit, kullanıcınınkilerde addan türetilir).
    pub id: String,
    pub name: String,
    /// Küçük harf, noktasız uzantılar (`tar.gz` gibi çok parçalılar dahil).
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Site kalıpları (site kurallarıyla aynı söz dizimi). Uzantıdan önce bakılır.
    #[serde(default)]
    pub sites: Vec<String>,
    /// Bu kategorinin kaydetme klasörü; yoksa genel indirme klasörü.
    #[serde(default)]
    pub dir: Option<PathBuf>,
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CategoryError {
    #[error("kategori adı boş olamaz")]
    EmptyName,
    #[error("aynı kimlikte iki kategori var: {0}")]
    Duplicate(String),
    #[error("geçersiz uzantı: {0}")]
    BadExtension(String),
    #[error("kategori klasörü tam yol olmalı: {0}")]
    RelativeDir(String),
}

fn builtin(id: &str, name: &str, exts: &str) -> Category {
    Category {
        id: id.into(),
        name: name.into(),
        extensions: exts.split_whitespace().map(str::to_string).collect(),
        sites: vec![],
        dir: None,
        builtin: true,
    }
}

/// Yerleşik kategoriler; tür listeleri bilerek geniş tutuldu (F01).
pub fn defaults() -> Vec<Category> {
    vec![
        builtin(
            "compressed",
            "Sıkıştırılmış",
            "zip rar 7z tar gz tgz bz2 tbz2 xz txz zst tzst lz lzma z cab arj ace lzh sit sitx \
             tar.gz tar.bz2 tar.xz tar.zst cpio",
        ),
        builtin(
            "documents",
            "Belgeler",
            "pdf doc docx odt rtf txt md tex xls xlsx ods csv tsv ppt pptx odp key pages numbers \
             xps djvu ps eps json xml yaml yml",
        ),
        builtin("ebooks", "E-kitaplar", "epub mobi azw azw3 fb2 cbz cbr lit"),
        builtin(
            "music",
            "Müzik",
            "mp3 m4a aac flac alac wav aiff aif ogg oga opus wma mid midi ape wv dsf",
        ),
        builtin(
            "video",
            "Video",
            "mp4 m4v mkv webm mov avi wmv flv mpg mpeg ts m2ts mts 3gp ogv vob rm rmvb",
        ),
        builtin(
            "images",
            "Resimler",
            "jpg jpeg png gif webp avif heic heif bmp tif tiff svg ico psd raw cr2 cr3 nef arw dng",
        ),
        builtin(
            "programs",
            "Programlar",
            "exe msi msix msixbundle appx appxbundle pkg mpkg dmg app apk apks xapk aab ipa \
             appimage deb rpm flatpak snap run bin sh bat cmd jar",
        ),
        builtin(
            "disk-images",
            "Disk kalıpları",
            "iso img vhd vhdx vmdk qcow2 vdi ova ovf wim esd",
        ),
        builtin(
            "ai-models",
            "Yapay zekâ modelleri ve veri setleri",
            "gguf ggml safetensors ckpt pt pth bin onnx tflite mlmodel mlpackage h5 keras pb \
             npz npy parquet arrow feather",
        ),
        builtin(
            "3d",
            "3D ve CAD",
            "glb gltf stl obj fbx 3mf step stp iges igs dwg dxf blend usdz usd ply",
        ),
        builtin("torrent", "Torrent", "torrent"),
        builtin(GENERAL, "Genel", ""),
    ]
}

/// Addan küçük harfli uzantı adayları, uzundan kısaya: `a.tar.gz` → `tar.gz`, `gz`.
pub(crate) fn extensions_of(name: &str) -> Vec<String> {
    let lower = name.to_lowercase();
    let parts: Vec<&str> = lower.split('.').collect();
    if parts.len() < 2 {
        return vec![];
    }
    let mut out = Vec::new();
    if parts.len() >= 3 {
        out.push(format!(
            "{}.{}",
            parts[parts.len() - 2],
            parts[parts.len() - 1]
        ));
    }
    out.push(parts[parts.len() - 1].to_string());
    out
}

/// Adresin son yol parçası (ad henüz bilinmiyorsa sınıflandırma için).
pub fn name_from_url(url: &url::Url) -> Option<String> {
    let last = url.path_segments()?.rev().find(|s| !s.is_empty())?;
    Some(
        percent_encoding::percent_decode_str(last)
            .decode_utf8_lossy()
            .into_owned(),
    )
}

/// Önce site kalıbı tutan ilk kategori, sonra uzantısı tutan ilk kategori (çok parçalı uzantı
/// önce), yoksa Genel (silinmişse `None`).
pub fn classify<'a>(
    list: &'a [Category],
    name: Option<&str>,
    url: Option<&url::Url>,
) -> Option<&'a Category> {
    if let Some(u) = url
        && let Some(c) = list
            .iter()
            .find(|c| c.sites.iter().any(|s| site_matches(s, u)))
    {
        return Some(c);
    }
    let from_url = url.and_then(name_from_url);
    let name = name.or(from_url.as_deref());
    if let Some(n) = name {
        for ext in extensions_of(n) {
            if let Some(c) = list.iter().find(|c| c.extensions.contains(&ext)) {
                return Some(c);
            }
        }
    }
    list.iter().find(|c| c.id == GENERAL)
}

/// Kullanıcının verdiği addan kimlik: küçük harf, harf/rakam dışı `-`.
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for ch in name.trim().to_lowercase().chars() {
        if ch.is_alphanumeric() {
            s.push(ch);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    s.trim_matches('-').to_string()
}

/// Listeyi düzeltir ve denetler: uzantılar küçük harf ve noktasız, kimlik yoksa addan.
pub fn normalize(list: Vec<Category>) -> Result<Vec<Category>, CategoryError> {
    let mut out: Vec<Category> = Vec::with_capacity(list.len());
    for mut c in list {
        c.name = c.name.trim().to_string();
        if c.name.is_empty() {
            return Err(CategoryError::EmptyName);
        }
        if c.id.trim().is_empty() {
            c.id = slug(&c.name);
            if c.id.is_empty() {
                c.id = format!("kategori-{}", out.len() + 1);
            }
        }
        let mut exts = Vec::new();
        for e in &c.extensions {
            let e = e
                .trim()
                .trim_start_matches("*.")
                .trim_start_matches('.')
                .to_lowercase();
            if e.is_empty() {
                continue;
            }
            if e.contains(['/', '\\', ' ']) {
                return Err(CategoryError::BadExtension(e));
            }
            if !exts.contains(&e) {
                exts.push(e);
            }
        }
        c.extensions = exts;
        c.sites = c
            .sites
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if let Some(d) = &c.dir
            && !d.is_absolute()
        {
            return Err(CategoryError::RelativeDir(d.display().to_string()));
        }
        if out.iter().any(|o| o.id == c.id) {
            return Err(CategoryError::Duplicate(c.id));
        }
        out.push(c);
    }
    Ok(out)
}

/// Eksik yerleşikleri varsayılan halleriyle geri ekler (kullanıcınınkilere dokunmaz).
pub fn restore_builtins(mut list: Vec<Category>) -> Vec<Category> {
    for d in defaults() {
        if !list.iter().any(|c| c.id == d.id) {
            // Genel hep en sonda.
            let at = list
                .iter()
                .position(|c| c.id == GENERAL)
                .unwrap_or(list.len());
            if d.id == GENERAL {
                list.push(d);
            } else {
                list.insert(at, d);
            }
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> url::Url {
        url::Url::parse(s).unwrap()
    }

    #[test]
    fn classifies_by_extension_site_and_fallback() {
        let mut list = defaults();
        let id = |n: Option<&str>, u: &str| {
            classify(&list, n, Some(&url(u)))
                .map(|c| c.id.clone())
                .unwrap_or_default()
        };
        assert_eq!(id(None, "https://e.com/a/Film.MKV"), "video");
        assert_eq!(id(None, "https://e.com/linux-6.1.tar.xz"), "compressed");
        assert_eq!(
            id(Some("model.Q4_K_M.gguf"), "https://e.com/x"),
            "ai-models"
        );
        assert_eq!(id(None, "https://e.com/app.AppImage"), "programs");
        assert_eq!(id(None, "https://e.com/kitap%20adi.epub"), "ebooks");
        assert_eq!(id(None, "https://e.com/indir?id=4"), GENERAL);
        assert_eq!(id(None, "https://e.com/"), GENERAL);

        list.insert(
            0,
            Category {
                id: "is".into(),
                name: "İş".into(),
                extensions: vec![],
                sites: vec!["*.sirket.com".into()],
                dir: Some("/tmp/is".into()),
                builtin: false,
            },
        );
        let id = |u: &str| classify(&list, None, Some(&url(u))).unwrap().id.clone();
        assert_eq!(id("https://dosya.sirket.com/rapor.pdf"), "is");
        assert_eq!(id("https://baska.com/rapor.pdf"), "documents");

        list.retain(|c| c.id != GENERAL);
        assert!(classify(&list, Some("x.unknown"), None).is_none());
    }

    #[test]
    fn normalize_cleans_and_rejects() {
        let c = normalize(vec![Category {
            id: String::new(),
            name: "  Oyun Kalıpları ".into(),
            extensions: vec![".ISO".into(), "*.bin".into(), "iso".into(), " ".into()],
            sites: vec![" ".into(), "oyun.com".into()],
            dir: None,
            builtin: false,
        }])
        .unwrap();
        assert_eq!(c[0].id, "oyun-kalıpları");
        assert_eq!(c[0].name, "Oyun Kalıpları");
        assert_eq!(c[0].extensions, ["iso", "bin"]);
        assert_eq!(c[0].sites, ["oyun.com"]);

        let base = |name: &str| Category {
            id: String::new(),
            name: name.into(),
            extensions: vec![],
            sites: vec![],
            dir: None,
            builtin: false,
        };
        assert_eq!(normalize(vec![base(" ")]), Err(CategoryError::EmptyName));
        assert!(matches!(
            normalize(vec![base("A"), base("a")]),
            Err(CategoryError::Duplicate(_))
        ));
        let mut rel = base("R");
        rel.dir = Some("göreli/klasör".into());
        assert!(matches!(
            normalize(vec![rel]),
            Err(CategoryError::RelativeDir(_))
        ));
    }

    #[test]
    fn restore_adds_only_missing_builtins_before_general() {
        let mut list = defaults();
        list.retain(|c| c.id != "video" && c.id != GENERAL);
        list[0].name = "Arşivler".into();
        list.push(Category {
            id: "benim".into(),
            name: "Benim".into(),
            extensions: vec!["xyz".into()],
            sites: vec![],
            dir: None,
            builtin: false,
        });
        let back = restore_builtins(list);
        assert_eq!(back.len(), defaults().len() + 1);
        assert_eq!(back[0].name, "Arşivler", "değiştirilen yerleşik korunur");
        assert!(back.iter().any(|c| c.id == "benim"));
        assert_eq!(back.last().unwrap().id, GENERAL);
    }
}
