use std::{
    collections::{HashMap, HashSet},
    io::{self, Read},
    pin::Pin,
    task::{Context as TaskContext, Poll},
    time::Instant,
};

use async_zip::{Compression, ZipEntryBuilder, base::write::ZipFileWriter};
use futures_lite::{
    future::block_on,
    io::{AsyncWrite, AsyncWriteExt as _},
};
use hyper::{Uri, body::Frame};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio_stream::{StreamExt as _, wrappers::ReceiverStream};
use uuid::Uuid;

use super::*;

const CHUNK: usize = 128 * 1024;
type TransferChunk = Result<Bytes, io::Error>;

#[derive(Default)]
pub struct Downloads(Mutex<HashMap<Uuid, Arc<Download>>>);

pub struct Download {
    pub cancellation: s3ui::storage::Cancellation,
    progress: Mutex<Progress>,
    selection: Mutex<Option<Selection>>,
}

#[derive(Serialize)]
struct Progress {
    bytes: u64,
    status: &'static str,
    error: Option<String>,
    stage: Option<&'static str>,
    #[serde(skip)]
    finished: Option<Instant>,
}

impl Download {
    pub fn begin_upload(&self) -> Result<(), ApiError> {
        let selection = self.selection.lock().unwrap();
        let mut state = self.progress.lock().unwrap();
        if selection.is_some() || state.status != "pending" || self.cancellation.requested() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "This upload has already started or was canceled.",
            ));
        }
        state.status = "active";
        state.finished = None;
        Ok(())
    }

    pub fn upload_progress(&self, update: s3ui::storage::TransferUpdate) {
        use s3ui::storage::TransferUpdate;
        let mut state = self.progress.lock().unwrap();
        let (stage, bytes) = match update {
            TransferUpdate::Preparing { bytes, .. } => ("preparing", bytes),
            TransferUpdate::Streaming { bytes, .. } => ("streaming", bytes),
        };
        state.stage = Some(stage);
        state.bytes = bytes;
    }

    pub fn advance(&self, bytes: usize) {
        self.progress.lock().unwrap().bytes += bytes as u64;
    }

    pub fn finish(&self, result: Result<(), String>) {
        let mut state = self.progress.lock().unwrap();
        state.finished = Some(Instant::now());
        state.status = if result.is_ok() {
            "done"
        } else if self.cancellation.requested() {
            "canceled"
        } else {
            "error"
        };
        state.error = result.err();
    }
}

impl Downloads {
    fn prepare(&self, selection: Option<Selection>) -> ApiResult {
        let mut active = self.0.lock().unwrap();
        active.retain(|_, download| {
            download
                .progress
                .lock()
                .unwrap()
                .finished
                .is_none_or(|at| at.elapsed() < Duration::from_secs(900))
        });
        if active.len() >= 512 {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "Too many recent downloads. Try again shortly.",
            ));
        }
        let ticket = Uuid::new_v4();
        let download = Arc::new(Download {
            cancellation: s3ui::storage::Cancellation::default(),
            progress: Mutex::new(Progress {
                bytes: 0,
                status: "pending",
                error: None,
                stage: None,
                finished: Some(Instant::now()),
            }),
            selection: Mutex::new(selection),
        });
        active.insert(ticket, download);
        json_reply(&json!({"ticket": ticket.to_string()}))
    }

    fn get(&self, uri: &Uri) -> Result<Arc<Download>, ApiError> {
        self.by_id(ticket(uri)?)
    }

    pub fn by_id(&self, id: Uuid) -> Result<Arc<Download>, ApiError> {
        self.0
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "This download link has expired."))
    }

    pub fn prepare_upload(&self) -> ApiResult {
        self.prepare(None)
    }

    pub fn cancel(&self, uri: &Uri) -> ApiResult {
        let job = self.get(uri)?;
        let mut state = job.progress.lock().unwrap();
        if matches!(state.status, "pending" | "active") {
            job.cancellation.cancel();
            if state.status == "pending" {
                state.status = "canceled";
            }
        }
        Ok(empty(StatusCode::NO_CONTENT))
    }

    pub fn progress(&self, uri: &Uri) -> ApiResult {
        let download = self.get(uri)?;
        json_reply(&*download.progress.lock().unwrap())
    }
}

fn ticket(uri: &Uri) -> Result<Uuid, ApiError> {
    form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .find(|(key, _)| key == "ticket")
        .and_then(|(_, value)| Uuid::parse_str(&value).ok())
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "Invalid download ticket."))
}

#[derive(Deserialize)]
struct Selection {
    id: String,
    bucket: String,
    #[serde(default)]
    keys: Vec<String>,
    folder: Option<String>,
}

pub async fn prepare<B>(app: Arc<App>, body: B) -> ApiResult
where
    B: Body<Data = Bytes> + Send + Unpin + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let selection: Selection = json_body(body).await?;
    let valid = match selection.folder.as_deref() {
        Some(folder) => selection.keys.is_empty() && folder.ends_with('/') && folder.len() <= 1024,
        None => {
            !selection.keys.is_empty()
                && selection
                    .keys
                    .iter()
                    .all(|key| !key.is_empty() && key.len() <= 1024)
        }
    };
    if !valid {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Choose valid S3 object keys to download.",
        ));
    }
    app.profile_for_bucket(&selection.id, Some(&selection.bucket))?;
    app.downloads.prepare(Some(selection))
}

