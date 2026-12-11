use std::{io::Read, path::Path};

use hyper::{HeaderMap, body::Frame};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use tokio::{
    io::AsyncWriteExt as _,
    sync::{mpsc, oneshot},
};
use tokio_stream::{StreamExt as _, wrappers::ReceiverStream};

use super::*;
use s3ui::storage::ObjectEdit;

const FILE_LIMIT: u64 = 5_000_000_000;
const TABLE_LIMIT: usize = 4 * 1024 * 1024;
const TEXT_LIMIT: usize = 64 * 1024;
const WORKBOOK_LIMIT: usize = 32 * 1024 * 1024;
const STREAM_CHUNK: usize = 128 * 1024;

#[derive(Default)]
pub struct ObjectQuery {
    pub id: String,
    pub bucket: Option<String>,
    pub key: String,
    pub cursor: Option<String>,
    pub term: String,
    pub version: Option<String>,
    pub marker: Option<String>,
    pub ticket: Option<String>,
}

impl ObjectQuery {
    pub fn parse(query: Option<&str>) -> Self {
        let mut object = Self::default();
        for (key, value) in form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
            match key.as_ref() {
                "id" => object.id = value.into_owned(),
                "bucket" if !value.is_empty() => object.bucket = Some(value.into_owned()),
                "key" => object.key = value.into_owned(),
                "cursor" if !value.is_empty() => object.cursor = Some(value.into_owned()),
                "term" => object.term = value.into_owned(),
                "version" if !value.is_empty() => object.version = Some(value.into_owned()),
                "marker" if !value.is_empty() => object.marker = Some(value.into_owned()),
                "ticket" if !value.is_empty() => object.ticket = Some(value.into_owned()),
                _ => {}
            }
        }
        object
    }

    fn file(&self) -> Result<&str, ApiError> {
        if self.key.is_empty() || self.key.len() > 1024 {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "Choose an S3 object.",
            ));
        }
        self.bucket
            .as_deref()
            .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "Choose a bucket."))
    }
}

pub async fn stream(
    app: Arc<App>,
    query: ObjectQuery,
    headers: HeaderMap,
    inline: bool,
    progress: Option<Arc<download::Download>>,
) -> ApiResult {
    let bucket = query.file()?.to_owned();
    let profile = app.profile_for_bucket(&query.id, Some(&bucket))?;
    let file_name = query
        .key
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("object");
    let mime = if inline {
        inline_type(file_name).ok_or_else(|| {
            ApiError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "This format uses the download action.",
            )
        })?
    } else {
        "application/octet-stream"
    };
    let disposition = format!(
        "{}; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        utf8_percent_encode(file_name, NON_ALPHANUMERIC)
    );
    let range = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned);
    if range.as_deref().is_some_and(|range| !web_range(range)) {
        return Err(ApiError::new(
            StatusCode::RANGE_NOT_SATISFIABLE,
            "Only single byte ranges are supported.",
        ));
    }
    let etag = headers
        .get(header::IF_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let permit = app.streams.clone().try_acquire_owned().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Too many active downloads. Try again shortly.",
        )
    })?;
    let (meta_tx, meta_rx) = oneshot::channel();
    let (data_tx, data_rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        match profile.client.object_response(
            &bucket,
            &query.key,
            range.as_deref(),
            query.version.as_deref(),
            etag.as_deref(),
        ) {
            Ok(response) => {
                let (meta, body) = response.into_parts();
                if meta_tx.send(Ok(meta)).is_err() {
                    return;
                }
                let mut reader = body.into_reader();
                let mut buffer = vec![0; STREAM_CHUNK];
                loop {
                    if progress
                        .as_ref()
                        .is_some_and(|job| job.cancellation.requested())
                    {
                        let message = "Download canceled.";
                        let _ = data_tx.blocking_send(Err(std::io::Error::other(message)));
                        if let Some(job) = &progress {
                            job.finish(Err(message.into()));
                        }
                        break;
                    }
                    let chunk = match reader.read(&mut buffer) {
                        Ok(0) => {
                            if let Some(progress) = &progress {
                                progress.finish(Ok(()));
                            }
                            break;
                        }
                        Ok(length) => Ok(Bytes::copy_from_slice(&buffer[..length])),
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(error) => {
                            if let Some(progress) = &progress {
                                progress.finish(Err(error.to_string()));
                            }
                            let _ = data_tx.blocking_send(Err(error));
                            break;
                        }
                    };
                    let length = chunk.as_ref().map_or(0, Bytes::len);
                    if data_tx.blocking_send(chunk).is_err() {
                        if let Some(progress) = &progress {
                            progress.finish(Err("The browser stopped the download.".into()));
                        }
                        break;
                    }
                    if let Some(progress) = &progress {
                        progress.advance(length);
                    }
                }
            }
            Err(error) => {
                let _ = meta_tx.send(Err(ApiError::upstream(error)));
            }
        }
    });
    let meta = meta_rx.await.map_err(ApiError::internal)??;
    let mut response = Response::builder()
        .status(meta.status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_DISPOSITION, disposition);
    for header in [
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
        header::ETAG,
    ] {
        if let Some(value) = meta.headers.get(&header) {
            response = response.header(header, value);
        }
    }
    let body = http_body_util::StreamBody::new(
        ReceiverStream::new(data_rx).map(|result| result.map(Frame::data)),
    )
    .boxed_unsync();
    response.body(body).map_err(ApiError::internal)
}

