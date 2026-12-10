//! ZIP önizleme (A06): arşivin içindekileri listeleme ve seçilenleri açma.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use super::{Manager, ManagerError};
use crate::download::DownloadError;
use crate::rules::DownloadSettings;
use crate::zip::{self, Extracted, ZipListing};

impl Manager {
    fn zip_error(&self, url: &str, e: DownloadError) -> ManagerError {
        match e {
            DownloadError::Status(401) => ManagerError::LoginRequired(self.login_for(url)),
            e => e.into(),
        }
    }

    /// Sunucudaki ZIP arşivinin içindekiler listesi; arşiv indirilmez.
    pub async fn zip_list(&self, url: &str) -> Result<ZipListing, ManagerError> {
        let url = self.check_url(url)?;
        let opts = self.options_for(&url, self.default_dir.clone(), &DownloadSettings::default());
        zip::list(&opts).await.map_err(|e| self.zip_error(&url, e))
    }

    /// Seçilen girdileri `dir` klasörüne (yoksa varsayılan klasöre) açar, her birini CRC-32 ile
    /// doğrular. [`Manager::cancel_zip`] ile durdurulabilir. `progress(sıra, gelen bayt)`.
    pub async fn zip_extract(
        &self,
        url: &str,
        indices: &[usize],
        dir: Option<PathBuf>,
        progress: &(dyn Fn(usize, u64) + Sync),
    ) -> Result<Vec<Extracted>, ManagerError> {
        let url = self.check_url(url)?;
        let dir = dir.unwrap_or_else(|| self.default_dir.clone());
        std::fs::create_dir_all(&dir).map_err(DownloadError::from)?;
        let opts = self.options_for(&url, dir.clone(), &DownloadSettings::default());
        self.zip_cancel.store(false, Ordering::SeqCst);
        zip::extract(&opts, indices, &dir, &self.zip_cancel, progress)
            .await
            .map_err(|e| self.zip_error(&url, e))
    }

    /// Süren ZIP açmayı durdurur; yarımdaki dosya silinir, bitenler kalır.
    pub fn cancel_zip(&self) {
        self.zip_cancel.store(true, Ordering::SeqCst);
    }
}
