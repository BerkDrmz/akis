//! ZIP önizleme köprüsü (A06): arşivin içindekiler ve seçilenleri açma.

use std::path::PathBuf;

use akis_core::zip::{Extracted, ZipListing};
use serde::Serialize;
use tauri::State;
use tauri::ipc::Channel;

use crate::Mgr;
use crate::adding::InspectError;

/// Açma ilerlemesi: girdinin sırası ve indirilen (sıkıştırılmış) bayt.
#[derive(Clone, Serialize)]
pub struct ZipProgress {
    index: usize,
    bytes: u64,
}

#[tauri::command]
pub(crate) async fn zip_list(m: State<'_, Mgr>, url: String) -> Result<ZipListing, InspectError> {
    m.zip_list(&url).await.map_err(InspectError::from)
}

#[tauri::command]
pub(crate) async fn zip_extract(
    m: State<'_, Mgr>,
    url: String,
    indices: Vec<usize>,
    dir: Option<PathBuf>,
    on_progress: Channel<ZipProgress>,
) -> Result<Vec<Extracted>, InspectError> {
    let m = m.inner().clone();
    m.zip_extract(&url, &indices, dir, &|index, bytes| {
        let _ = on_progress.send(ZipProgress { index, bytes });
    })
    .await
    .map_err(InspectError::from)
}

#[tauri::command]
pub(crate) fn cancel_zip(m: State<'_, Mgr>) {
    m.cancel_zip();
}
