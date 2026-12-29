//! Transport only typed Store operations, never SQL, paths to databases or lock commands.
use super::*;

#[derive(Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub(in crate::state) enum Request {
    SchemaVersion,
    Insert(NewDownload, Status),
    Get(DownloadId),
    List,
    ListPage(Option<(i64, DownloadId)>, usize),
    Active(usize),
    Settled(usize),
    FindByUrl(String),
    QueueWaiting(QueueId),
    Queues,
    Queue(QueueId),
    CreateQueue(String, usize),
    UpdateQueue(QueueId, String, usize),
    SetQueueSchedule(QueueId, Schedule),
    SetQueueRunning(QueueId, bool),
    DeleteQueue(QueueId),
    AssignQueue(Vec<DownloadId>, Option<QueueId>),
    ReorderQueue(QueueId, Vec<DownloadId>),
    SetCategory(DownloadId, Option<String>),
    SetNote(DownloadId, Option<String>),
    MarkDeleting(DownloadId, bool),
    UndoDeleting(DownloadId),
    DeletingBefore(i64),
    IsDeleting(DownloadId),
    SetStatus(DownloadId, Status, Option<String>),
    SetFailure(DownloadId, Status, Option<String>, Option<Code>),
    MarkNeedsLink(DownloadId, String),
    SetUrl(DownloadId, String),
    SetSettings(DownloadId, DownloadSettings, usize),
    Host(String),
    Hosts,
    PutHost(HostProfile),
    ForgetHost(String),
    UpdateProgress(DownloadId, u64, Option<u64>, Option<String>),
    ForgetSize(DownloadId),
    Complete(
        DownloadId,
        PathBuf,
        u64,
        String,
        Vec<Check>,
        Box<FinishMetadata>,
    ),
    Finish(DownloadId, PathBuf, u64, String, Vec<Check>),
    SetLocation(DownloadId, PathBuf, Option<String>, Option<PathBuf>),
    SetPendingName(DownloadId, Option<String>),
    AddCheck(DownloadId, Check),
    PrepareRedownload(DownloadId, Option<PathBuf>),
    ClearReplaces(DownloadId),
    Remove(DownloadId),
    Recover,
    Log(DownloadId, String, Option<String>),
    Setting(String),
    SettingsWithPrefix(String),
    RemoveSetting(String),
    SetSetting(String, serde_json::Value),
    History(DownloadId),
}

