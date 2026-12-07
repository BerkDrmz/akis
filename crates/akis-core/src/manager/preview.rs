//! İndirilirken önizleme (B07): sıralı indirme ve oynatıcıya verilebilen geçici kopya.
//!
//! Sıralı kipte bağlantılar dosyayı baştan sona ardışık parçalarla alır; böylece yarım dosyanın
//! başı kesintisiz büyür. "Önizle" bu kesintisiz başı geçici klasöre kopyalar (yarım dosyaya
//! dokunmadan); oynatıcı o kopyayı açar. Kopyalar `preview_dir` altındadır ve uygulama
//! açılışta temizler.

use std::io::{Read, Write};
use std::path::PathBuf;

use serde::Serialize;

use super::{Manager, ManagerError};
use crate::download::saved_prefix;
use crate::state::{DownloadId, Record, Status};
use crate::storage::PART_SUFFIX;

/// Bundan kısa baş önizlenmez (oynatıcılar başlığı bile okuyamaz).
pub const MIN_PREVIEW: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub path: PathBuf,
    /// Kopyalanan kesintisiz baş (bitmişse dosyanın tamamı).
    pub bytes: u64,
    pub total: Option<u64>,
    /// Dosya tamamlanmış; kopya değil, kendisi.
    pub complete: bool,
}

impl Manager {
    /// Önizleme kopyalarının klasörü (testler değiştirir).
    pub fn set_preview_dir(&self, dir: PathBuf) {
        *self.preview_dir.write().unwrap() = dir;
    }

    /// Eski önizleme kopyalarını siler.
    pub fn clear_previews(&self) {
        let _ = std::fs::remove_dir_all(&*self.preview_dir.read().unwrap());
    }

    /// Sıralı indirmeyi açar/kapatır. Sürüyorsa durdurulup yeni ayarla hemen yeniden başlatılır
    /// (eldeki kısım korunur).
    pub fn set_sequential(&self, id: DownloadId, on: bool) -> Result<Record, ManagerError> {
        let rec = self.store.get(id)?;
        if rec.status == Status::Done {
            return Err(ManagerError::Finished);
        }
        if rec.settings.sequential == on {
            return Ok(rec);
        }
        let settings = crate::rules::DownloadSettings {
            sequential: on,
            ..rec.settings.clone()
        };
        self.store.set_settings(id, &settings, rec.connections)?;
        if self.is_active(id) {
            self.relaunch.lock().unwrap().insert(id);
            self.pause(id);
        }
        self.emit_record(id);
        Ok(self.store.get(id)?)
    }

    /// Önizlenebilecek dosya: bitmişse kendisi, değilse yarım dosyanın kesintisiz başının kopyası.
    pub fn preview(&self, id: DownloadId) -> Result<Preview, ManagerError> {
        let rec = self.store.get(id)?;
        if rec.status == Status::Done {
            let path = rec.path.filter(|p| p.is_file()).ok_or_else(|| {
                ManagerError::Refused("Dosya diskte yok; taşınmış veya silinmiş olabilir.".into())
            })?;
            return Ok(Preview {
                path,
                bytes: rec.size.unwrap_or(0),
                total: rec.size,
                complete: true,
            });
        }
        let not_yet = || {
            ManagerError::Refused("Önizleme için henüz yeterince inmedi; biraz bekleyin.".into())
        };
        let name = rec.name.clone().ok_or_else(not_yet)?;
        let part = rec.dir.join(format!("{name}{PART_SUFFIX}"));
        if !part.is_file() {
            return Err(not_yet());
        }
        // Devam bilgisi yoksa tek akışla iniyordur: inen kısım baştan kesintisizdir.
        let prefix = saved_prefix(&rec.dir, &name).unwrap_or(rec.downloaded);
        let len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let bytes = prefix.min(len);
        if bytes < MIN_PREVIEW {
            return Err(not_yet());
        }
        let dir = self.preview_dir.read().unwrap().clone();
        std::fs::create_dir_all(&dir).map_err(|e| ManagerError::Refused(e.to_string()))?;
        let (stem, ext) = match name.rfind('.') {
            Some(i) if i > 0 => (&name[..i], &name[i..]),
            _ => (name.as_str(), ""),
        };
        let target = dir.join(format!("{stem} (önizleme {id}){ext}"));
        let copy = || -> std::io::Result<()> {
            let mut src = std::fs::File::open(&part)?.take(bytes);
            let mut dst = std::fs::File::create(&target)?;
            std::io::copy(&mut src, &mut dst)?;
            dst.flush()
        };
        copy().map_err(|e| ManagerError::Refused(format!("Önizleme kopyası yazılamadı: {e}")))?;
        Ok(Preview {
            path: target,
            bytes,
            total: rec.size,
            complete: false,
        })
    }
}
