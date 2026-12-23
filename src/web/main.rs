mod config;
mod download;
mod object;
#[cfg(test)]
mod tests;

use std::{
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result};
use bytes::Bytes;
use http_body_util::{BodyExt as _, Full, Limited, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode, body::Body, header, server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Serialize;
use serde_json::json;
use tokio::{net::TcpListener, sync::Semaphore};
use url::form_urlencoded;

use config::{Profile, ProfileForm, Settings};
use object::ObjectQuery;
use s3ui::storage::Connection;

type HttpBody = UnsyncBoxBody<Bytes, std::io::Error>;
type Reply = Response<HttpBody>;
type ApiResult = Result<Reply, ApiError>;

struct App {
    settings: Settings,
    live_reload: Option<String>,
    profiles: Mutex<Vec<Profile>>,
    environment: Option<Profile>,
    uploads: Arc<Semaphore>,
    streams: Arc<Semaphore>,
    downloads: download::Downloads,
}

impl App {
    fn new(settings: Settings, environment: Option<Profile>) -> Result<Self> {
        let profiles = config::load(settings.directory.as_deref())?;
        Ok(Self {
            settings,
            live_reload: (std::env::var("S3UI_LIVE_RELOAD").as_deref() == Ok("1"))
                .then(|| uuid::Uuid::new_v4().to_string()),
            profiles: Mutex::new(profiles),
            environment,
            uploads: Arc::new(Semaphore::new(3)),
            streams: Arc::new(Semaphore::new(12)),
            downloads: download::Downloads::default(),
        })
    }

    fn profile(&self, id: &str) -> Result<Profile, ApiError> {
        if let Some(profile) = &self.environment
            && profile.id() == id
        {
            return Ok(profile.clone());
        }
        self.saved_profile(id)
    }

    fn saved_profile(&self, id: &str) -> Result<Profile, ApiError> {
        self.profiles
            .lock()
            .unwrap()
            .iter()
            .find(|profile| profile.id() == id)
            .cloned()
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Connection not found."))
    }

    fn profile_for_bucket(&self, id: &str, bucket: Option<&str>) -> Result<Profile, ApiError> {
        let profile = self.profile(id)?;
        let assigned = &profile.connection().bucket;
        if !assigned.is_empty() && bucket != Some(assigned.as_str()) {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "This connection is scoped to a different bucket.",
            ));
        }
        Ok(profile)
    }

    fn update_profiles(&self, update: impl FnOnce(&mut Vec<Profile>) -> ApiResult) -> ApiResult {
        let mut current = self.profiles.lock().unwrap();
        let mut next = current.clone();
        let reply = update(&mut next)?;
        config::save(self.settings.directory.as_deref(), &next).map_err(ApiError::internal)?;
        *current = next;
        Ok(reply)
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let environment = Profile::from_environment()
        .context("Could not configure the S3 connection from environment variables.")?;
    let app = Arc::new(App::new(Settings::from_env()?, environment)?);
    let server = TcpListener::bind(app.settings.bind)
        .await
        .with_context(|| format!("Could not start S3UI Web on {}.", app.settings.bind))?;
    eprintln!("S3UI Web listening on {}", server.local_addr()?);
    loop {
        let (socket, _) = server.accept().await?;
        let app = app.clone();
        tokio::spawn(async move {
            let service = service_fn(move |request| {
                let app = app.clone();
                async move { Ok::<_, Infallible>(handle(app, request).await) }
            });
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(10))
                .serve_connection(TokioIo::new(socket), service)
                .await;
        });
    }
}

async fn handle<B>(app: Arc<App>, request: Request<B>) -> Reply
where
    B: Body<Data = Bytes> + Send + Unpin + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let health_check = request.uri().path() == "/healthz" && request.method() == Method::GET;
    let mut reply = if health_check {
        content(StatusCode::OK, "text/plain", "ok\n")
    } else if !app.settings.accepts_host(request.headers()) {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "This hostname is not configured for S3UI.",
        )
        .reply()
    } else if !app.settings.authenticates(request.headers()) {
        let mut reply = ApiError::new(StatusCode::UNAUTHORIZED, "Sign in to S3UI.").reply();
        reply.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            header::HeaderValue::from_static("Basic realm=\"S3UI\", charset=\"UTF-8\""),
        );
        reply
    } else {
        dispatch(app, request).await.unwrap_or_else(ApiError::reply)
    };
    let headers = reply.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    reply
}