fn web_range(range: &str) -> bool {
    range
        .strip_prefix("bytes=")
        .and_then(|range| range.split_once('-'))
        .is_some_and(|(start, end)| {
            (!start.is_empty() || !end.is_empty())
                && (start.is_empty() || start.parse::<u64>().is_ok())
                && (end.is_empty() || end.parse::<u64>().is_ok())
        })
}

fn inline_type(name: &str) -> Option<&'static str> {
    match extension(name).as_str() {
        "pdf" => Some("application/pdf"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "avif" => Some("image/avif"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub async fn contents(app: Arc<App>, query: ObjectQuery) -> ApiResult {
    let bucket = query.file()?.to_owned();
    let profile = app.profile_for_bucket(&query.id, Some(&bucket))?;
    let format = extension(&query.key);
    let limit = match format.as_str() {
        "csv" | "tsv" => TABLE_LIMIT,
        "xlsx" | "xlsm" | "docx" | "odt" => WORKBOOK_LIMIT,
        "txt" | "md" | "markdown" | "json" | "jsonl" | "ndjson" | "xml" | "yaml" | "yml"
        | "toml" | "ini" | "log" | "sql" | "html" | "htm" | "css" | "js" | "ts" | "py" | "rs"
        | "sh" | "svg" => TEXT_LIMIT,
        _ => {
            return Err(ApiError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "This format uses the download action.",
            ));
        }
    };
    blocking(move || {
        let response = profile
            .client
            .stream_object(&bucket, &query.key, None)
            .map_err(ApiError::upstream)?;
        let mut data = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(limit as u64 + 1)
            .read_to_end(&mut data)
            .map_err(ApiError::upstream)?;
        let truncated = data.len() > limit;
        if truncated && limit == WORKBOOK_LIMIT {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "This file is too large to preview.",
            ));
        }
        data.truncate(limit);
        match format.as_str() {
            "xlsx" | "xlsm" => {
                let workbook = s3ui::spreadsheet::excel(data).map_err(ApiError::bad)?;
                workbook_reply(workbook)
            }
            "docx" | "odt" => {
                let (text, truncated) =
                    s3ui::documents::extract(data, &format, TEXT_LIMIT).map_err(ApiError::bad)?;
                json_reply(&json!({ "kind": "text", "text": text, "truncated": truncated }))
            }
            "csv" | "tsv" => {
                let text = s3ui::decode_text(&data, truncated).map_err(ApiError::bad)?;
                let workbook = s3ui::spreadsheet::delimited(&text, format == "tsv", truncated)
                    .map_err(ApiError::bad)?;
                workbook_reply(workbook)
            }
            _ => {
                let text = s3ui::decode_text(&data, truncated).map_err(ApiError::bad)?;
                json_reply(&json!({ "kind": "text", "text": text, "truncated": truncated }))
            }
        }
    })
    .await
}

fn workbook_reply(workbook: s3ui::spreadsheet::Workbook) -> ApiResult {
    json_reply(&json!({
        "kind": "table",
        "excel": workbook.excel,
        "more_sheets": workbook.more_sheets,
        "sheets": workbook.sheets,
    }))
}

pub async fn upload<B>(app: Arc<App>, query: ObjectQuery, mut body: B) -> ApiResult
where
    B: Body<Data = Bytes> + Send + Unpin + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let job = query
        .ticket
        .as_deref()
        .map(|ticket| {
            let id = uuid::Uuid::parse_str(ticket).map_err(ApiError::bad)?;
            let job = app.downloads.by_id(id)?;
            job.begin_upload()?;
            Ok::<_, ApiError>(job)
        })
        .transpose()?;
    let result = upload_body(app, query, &mut body, job.clone()).await;
    if let Some(job) = job {
        job.finish(
            result
                .as_ref()
                .map(|_| ())
                .map_err(|error| error.message.clone()),
        );
    }
    result
}