fn encode<T: Serialize>(v: T) -> Result<serde_json::Value, StoreError> {
    Ok(serde_json::to_value(v).map_err(std::io::Error::other)?)
}
impl Request {
    /// Hiçbir şeyi değiştirmez; yanıtı yitse de yeniden sorulabilir.
    pub(super) fn reads(&self) -> bool {
        use Request::*;
        matches!(
            self,
            SchemaVersion
                | Get(_)
                | List
                | ListPage(..)
                | Active(_)
                | Settled(_)
                | FindByUrl(_)
                | QueueWaiting(_)
                | Queues
                | Queue(_)
                | DeletingBefore(_)
                | IsDeleting(_)
                | Host(_)
                | Hosts
                | Setting(_)
                | SettingsWithPrefix(_)
                | History(_)
        )
    }
    pub(super) fn run(self, db: &mut Engine) -> Result<serde_json::Value, StoreError> {
        match self {
            Self::SchemaVersion => encode(db.schema_version()?),
            Self::Insert(d, status) => encode(db.insert(&d, status)?),
            Self::Get(id) => encode(db.get(id)?),
            Self::List => encode(db.list()?),
            Self::ListPage(after, limit) => encode(db.list_page(after, limit)?),
            Self::Active(limit) => encode(db.active(limit)?),
            Self::Settled(limit) => encode(db.settled(limit)?),
            Self::FindByUrl(url) => encode(db.find_by_url(&url)?),
            Self::QueueWaiting(q) => encode(db.queue_waiting(q)?),
            Self::Queues => encode(db.queues()?),
            Self::Queue(id) => encode(db.queue(id)?),
            Self::CreateQueue(name, max_active) => encode(db.create_queue(&name, max_active)?),
            Self::UpdateQueue(id, name, max_active) => {
                encode(db.update_queue(id, &name, max_active)?)
            }
            Self::SetQueueSchedule(id, s) => encode(db.set_queue_schedule(id, &s)?),
            Self::SetQueueRunning(id, running) => encode(db.set_queue_running(id, running)?),
            Self::DeleteQueue(id) => encode(db.delete_queue(id)?),
            Self::AssignQueue(ids, q) => encode(db.assign_queue(&ids, q)?),
            Self::ReorderQueue(q, ids) => encode(db.reorder_queue(q, &ids)?),
            Self::SetCategory(id, category) => encode(db.set_category(id, category.as_deref())?),
            Self::SetNote(id, note) => encode(db.set_note(id, note.as_deref())?),
            Self::MarkDeleting(id, with_file) => encode(db.mark_deleting(id, with_file)?),
            Self::UndoDeleting(id) => encode(db.undo_deleting(id)?),
            Self::DeletingBefore(before) => encode(db.deleting_before(before)?),
            Self::IsDeleting(id) => encode(db.is_deleting(id)?),
            Self::SetStatus(id, status, error) => {
                encode(db.set_status(id, status, error.as_deref())?)
            }
            Self::SetFailure(id, status, error, code) => {
                encode(db.set_failure(id, status, error.as_deref(), code)?)
            }
            Self::MarkNeedsLink(id, why) => encode(db.mark_needs_link(id, &why)?),
            Self::SetUrl(id, url) => encode(db.set_url(id, &url)?),
            Self::SetSettings(id, settings, connections) => {
                encode(db.set_settings(id, &settings, connections)?)
            }
            Self::Host(host) => encode(db.host(&host)?),
            Self::Hosts => encode(db.hosts()?),
            Self::PutHost(p) => encode(db.put_host(&p)?),
            Self::ForgetHost(host) => encode(db.forget_host(&host)?),
            Self::UpdateProgress(id, downloaded, size, name) => {
                encode(db.update_progress(id, downloaded, size, name.as_deref())?)
            }
            Self::ForgetSize(id) => encode(db.forget_size(id)?),
            Self::Complete(id, path, size, sha256, checks, meta) => {
                encode(db.complete(id, &path, size, &sha256, &checks, Some(*meta))?)
            }
            Self::Finish(id, path, size, sha256, checks) => {
                encode(db.finish(id, &path, size, &sha256, &checks)?)
            }
            Self::SetLocation(id, dir, name, path) => {
                encode(db.set_location(id, &dir, name.as_deref(), path.as_deref())?)
            }
            Self::SetPendingName(id, name) => encode(db.set_pending_name(id, name.as_deref())?),
            Self::AddCheck(id, check) => encode(db.add_check(id, &check)?),
            Self::PrepareRedownload(id, old) => encode(db.prepare_redownload(id, old.as_deref())?),
            Self::ClearReplaces(id) => encode(db.clear_replaces(id)?),
            Self::Remove(id) => encode(db.remove(id)?),
            Self::Recover => encode(db.recover()?),
            Self::Log(id, kind, detail) => encode(db.log(id, &kind, detail.as_deref())?),
            Self::Setting(key) => encode(db.setting::<serde_json::Value>(&key)?),
            Self::SettingsWithPrefix(prefix) => {
                encode(db.settings_with_prefix::<serde_json::Value>(&prefix)?)
            }
            Self::RemoveSetting(key) => encode(db.remove_setting(&key)?),
            Self::SetSetting(key, value) => encode(db.set_setting(&key, &value)?),
            Self::History(id) => encode(db.history(id)?),
        }
    }
}