pub async fn start(app: Arc<App>, uri: &Uri) -> ApiResult {
    let job = app.downloads.get(uri)?;
    let selection = job.selection.lock().unwrap().take().ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "This download link has already been used.",
        )
    })?;
    {
        let mut progress = job.progress.lock().unwrap();
        if job.cancellation.requested() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "The download was canceled.",
            ));
        }
        progress.status = "active";
        progress.finished = None;
    }
    let result = stream(app, selection, job.clone()).await;
    if let Err(error) = &result {
        job.finish(Err(error.message.clone()));
    }
    result
}

async fn stream(app: Arc<App>, selection: Selection, job: Arc<Download>) -> ApiResult {
    if selection.folder.is_none() && selection.keys.len() == 1 {
        let query = ObjectQuery {
            id: selection.id,
            bucket: Some(selection.bucket),
            key: selection.keys.into_iter().next().unwrap(),
            ..ObjectQuery::default()
        };
        return object::stream(app, query, hyper::HeaderMap::new(), false, Some(job)).await;
    }
    archive(app, selection, job)
}

fn archive(app: Arc<App>, selection: Selection, job: Arc<Download>) -> ApiResult {
    let profile = app.profile_for_bucket(&selection.id, Some(&selection.bucket))?;
    let permit = app.streams.clone().try_acquire_owned().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Too many active downloads. Try again shortly.",
        )
    })?;
    let (sender, receiver) = mpsc::channel::<TransferChunk>(4);
    let name = if let Some(prefix) = &selection.folder {
        format!(
            "{}.zip",
            archive_name(prefix.trim_end_matches('/'), &mut HashSet::new())
        )
    } else {
        format!("{}-selection.zip", selection.bucket)
    };
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        utf8_percent_encode(&name, NON_ALPHANUMERIC)
    );
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        match block_on(write_archive(sender.clone(), &profile, selection, &job)) {
            Ok(()) => job.finish(Ok(())),
            Err(error) => {
                let message = if sender.is_closed() {
                    "The download was interrupted.".into()
                } else {
                    error.to_string()
                };
                let _ = sender.blocking_send(Err(io::Error::other(message.clone())));
                job.finish(Err(message));
            }
        }
    });
    let body = http_body_util::StreamBody::new(
        ReceiverStream::new(receiver).map(|result| result.map(Frame::data)),
    )
    .boxed_unsync();
    Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_DISPOSITION, disposition)
        .body(body)
        .map_err(ApiError::internal)
}

async fn write_archive(
    sender: mpsc::Sender<TransferChunk>,
    profile: &Profile,
    selection: Selection,
    job: &Download,
) -> Result<()> {
    let mut zip = ZipFileWriter::new(ArchiveOutput(sender));
    let objects = if let Some(folder) = &selection.folder {
        let objects =
            profile
                .client
                .folder_download(&selection.bucket, folder, Some(&job.cancellation))?;
        let root = folder
            .strip_suffix('/')
            .unwrap_or(folder)
            .rsplit('/')
            .next()
            .unwrap_or_default();
        zip.write_entry_whole(
            ZipEntryBuilder::new(format!("{root}/").into(), Compression::Stored),
            &[],
        )
        .await?;
        objects
            .into_iter()
            .map(|(entry, path)| (entry.key, path))
            .collect()
    } else {
        let mut names = HashSet::new();
        selection
            .keys
            .into_iter()
            .map(|key| {
                let name = archive_name(&key, &mut names);
                (key, name)
            })
            .collect::<Vec<_>>()
    };
    let mut buffer = vec![0; CHUNK];
    for (key, name) in objects {
        anyhow::ensure!(!job.cancellation.requested(), "Download canceled.");
        if name.ends_with('/') {
            zip.write_entry_whole(ZipEntryBuilder::new(name.into(), Compression::Stored), &[])
                .await?;
            continue;
        }
        let object = profile
            .client
            .stream_object(&selection.bucket, &key, None)
            .map_err(|error| anyhow::anyhow!("Could not download {name}: {error}"))?;
        let mut reader = object.into_body().into_reader();
        let entry = ZipEntryBuilder::new(name.into(), Compression::Stored);
        let mut writer = zip.write_entry_stream(entry).await?;
        loop {
            anyhow::ensure!(!job.cancellation.requested(), "Download canceled.");
            let count = reader.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            writer.write_all(&buffer[..count]).await?;
            job.advance(count);
        }
        writer.close().await?;
    }
    zip.close().await?;
    Ok(())
}

fn archive_name(key: &str, names: &mut HashSet<String>) -> String {
    let safe: String = key
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(character, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    let trimmed = safe.trim_matches([' ', '.']);
    let base = if trimmed.is_empty() {
        "object"
    } else {
        trimmed
    };
    let mut candidate = base.to_owned();
    let (stem, extension) = base.rfind('.').map_or((base, ""), |dot| base.split_at(dot));
    for index in 2.. {
        if names.insert(candidate.to_lowercase()) {
            return candidate;
        }
        candidate = format!("{stem} ({index}){extension}");
    }
    unreachable!()
}

struct ArchiveOutput(mpsc::Sender<TransferChunk>);

impl AsyncWrite for ArchiveOutput {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut TaskContext<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Poll::Ready(
            self.0
                .blocking_send(Ok(Bytes::copy_from_slice(bytes)))
                .map(|()| bytes.len())
                .map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "The browser stopped the download.",
                    )
                }),
        )
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