async fn dispatch<B>(app: Arc<App>, request: Request<B>) -> ApiResult
where
    B: Body<Data = Bytes> + Send + Unpin + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let (parts, body) = request.into_parts();
    let path = parts.uri.path();
    if path.starts_with("/api/") {
        let cross_site = parts
            .headers
            .get("sec-fetch-site")
            .is_some_and(|value| value != "same-origin" && value != "none");
        let file_link = parts.method == Method::GET
            && matches!(
                path,
                "/api/download" | "/api/preview" | "/api/download-selection"
            );
        if cross_site
            || (!file_link
                && parts.headers.get("x-s3ui") != Some(&header::HeaderValue::from_static("1")))
        {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "Open the S3UI page to use this endpoint.",
            ));
        }
    }

    let query = ObjectQuery::parse(parts.uri.query());
    match (parts.method, path) {
        (Method::GET, "/") => {
            let page = include_str!("../../web/index.html");
            let page = match &app.live_reload {
                Some(version) => Bytes::from(page.replacen(
                    "</head>",
                    &format!("  <meta name=\"s3ui-live-reload\" content=\"{version}\">\n</head>"),
                    1,
                )),
                None => Bytes::from_static(page.as_bytes()),
            };
            let mut reply = content(StatusCode::OK, "text/html; charset=utf-8", page);
            reply.headers_mut().insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static(
                "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; manifest-src 'self'; frame-src 'self' blob:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"));
            Ok(reply)
        }
        (Method::GET, "/__dev/version") if app.live_reload.is_some() => Ok(content(
            StatusCode::OK,
            "text/plain; charset=utf-8",
            app.live_reload.clone().unwrap(),
        )),
        (Method::GET, "/app.js") => Ok(content(
            StatusCode::OK,
            "text/javascript; charset=utf-8",
            include_str!("../../web/app.js"),
        )),
        (Method::GET, "/app.css") => Ok(content(
            StatusCode::OK,
            "text/css; charset=utf-8",
            include_str!("../../web/app.css"),
        )),
        (Method::GET, "/icons.svg") => Ok(content(
            StatusCode::OK,
            "image/svg+xml",
            include_str!("../../web/icons.svg"),
        )),
        (Method::GET, "/favicon.svg") => Ok(content(
            StatusCode::OK,
            "image/svg+xml",
            include_str!("../../web/favicon.svg"),
        )),
        (Method::GET, "/favicon.ico") => Ok(binary_asset(
            "image/vnd.microsoft.icon",
            include_bytes!("../../web/favicon.ico"),
        )),
        (Method::GET, "/site.webmanifest") => Ok(content(
            StatusCode::OK,
            "application/manifest+json",
            include_str!("../../web/site.webmanifest"),
        )),
        (Method::GET, "/app-icons/apple-touch-icon.png") => Ok(binary_asset(
            "image/png",
            include_bytes!("../../web/app-icons/apple-touch-icon.png"),
        )),
        (Method::GET, "/app-icons/icon-192.png") => Ok(binary_asset(
            "image/png",
            include_bytes!("../../web/app-icons/icon-192.png"),
        )),
        (Method::GET, "/app-icons/icon-512.png") => Ok(binary_asset(
            "image/png",
            include_bytes!("../../web/app-icons/icon-512.png"),
        )),
        (Method::GET, "/app-icons/icon-maskable-512.png") => Ok(binary_asset(
            "image/png",
            include_bytes!("../../web/app-icons/icon-maskable-512.png"),
        )),
        (Method::GET, "/api/connections") => {
            let profiles = app.profiles.lock().unwrap();
            json_reply(
                &app.environment
                    .iter()
                    .chain(profiles.iter())
                    .map(|profile| public_connection(profile.connection(), false))
                    .collect::<Vec<_>>(),
            )
        }
        (Method::POST, "/api/connections/test") => {
            let form: ProfileForm = json_body(body).await?;
            let old = form
                .id
                .as_deref()
                .map(|id| app.saved_profile(id))
                .transpose()?;
            blocking(move || {
                let profile = form.build(old.as_ref()).map_err(ApiError::bad)?;
                let bucket = &profile.connection().bucket;
                profile
                    .client
                    .list((!bucket.is_empty()).then_some(bucket.as_str()), "", None)
                    .map_err(ApiError::upstream)?;
                json_reply(&json!({"message": "Connection test passed."}))
            })
            .await
        }
        (Method::POST, "/api/connections") => {
            let form: ProfileForm = json_body(body).await?;
            blocking(move || {
                app.update_profiles(|profiles| {
                    let old = form
                        .id
                        .as_deref()
                        .map(|id| {
                            profiles
                                .iter()
                                .position(|profile| profile.id() == id)
                                .ok_or_else(|| {
                                    ApiError::new(StatusCode::NOT_FOUND, "Connection not found.")
                                })
                        })
                        .transpose()?;
                    let profile = form
                        .build(old.map(|index| &profiles[index]))
                        .map_err(ApiError::bad)?;
                    let response = json_reply(&public_connection(profile.connection(), false))?;
                    if let Some(index) = old {
                        profiles[index] = profile;
                    } else {
                        profiles.push(profile);
                    }
                    Ok(response)
                })
            })
            .await
        }
        (Method::GET, "/api/connection") => {
            let profile = app.saved_profile(&query.id)?;
            json_reply(&public_connection(profile.connection(), true))
        }
        (Method::DELETE, "/api/connection") => {
            blocking(move || {
                app.update_profiles(|profiles| {
                    let index = profiles
                        .iter()
                        .position(|profile| profile.id() == query.id)
                        .ok_or_else(|| {
                            ApiError::new(StatusCode::NOT_FOUND, "Connection not found.")
                        })?;
                    profiles.remove(index);
                    Ok(empty(StatusCode::NO_CONTENT))
                })
            })
            .await
        }
        (Method::GET, "/api/list") => {
            let profile = app.profile_for_bucket(&query.id, query.bucket.as_deref())?;
            blocking(move || {
                let page = profile
                    .client
                    .list(query.bucket.as_deref(), &query.key, query.cursor.as_deref())
                    .map_err(ApiError::upstream)?;
                json_reply(&page)
            })
            .await
        }
        (Method::POST, "/api/download-link") => {
            let seconds: u64 = json_body(body).await?;
            let bucket = query
                .bucket
                .context("Choose a bucket.")
                .map_err(ApiError::bad)?;
            let profile = app.profile_for_bucket(&query.id, Some(&bucket))?;
            blocking(move || {
                let (url, expires) = profile
                    .client
                    .presign_download(&bucket, &query.key, seconds)
                    .map_err(ApiError::upstream)?;
                json_reply(&json!({"url": url, "expires": expires.to_rfc3339()}))
            })
            .await
        }
        (Method::GET, "/api/search" | "/api/metadata" | "/api/tags" | "/api/versions") => {
            let resource = path.to_owned();
            let bucket = query
                .bucket
                .as_deref()
                .ok_or_else(|| ApiError::bad("Choose a bucket."))?;
            let profile = app.profile_for_bucket(&query.id, Some(bucket))?;
            let bucket = bucket.to_owned();
            blocking(move || {
                let client = &profile.client;
                match resource.as_str() {
                    "/api/search" => json_reply(
                        &client
                            .search_page(&bucket, &query.key, &query.term, query.cursor.as_deref())
                            .map_err(ApiError::upstream)?,
                    ),
                    "/api/metadata" => json_reply(
                        &client
                            .object_info(&bucket, &query.key)
                            .map_err(ApiError::upstream)?,
                    ),
                    "/api/tags" => json_reply(
                        &client
                            .object_tags(&bucket, &query.key)
                            .map_err(ApiError::upstream)?,
                    ),
                    _ => {
                        let cursor = query
                            .marker
                            .zip(query.cursor)
                            .map(|(key, version)| s3ui::storage::VersionCursor { key, version });
                        json_reply(
                            &client
                                .object_versions(&bucket, &query.key, cursor.as_ref())
                                .map_err(ApiError::upstream)?,
                        )
                    }
                }
            })
            .await
        }
        (Method::POST, "/api/relocate") => {
            let job: s3ui::storage::Relocation = json_body(body).await?;
            let bucket = query
                .bucket
                .ok_or_else(|| ApiError::bad("Choose a bucket."))?;
            let profile = app.profile_for_bucket(&query.id, Some(&bucket))?;
            blocking(move || {
                json_reply(
                    &profile
                        .client
                        .relocate(&bucket, job)
                        .map_err(ApiError::upstream)?,
                )
            })
            .await
        }
        (Method::POST, "/api/upload-ticket") => app.downloads.prepare_upload(),
        (Method::POST, "/api/cancel-transfer") => app.downloads.cancel(&parts.uri),
        (Method::GET, "/api/download-progress") => app.downloads.progress(&parts.uri),
        (Method::POST, "/api/download-selection") => download::prepare(app, body).await,
        (Method::GET, "/api/download-selection") => download::start(app, &parts.uri).await,
        (Method::GET, "/api/download") => {
            object::stream(app, query, parts.headers, false, None).await
        }
        (Method::GET, "/api/preview") => {
            object::stream(app, query, parts.headers, true, None).await
        }
        (Method::GET, "/api/contents") => object::contents(app, query).await,
        (Method::PUT, "/api/upload") => object::upload(app, query, body).await,
        (Method::POST, "/api/folder" | "/api/rename" | "/api/rename-folder") => {
            let change: object::NameChange = json_body(body).await?;
            let edit = match path {
                "/api/rename" => object::Edit::RenameFile,
                "/api/rename-folder" => object::Edit::RenameFolder,
                _ => object::Edit::CreateFolder,
            };
            object::edit(app, query, change, edit).await
        }
        (Method::POST, "/api/delete-folder") => object::delete_folder(app, query).await,
        (Method::POST, "/api/delete") => {
            let keys: Vec<String> = json_body(body).await?;
            object::delete(app, query, keys).await
        }
        _ => Err(ApiError::new(StatusCode::NOT_FOUND, "Page not found.")),
    }
}