async fn upload_body<B>(
    app: Arc<App>,
    query: ObjectQuery,
    body: &mut B,
    job: Option<Arc<download::Download>>,
) -> ApiResult
where
    B: Body<Data = Bytes> + Send + Unpin + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let bucket = query.file()?.to_owned();
    let profile = app.profile_for_bucket(&query.id, Some(&bucket))?;
    let permit = app.uploads.clone().try_acquire_owned().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Three uploads are already running. Try again shortly.",
        )
    })?;
    if body
        .size_hint()
        .upper()
        .is_some_and(|size| size > FILE_LIMIT)
    {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Choose a file up to 5 GB.",
        ));
    }
    let temp = tempfile::NamedTempFile::new().map_err(ApiError::internal)?;
    let handle = temp.reopen().map_err(ApiError::internal)?;
    let mut file =
        tokio::io::BufWriter::with_capacity(STREAM_CHUNK, tokio::fs::File::from_std(handle));
    let mut received = 0u64;
    while let Some(frame) = tokio::time::timeout(Duration::from_secs(30), body.frame())
        .await
        .map_err(|_| ApiError::new(StatusCode::REQUEST_TIMEOUT, "The browser upload timed out."))?
    {
        if job.as_ref().is_some_and(|job| job.cancellation.requested()) {
            return Err(ApiError::new(StatusCode::CONFLICT, "Upload canceled."));
        }
        let frame = frame
            .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "The browser upload stopped."))?;
        let Ok(data) = frame.into_data() else {
            continue;
        };
        received += data.len() as u64;
        if received > FILE_LIMIT {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Choose a file up to 5 GB.",
            ));
        }
        file.write_all(&data).await.map_err(ApiError::internal)?;
    }
    file.flush().await.map_err(ApiError::internal)?;
    drop(file);
    blocking(move || {
        let _permit = permit;
        let size = profile
            .client
            .upload_controlled(
                &bucket,
                &query.key,
                temp.path(),
                job.as_ref().map(|job| &job.cancellation),
                |update| {
                    if let Some(job) = &job {
                        job.upload_progress(update);
                    }
                },
            )
            .map_err(ApiError::upstream)?;
        json_reply(&json!({ "size": size }))
    })
    .await
}

#[derive(serde::Deserialize)]
pub struct NameChange {
    name: String,
}

pub enum Edit {
    CreateFolder,
    RenameFile,
    RenameFolder,
}

pub async fn edit(
    app: Arc<App>,
    query: ObjectQuery,
    change: NameChange,
    action: Edit,
) -> ApiResult {
    let bucket = query
        .bucket
        .as_deref()
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "Choose a bucket."))?;
    let profile = app.profile_for_bucket(&query.id, Some(bucket))?;
    let edit = match action {
        Edit::CreateFolder => ObjectEdit::folder(&query.key, &change.name),
        Edit::RenameFile => ObjectEdit::rename(&query.key, &change.name),
        Edit::RenameFolder => ObjectEdit::rename_folder(&query.key, &change.name),
    }
    .map_err(ApiError::bad)?;
    let bucket = bucket.to_owned();
    blocking(move || {
        edit.apply(&profile.client, &bucket)
            .map_err(|error| ApiError::upstream(format!("{error:#}")))?;
        Ok(empty(StatusCode::NO_CONTENT))
    })
    .await
}

pub async fn delete_folder(app: Arc<App>, query: ObjectQuery) -> ApiResult {
    let bucket = query.file()?.to_owned();
    let profile = app.profile_for_bucket(&query.id, Some(&bucket))?;
    blocking(move || {
        let report = profile
            .client
            .delete_folder(&bucket, &query.key)
            .map_err(ApiError::upstream)?;
        json_reply(&report)
    })
    .await
}

pub async fn delete(app: Arc<App>, query: ObjectQuery, keys: Vec<String>) -> ApiResult {
    let bucket = query
        .bucket
        .as_deref()
        .filter(|bucket| !bucket.is_empty())
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "Choose a bucket."))?
        .to_owned();
    if keys.is_empty()
        || keys.len() > 100
        || keys.iter().any(|key| key.is_empty() || key.len() > 1024)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Select between 1 and 100 S3 objects.",
        ));
    }
    let profile = app.profile_for_bucket(&query.id, Some(&bucket))?;
    blocking(move || {
        let mut deleted = Vec::new();
        let mut failed = Vec::new();
        for key in keys {
            match profile.client.delete_object(&bucket, &key) {
                Ok(()) => deleted.push(key),
                Err(error) => failed.push(json!({ "key": key, "error": error.to_string() })),
            }
        }
        json_reply(&json!({ "deleted": deleted, "failed": failed }))
    })
    .await
}