fn public_connection(connection: &Connection, editing: bool) -> serde_json::Value {
    let mut result = json!({
        "id": connection.id, "name": connection.name, "region": connection.region, "bucket": connection.bucket,
        "endpoint": connection.endpoint, "path_style": connection.path_style,
        "managed": connection.id == s3ui::storage::ENVIRONMENT_CONNECTION_ID,
    });
    if editing {
        result["access_key"] = json!(connection.access_key);
    }
    result
}

async fn json_body<B, T>(body: B) -> Result<T, ApiError>
where
    B: Body<Data = Bytes> + Send + Unpin + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    T: serde::de::DeserializeOwned,
{
    let data = Limited::new(body, 1024 * 1024)
        .collect()
        .await
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "Could not read the request body."))?
        .to_bytes();
    serde_json::from_slice(&data).map_err(ApiError::bad)
}

async fn blocking<R: Send + 'static>(
    job: impl FnOnce() -> Result<R, ApiError> + Send + 'static,
) -> Result<R, ApiError> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(ApiError::internal)?
}

fn full(body: impl Into<Bytes>) -> HttpBody {
    Full::new(body.into())
        .map_err(|error| match error {})
        .boxed_unsync()
}
fn content(status: StatusCode, mime: &'static str, body: impl Into<Bytes>) -> Reply {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .body(full(body))
        .unwrap()
}
fn binary_asset(mime: &'static str, body: &'static [u8]) -> Reply {
    content(StatusCode::OK, mime, Bytes::from_static(body))
}
fn empty(status: StatusCode) -> Reply {
    Response::builder()
        .status(status)
        .body(full(Bytes::new()))
        .unwrap()
}
fn json_reply(value: &impl Serialize) -> ApiResult {
    let body = serde_json::to_vec(value).map_err(ApiError::internal)?;
    Ok(content(StatusCode::OK, "application/json", body))
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn bad(error: impl std::fmt::Display) -> Self {
        Self::new(StatusCode::BAD_REQUEST, error.to_string())
    }

    fn upstream(error: impl std::fmt::Display) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, error.to_string())
    }

    fn internal(error: impl std::fmt::Display) -> Self {
        eprintln!("S3UI request failed: {error}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "S3UI could not complete the request.",
        )
    }

    fn reply(self) -> Reply {
        content(
            self.status,
            "application/json",
            json!({ "error": self.message }).to_string(),
        )
    }
}
