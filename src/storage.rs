mod browse;
mod edit;
mod parallel;

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ureq::{
    Agent, Body, SendBody,
    http::{Request, Response},
};
use url::Url;

pub use browse::{
    FolderPath, ObjectInfo, ObjectVersion, PinnedFolder, VersionCursor, VersionPage, load_pins,
    save_pins,
};
pub use edit::{Conflict, FolderDeletion, ObjectEdit, Relocation, RelocationReport};

#[derive(Clone, Deserialize, Serialize)]
pub struct Connection {
    pub id: String,
    #[serde(default)]
    pub credential_id: String,
    pub name: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub path_style: bool,
}

impl Connection {
    pub fn credential_id(&self) -> &str {
        if self.credential_id.is_empty() {
            &self.id
        } else {
            &self.credential_id
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Credentials {
    pub secret: String,
    pub token: String,
}

pub const ENVIRONMENT_CONNECTION_ID: &str = "environment-s3";

/// Builds a session-only connection from explicitly supplied S3 settings or AWS keys.
pub fn environment_connection() -> Result<Option<(Connection, Credentials)>> {
    read_environment_connection(|name| match std::env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => bail!("{name} must be valid UTF-8."),
    })
}

fn read_environment_connection(
    read: impl Fn(&str) -> Result<Option<String>>,
) -> Result<Option<(Connection, Credentials)>> {
    let get = |name| -> Result<Option<String>> {
        Ok(read(name)?
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()))
    };
    let access_key = get("AWS_ACCESS_KEY_ID")?;
    let secret = get("AWS_SECRET_ACCESS_KEY")?;
    let token = get("AWS_SESSION_TOKEN")?;
    let name = get("S3UI_S3_NAME")?;
    let bucket = get("S3UI_S3_BUCKET")?;
    let endpoint_override = get("S3UI_S3_ENDPOINT")?;
    let path_style = get("S3UI_S3_PATH_STYLE")?;
    if [
        &access_key,
        &secret,
        &token,
        &name,
        &bucket,
        &endpoint_override,
        &path_style,
    ]
    .into_iter()
    .all(Option::is_none)
    {
        return Ok(None);
    }
    let access_key = access_key.context("Set AWS_ACCESS_KEY_ID for the environment connection.")?;
    let secret = secret.context("Set AWS_SECRET_ACCESS_KEY for the environment connection.")?;
    let endpoint = match endpoint_override {
        Some(endpoint) => endpoint,
        None => get("AWS_ENDPOINT_URL_S3")?.unwrap_or_default(),
    };
    let region = match get("AWS_REGION")? {
        Some(region) => region,
        None => get("AWS_DEFAULT_REGION")?.unwrap_or_else(|| "us-east-1".into()),
    };
    let path_style = match path_style.as_deref() {
        Some("true" | "1") => true,
        Some("false" | "0") => false,
        Some(_) => bail!("Set S3UI_S3_PATH_STYLE to true or false."),
        None => !endpoint.is_empty(),
    };
    Ok(Some((
        Connection {
            id: ENVIRONMENT_CONNECTION_ID.into(),
            credential_id: String::new(),
            name: name.unwrap_or_else(|| "Environment S3".into()),
            endpoint,
            region,
            bucket: bucket.unwrap_or_default(),
            access_key,
            path_style,
        },
        Credentials {
            secret,
            token: token.unwrap_or_default(),
        },
    )))
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Entry {
    pub key: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: String,
}

impl Entry {
    pub fn name(&self) -> &str {
        let key = if self.kind == Kind::Prefix {
            self.key.strip_suffix('/').unwrap_or(&self.key)
        } else {
            &self.key
        };
        let name = key.rsplit('/').next().unwrap_or(key);
        if name.is_empty() {
            "(empty prefix)"
        } else {
            name
        }
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Bucket,
    Prefix,
    Object,
}

#[derive(Default, Serialize)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub next: Option<String>,
}

pub struct S3 {
    connection: Connection,
    credentials: Credentials,
    endpoint: Url,
    agent: Agent,
    bucket_regions: Mutex<HashMap<String, String>>,
}

impl S3 {
    pub fn new(connection: Connection, credentials: Credentials) -> Result<Self> {
        Self::new_with_host_gateway(connection, credentials, false)
    }

    #[cfg(feature = "web")]
    pub fn new_for_web(connection: Connection, credentials: Credentials) -> Result<Self> {
        Self::new_with_host_gateway(connection, credentials, true)
    }

    fn new_with_host_gateway(
        mut connection: Connection,
        credentials: Credentials,
        allow_host_gateway: bool,
    ) -> Result<Self> {
        ensure!(
            connection
                .region
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && !connection.region.is_empty(),
            "Use a region such as us-east-1 or auto."
        );
        let configured_url = if connection.endpoint.is_empty() {
            format!("https://s3.{}.amazonaws.com", connection.region)
        } else {
            connection.endpoint.clone()
        };
        let endpoint = Url::parse(&configured_url).context("Enter a full endpoint URL.")?;
        ensure!(
            endpoint.host_str().is_some()
                && endpoint.username().is_empty()
                && endpoint.password().is_none()
                && endpoint.query().is_none()
                && endpoint.fragment().is_none()
                && endpoint.path() == "/",
            "Use an endpoint like https://s3.example.com, with no bucket, credentials or path."
        );
        let host_gateway =
            allow_host_gateway && endpoint.host_str() == Some("host.docker.internal");
        ensure!(
            endpoint.scheme() == "https"
                || (endpoint.scheme() == "http"
                    && (host_gateway
                        || matches!(
                            endpoint.host_str(),
                            Some("127.0.0.1" | "[::1]" | "localhost")
                        ))),
            "Use HTTPS for remote endpoints. HTTP is available for local endpoints."
        );
        if host_gateway {
            connection.path_style = true;
        }
        ensure!(
            !connection.access_key.is_empty()
                && connection
                    .access_key
                    .bytes()
                    .all(|b| b.is_ascii_graphic() && b != b',' && b != b'/')
                && !credentials.secret.is_empty(),
            "Enter an access key and secret key."
        );
        if !connection.bucket.is_empty() {
            validate_bucket(&connection.bucket)?;
        }
        let agent = Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .max_idle_connections(24)
            .max_idle_connections_per_host(18)
            .timeout_connect(Some(Duration::from_secs(12)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .timeout_per_write(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(45)))
            .timeout_send_body(Some(Duration::from_secs(3600)))
            .timeout_recv_body(Some(Duration::from_secs(3600)))
            .build()
            .new_agent();
        Ok(Self {
            connection,
            credentials,
            endpoint,
            agent,
            bucket_regions: Mutex::new(HashMap::new()),
        })
    }

    pub fn reconfigure(&self, connection: Connection) -> Result<Self> {
        Self::new(connection, self.credentials.clone())
    }

    pub fn list(&self, bucket: Option<&str>, prefix: &str, next: Option<&str>) -> Result<Page> {
        let Some(bucket) = bucket else {
            let response = self.request("GET", None, "", &[], &[], None)?;
            let buckets: BucketList = xml(response)?;
            return Ok(Page {
                entries: buckets
                    .buckets
                    .items
                    .into_iter()
                    .map(|b| Entry {
                        key: b.name,
                        kind: Kind::Bucket,
                        size: 0,
                        modified: b.creation_date,
                    })
                    .collect(),
                next: None,
            });
        };
        self.list_bucket(bucket, prefix, next, true)
    }

    fn list_bucket(
        &self,
        bucket: &str,
        prefix: &str,
        next: Option<&str>,
        group: bool,
    ) -> Result<Page> {
        let mut query = vec![
            ("list-type", "2"),
            ("encoding-type", "url"),
            ("prefix", prefix),
            ("max-keys", "250"),
        ];
        if group {
            query.push(("delimiter", "/"));
        }
        if let Some(next) = next {
            query.push(("continuation-token", next));
        }
        let response = match self.request("GET", Some(bucket), "", &query, &[], None) {
            Err(error) if self.connection.endpoint.is_empty() => {
                if let Some(region) = error.downcast_ref::<BucketRegion>() {
                    self.bucket_regions
                        .lock()
                        .unwrap()
                        .insert(bucket.to_owned(), region.0.clone());
                    self.request("GET", Some(bucket), "", &query, &[], None)?
                } else {
                    return Err(error);
                }
            }
            result => result?,
        };
        let result: ObjectList = xml(response)?;
        let decode = |key: String| -> Result<String> {
            if result.encoding_type == "url" {
                Ok(percent_decode_str(&key).decode_utf8()?.into_owned())
            } else {
                Ok(key)
            }
        };
        let mut entries = Vec::new();
        for folder in result.common_prefixes {
            entries.push(Entry {
                key: decode(folder.prefix)?,
                kind: Kind::Prefix,
                size: 0,
                modified: String::new(),
            });
        }
        for item in result.contents {
            let key = decode(item.key)?;
            if group && key == prefix && item.size == 0 {
                continue;
            }
            if group && item.size == 0 && key.ends_with('/') {
                if !entries
                    .iter()
                    .any(|entry| entry.kind == Kind::Prefix && entry.key == key)
                {
                    entries.push(Entry {
                        key,
                        kind: Kind::Prefix,
                        size: 0,
                        modified: String::new(),
                    });
                }
            } else {
                entries.push(Entry {
                    key,
                    kind: Kind::Object,
                    size: item.size,
                    modified: item.last_modified,
                });
            }
        }
        ensure!(
            !result.is_truncated
                || result
                    .next_continuation_token
                    .as_deref()
                    .is_some_and(|s| !s.is_empty() && Some(s) != next),
            "The endpoint returned an invalid continuation token."
        );
        Ok(Page {
            entries,
            next: result
                .next_continuation_token
                .filter(|_| result.is_truncated),
        })
    }

    pub fn read_preview(
        &self,
        bucket: &str,
        key: &str,
        limit: usize,
        ranged: bool,
    ) -> Result<Vec<u8>> {
        let range = format!("bytes=0-{limit}");
        let headers = [("range", range.as_str())];
        let response = self.request(
            "GET",
            Some(bucket),
            key,
            &[],
            if ranged { &headers } else { &[] },
            None,
        )?;
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    #[cfg(feature = "web")]
    pub fn stream_object(
        &self,
        bucket: &str,
        key: &str,
        range: Option<&str>,
    ) -> Result<Response<Body>> {
        self.stream_version(bucket, key, range, None)
    }

    pub fn stream_version(
        &self,
        bucket: &str,
        key: &str,
        range: Option<&str>,
        version: Option<&str>,
    ) -> Result<Response<Body>> {
        self.object_response(bucket, key, range, version, None)
    }

    pub fn object_response(
        &self,
        bucket: &str,
        key: &str,
        range: Option<&str>,
        version: Option<&str>,
        etag: Option<&str>,
    ) -> Result<Response<Body>> {
        let query = version.map(|version| [("versionId", version)]);
        let mut headers = Vec::new();
        if let Some(range) = range {
            headers.push(("range", range));
        }
        if let Some(etag) = etag {
            headers.push(("if-match", etag));
        }
        self.request(
            "GET",
            Some(bucket),
            key,
            query.as_ref().map_or(&[][..], |q| &q[..]),
            &headers,
            None,
        )
    }

    pub fn download(
        &self,
        bucket: &str,
        key: &str,
        destination: &Path,
        overwrite: bool,
        expected_size: Option<u64>,
        progress: impl FnMut(TransferUpdate) + Send,
    ) -> Result<u64> {
        self.download_controlled(
            bucket,
            key,
            destination,
            DownloadOptions {
                overwrite,
                expected_size,
                ..DownloadOptions::default()
            },
            progress,
        )
    }

    pub fn download_controlled(
        &self,
        bucket: &str,
        key: &str,
        destination: &Path,
        options: DownloadOptions<'_>,
        mut progress: impl FnMut(TransferUpdate) + Send,
    ) -> Result<u64> {
        let DownloadOptions {
            overwrite,
            expected_size,
            version,
            cancellation,
        } = options;
        check_cancel(cancellation)?;
        ensure!(
            overwrite || !destination.exists(),
            "A local file with this name already exists."
        );
        let parent = destination
            .parent()
            .context("Choose a destination folder.")?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        let ranged = if version.is_none()
            && expected_size.is_some_and(|size| size >= parallel::PARALLEL_THRESHOLD)
        {
            self.download_ranges(bucket, key, temp.path(), &mut progress, cancellation)?
        } else {
            None
        };
        let bytes = if let Some(bytes) = ranged {
            bytes
        } else {
            temp.as_file().set_len(0)?;
            self.download_stream(bucket, key, &mut temp, &options, &mut progress)?
        };
        check_cancel(cancellation)?;
        temp.as_file().sync_all()?;
        if overwrite {
            temp.persist(destination)
                .context("Could not save the downloaded file.")?;
        } else {
            temp.persist_noclobber(destination).context(
                "Could not save the downloaded file without overwriting an existing file.",
            )?;
        }
        Ok(bytes)
    }

    pub fn delete_object(&self, bucket: &str, key: &str) -> Result<()> {
        self.request("DELETE", Some(bucket), key, &[], &[], None)?;
        Ok(())
    }

    pub fn upload(
        &self,
        bucket: &str,
        key: &str,
        path: &Path,
        progress: impl FnMut(TransferUpdate) + Send,
    ) -> Result<u64> {
        self.upload_controlled(bucket, key, path, None, progress)
    }

    pub fn upload_controlled(
        &self,
        bucket: &str,
        key: &str,
        path: &Path,
        cancellation: Option<&Cancellation>,
        mut progress: impl FnMut(TransferUpdate) + Send,
    ) -> Result<u64> {
        check_cancel(cancellation)?;
        let mut file = File::open(path)?;
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), "Choose a regular file.");
        let length = metadata.len();
        ensure!(
            length <= 5_000_000_000,
            "This version supports uploads up to 5 GB per file."
        );
        if length >= parallel::PARALLEL_THRESHOLD
            && let Some(bytes) =
                self.upload_parts(bucket, key, &mut file, length, &mut progress, cancellation)?
        {
            return Ok(bytes);
        }
        progress(TransferUpdate::Preparing {
            bytes: 0,
            total: length,
        });
        let (hash, source): (_, Box<dyn Read>) = if length <= 8 * 1024 * 1024 {
            // Hash and send the same buffered bytes, without a second file read.
            let mut data = vec![0; length as usize];
            file.read_exact(&mut data)?;
            progress(TransferUpdate::Preparing {
                bytes: length,
                total: length,
            });
            (Sha256::digest(&data), Box::new(io::Cursor::new(data)))
        } else {
            let mut hash = Sha256::new();
            let reader = ProgressReader::new((&mut file).take(length), |bytes| {
                progress(TransferUpdate::Preparing {
                    bytes,
                    total: length,
                });
            })
            .cancellable(cancellation);
            let hashed = io::copy(
                &mut io::BufReader::with_capacity(128 * 1024, reader),
                &mut hash,
            )?;
            ensure!(
                hashed == length,
                "The file changed while preparing the upload."
            );
            file.rewind()?;
            (hash.finalize(), Box::new(file.take(length)))
        };

        let total = Some(length);
        progress(TransferUpdate::Streaming { bytes: 0, total });
        let mut reader = ProgressReader::new(source, move |bytes| {
            progress(TransferUpdate::Streaming { bytes, total });
        })
        .cancellable(cancellation);
        check_cancel(cancellation)?;
        self.request(
            "PUT",
            Some(bucket),
            key,
            &[],
            &[("if-none-match", "*")],
            Some(SignedBody {
                hash: &format!("{hash:x}"),
                body: SendBody::from_reader(&mut reader),
                length,
                content_type: mime_guess::from_path(key)
                    .first_or_octet_stream()
                    .essence_str(),
            }),
        )?;
        Ok(length)
    }

    pub fn presign_download(
        &self,
        bucket: &str,
        key: &str,
        seconds: u64,
    ) -> Result<(String, DateTime<Utc>)> {
        ensure!(
            (60..=86_400).contains(&seconds),
            "Choose a duration between 1 minute and 24 hours."
        );
        ensure!(
            !key.is_empty()
                && key.len() <= 1024
                && !key.split('/').any(|part| matches!(part, "." | "..")),
            "Choose a valid S3 object to share."
        );
        // A HEAD request also discovers the AWS region for buckets opened directly.
        if self.connection.endpoint.is_empty()
            && !self.bucket_regions.lock().unwrap().contains_key(bucket)
        {
            match self.request("HEAD", Some(bucket), key, &[], &[], None) {
                Err(error) if error.is::<BucketRegion>() => {
                    let region = error.downcast::<BucketRegion>()?;
                    self.bucket_regions
                        .lock()
                        .unwrap()
                        .insert(bucket.to_owned(), region.0);
                    self.request("HEAD", Some(bucket), key, &[], &[], None)?;
                }
                result => {
                    result?;
                }
            }
        }
        let (region, host, path) = self.request_target(Some(bucket), key)?;
        let now = Utc::now();
        let date = now.format("%Y%m%d").to_string();
        let timestamp = now.format("%Y%m%dT%H%M%SZ").to_string();
        let scope = format!("{date}/{region}/s3/aws4_request");
        let credential = format!("{}/{scope}", self.connection.access_key);
        let duration = seconds.to_string();
        let mut parameters = vec![
            ("X-Amz-Algorithm", "AWS4-HMAC-SHA256"),
            ("X-Amz-Credential", credential.as_str()),
            ("X-Amz-Date", timestamp.as_str()),
            ("X-Amz-Expires", duration.as_str()),
            ("X-Amz-SignedHeaders", "host"),
            ("response-content-disposition", "attachment"),
        ];
        if !self.credentials.token.is_empty() {
            parameters.push(("X-Amz-Security-Token", &self.credentials.token));
        }
        let query = canonical_query(&parameters);
        let request = format!("GET\n{path}\n{query}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{:x}",
            Sha256::digest(request)
        );
        let signed = signature(&self.credentials.secret, &date, &region, &to_sign);
        let url = format!(
            "{}://{host}{path}?{query}&X-Amz-Signature={signed}",
            self.endpoint.scheme()
        );
        Ok((url, now + chrono::TimeDelta::seconds(seconds as i64)))
    }

    fn request_target(&self, bucket: Option<&str>, key: &str) -> Result<(String, String, String)> {
        let region = bucket
            .and_then(|bucket| self.bucket_regions.lock().unwrap().get(bucket).cloned())
            .unwrap_or_else(|| self.connection.region.clone());
        let mut host = if self.connection.endpoint.is_empty() {
            format!("s3.{region}.amazonaws.com")
        } else {
            self.endpoint
                .host_str()
                .context("Endpoint has no host.")?
                .to_owned()
        };
        if let Some(port) = self.endpoint.port() {
            host.push_str(&format!(":{port}"));
        }
        let path = match bucket {
            Some(bucket) => {
                validate_bucket(bucket)?;
                if self.connection.path_style
                    || bucket.contains('.')
                    || self
                        .endpoint
                        .host()
                        .is_some_and(|host| matches!(host, url::Host::Ipv4(_) | url::Host::Ipv6(_)))
                    || self.endpoint.host_str() == Some("localhost")
                {
                    format!("/{bucket}/{}", encode(key, true))
                } else {
                    host = format!("{bucket}.{host}");
                    format!("/{}", encode(key, true))
                }
            }
            None => "/".to_owned(),
        };
        Ok((region, host, path))
    }

    fn request(
        &self,
        method: &str,
        bucket: Option<&str>,
        key: &str,
        query: &[(&str, &str)],
        extra_headers: &[(&str, &str)],
        payload: Option<SignedBody<'_>>,
    ) -> Result<Response<Body>> {
        let (region, host, path) = self.request_target(bucket, key)?;
        let canonical_query = canonical_query(query);
        let mut uri = format!("{}://{host}{path}", self.endpoint.scheme());
        if !canonical_query.is_empty() {
            uri.push('?');
            uri.push_str(&canonical_query);
        }

        let payload_hash = payload.as_ref().map_or(EMPTY_HASH, |payload| payload.hash);
        let now = Utc::now();
        let date = now.format("%Y%m%d").to_string();
        let timestamp = now.format("%Y%m%dT%H%M%SZ").to_string();
        let mut headers = vec![
            ("host", host.as_str()),
            ("x-amz-content-sha256", payload_hash),
            ("x-amz-date", timestamp.as_str()),
        ];
        headers.extend_from_slice(extra_headers);
        if let Some(payload) = &payload {
            headers.push(("content-type", payload.content_type));
        }
        if !self.credentials.token.is_empty() {
            headers.push(("x-amz-security-token", &self.credentials.token));
        }
        headers.sort_unstable_by_key(|(name, _)| *name);
        let canonical_headers: String = headers.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
        let names = headers
            .iter()
            .map(|(k, _)| *k)
            .collect::<Vec<_>>()
            .join(";");
        let request = format!(
            "{method}\n{path}\n{canonical_query}\n{canonical_headers}\n{names}\n{payload_hash}"
        );
        let scope = format!("{date}/{region}/s3/aws4_request");
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{:x}",
            Sha256::digest(request)
        );
        let signature = signature(&self.credentials.secret, &date, &region, &string_to_sign);
        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={signature}",
            self.connection.access_key
        );

        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("Authorization", authorization);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let response = if let Some(payload) = payload {
            self.agent.run(
                request
                    .header("Content-Length", payload.length)
                    .body(payload.body)?,
            )
        } else {
            self.agent.run(request.body(())?)
        }
        .context("Could not reach the S3 endpoint")?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        if status.as_u16() == 412 && extra_headers.contains(&("if-none-match", "*")) {
            bail!("An object with this name already exists.");
        }
        let expected_region = response
            .headers()
            .get("x-amz-bucket-region")
            .and_then(|v| v.to_str().ok());
        if let Some(expected) = expected_region.filter(|r| {
            *r != region
                && !r.is_empty()
                && r.len() < 40
                && r.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        }) {
            return Err(BucketRegion(expected.to_owned()).into());
        }
        let mut body = response.into_body().into_reader().take(16384);
        let mut message = String::new();
        let parsed = body
            .read_to_string(&mut message)
            .ok()
            .and_then(|_| quick_xml::de::from_str::<S3Error>(&message).ok());
        Err(HttpFailure {
            status: status.as_u16(),
            code: parsed.map(|error| error.code).unwrap_or_default(),
        }
        .into())
    }
}

struct SignedBody<'a> {
    hash: &'a str,
    body: SendBody<'a>,
    length: u64,
    content_type: &'a str,
}

#[derive(Debug)]
struct HttpFailure {
    status: u16,
    code: String,
}

impl std::fmt::Display for HttpFailure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.code.is_empty() {
            write!(out, "S3 returned HTTP {}.", self.status)
        } else {
            write!(out, "S3 returned {} (HTTP {}).", self.code, self.status)
        }
    }
}

impl std::error::Error for HttpFailure {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferUpdate {
    Preparing { bytes: u64, total: u64 },
    Streaming { bytes: u64, total: Option<u64> },
}

#[derive(Default)]
pub struct DownloadOptions<'a> {
    pub overwrite: bool,
    pub expected_size: Option<u64>,
    pub version: Option<&'a str>,
    pub cancellation: Option<&'a Cancellation>,
}

#[derive(Default)]
pub struct Cancellation(std::sync::atomic::AtomicBool);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn requested(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

fn check_cancel(cancellation: Option<&Cancellation>) -> io::Result<()> {
    if cancellation.is_some_and(Cancellation::requested) {
        return Err(io::Error::other("Transfer canceled."));
    }
    Ok(())
}

struct ProgressReader<'a, R, F> {
    cancellation: Option<&'a Cancellation>,
    inner: R,
    update: F,
    bytes: u64,
}

impl<'a, R, F> ProgressReader<'a, R, F> {
    fn new(inner: R, update: F) -> Self {
        Self {
            cancellation: None,
            inner,
            update,
            bytes: 0,
        }
    }

    fn cancellable(mut self, cancellation: Option<&'a Cancellation>) -> Self {
        self.cancellation = cancellation;
        self
    }
}

impl<R: Read, F: FnMut(u64)> Read for ProgressReader<'_, R, F> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        check_cancel(self.cancellation)?;
        let count = self.inner.read(buffer)?;
        if count > 0 {
            self.bytes += count as u64;
            (self.update)(self.bytes);
        }
        Ok(count)
    }
}

#[derive(Debug)]
struct BucketRegion(String);

impl std::fmt::Display for BucketRegion {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            out,
            "This bucket uses {}. Set the connection region to {}.",
            self.0, self.0
        )
    }
}

impl std::error::Error for BucketRegion {}

const EMPTY_HASH: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn canonical_query(query: &[(&str, &str)]) -> String {
    let mut pairs: Vec<_> = query
        .iter()
        .map(|(k, v)| (encode(k, false), encode(v, false)))
        .collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn signature(secret: &str, date: &str, region: &str, string_to_sign: &str) -> String {
    let secret = format!("AWS4{secret}");
    let date_key = sign(secret.as_bytes(), date.as_bytes());
    let region_key = sign(&date_key, region.as_bytes());
    let service_key = sign(&region_key, b"s3");
    let signing_key = sign(&service_key, b"aws4_request");
    sign(&signing_key, string_to_sign.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn sign(key: &[u8], value: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(value);
    mac.finalize().into_bytes().into()
}

fn encode(value: &str, allow_slash: bool) -> String {
    let mut output = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) || (allow_slash && byte == b'/')
        {
            output.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(output, "%{byte:02X}");
        }
    }
    output
}

fn validate_bucket(bucket: &str) -> Result<()> {
    ensure!(
        !bucket.is_empty()
            && bucket != "."
            && bucket != ".."
            && bucket
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)),
        "Enter a valid bucket name."
    );
    Ok(())
}

fn xml<T: for<'de> Deserialize<'de>>(response: Response<Body>) -> Result<T> {
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .take(16 * 1024 * 1024 + 1)
        .read_to_string(&mut text)?;
    ensure!(
        text.len() <= 16 * 1024 * 1024,
        "The S3 listing response was too large."
    );
    quick_xml::de::from_str(&text).context("Could not read the S3 listing.")
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct S3Error {
    #[serde(default)]
    code: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct BucketList {
    buckets: Buckets,
}

#[derive(Deserialize)]
struct Buckets {
    #[serde(default, rename = "Bucket")]
    items: Vec<Bucket>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Bucket {
    name: String,
    #[serde(default)]
    creation_date: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ObjectList {
    #[serde(default)]
    contents: Vec<Object>,
    #[serde(default)]
    common_prefixes: Vec<CommonPrefix>,
    #[serde(default)]
    encoding_type: String,
    #[serde(default)]
    is_truncated: bool,
    next_continuation_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Object {
    key: String,
    size: u64,
    last_modified: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CommonPrefix {
    prefix: String,
}

fn profile_path() -> Option<PathBuf> {
    #[cfg(all(feature = "desktop", target_os = "macos"))]
    return std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|p| p.join("Library/Application Support/S3UI/connections.json"));
    #[cfg(not(all(feature = "desktop", target_os = "macos")))]
    None
}

#[cfg(feature = "desktop")]
pub fn load_dark_mode() -> Result<Option<bool>> {
    let Some(path) = profile_path() else {
        return Ok(None);
    };
    match fs::read(path.with_file_name("appearance.json")) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg(feature = "desktop")]
pub fn save_dark_mode(dark: bool) -> Result<()> {
    let Some(path) = profile_path() else {
        return Ok(());
    };
    let folder = path
        .parent()
        .context("Could not locate the settings folder.")?;
    fs::create_dir_all(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    serde_json::to_writer(&mut file, &dark)?;
    file.flush()?;
    file.persist(path.with_file_name("appearance.json"))
        .context("Could not save appearance settings.")?;
    Ok(())
}

pub fn load_connections() -> Result<Vec<Connection>> {
    let Some(path) = profile_path() else {
        return Ok(Vec::new());
    };
    match fs::read(path) {
        Ok(bytes) => {
            let mut profiles: Vec<Connection> =
                serde_json::from_slice(&bytes).context("Could not read saved connections.")?;
            profiles.retain(|connection| connection.id != ENVIRONMENT_CONNECTION_ID);
            Ok(profiles)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

pub fn save_connections(connections: &[Connection]) -> Result<()> {
    let Some(path) = profile_path() else {
        return Ok(());
    };
    let folder = path
        .parent()
        .context("Could not locate the connections folder.")?;
    fs::create_dir_all(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    let saved: Vec<_> = connections
        .iter()
        .filter(|connection| connection.id != ENVIRONMENT_CONNECTION_ID)
        .collect();
    serde_json::to_writer_pretty(&mut file, &saved)?;
    file.flush()?;
    file.persist(path)
        .context("Could not save connection settings.")?;
    Ok(())
}

#[cfg(all(feature = "desktop", target_os = "macos"))]
pub fn read_credentials(id: &str) -> Result<Credentials> {
    let data = security_framework::passwords::get_generic_password("S3UI S3 connection", id)
        .context("Could not load credentials from the macOS Keychain. Edit the connection to enter them again.")?;
    Ok(serde_json::from_slice(&data)?)
}

#[cfg(all(feature = "desktop", target_os = "macos"))]
pub fn save_credentials(id: &str, credentials: &Credentials) -> Result<()> {
    security_framework::passwords::set_generic_password(
        "S3UI S3 connection",
        id,
        &serde_json::to_vec(credentials)?,
    )
    .context("Could not save credentials to the macOS Keychain.")
}

#[cfg(all(feature = "desktop", target_os = "macos"))]
pub fn remove_credentials(id: &str) {
    let _ = security_framework::passwords::delete_generic_password("S3UI S3 connection", id);
}

#[cfg(not(all(feature = "desktop", target_os = "macos")))]
pub fn read_credentials(_: &str) -> Result<Credentials> {
    bail!("Re-enter credentials to connect.")
}

#[cfg(not(all(feature = "desktop", target_os = "macos")))]
pub fn save_credentials(_: &str, _: &Credentials) -> Result<()> {
    Ok(())
}

#[cfg(not(all(feature = "desktop", target_os = "macos")))]
pub fn remove_credentials(_: &str) {}

pub fn format_date(raw: &str) -> String {
    DateTime::parse_from_rfc3339(raw)
        .map(|date| date.format("%b %-d, %Y").to_string())
        .unwrap_or_else(|_| {
            if raw.is_empty() {
                "—".into()
            } else {
                raw.into()
            }
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn environment_connection_requires_both_keys_and_supports_custom_endpoints() -> Result<()> {
        let read = |vars: &[(&str, &str)]| {
            read_environment_connection(|name| {
                Ok(vars
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned()))
            })
        };
        assert!(read(&[("AWS_REGION", "eu-west-3")])?.is_none());
        assert!(read(&[("AWS_ACCESS_KEY_ID", "fixture")]).is_err());
        let keys = [
            ("AWS_ACCESS_KEY_ID", "fixture"),
            ("AWS_SECRET_ACCESS_KEY", "fixture-secret"),
        ];
        let (aws, _) = read(&keys)?.unwrap();
        assert_eq!(aws.region, "us-east-1");
        assert!(!aws.path_style);
        let mut settings = keys.to_vec();
        settings.extend([
            ("AWS_REGION", "eu-west-3"),
            ("AWS_DEFAULT_REGION", "us-east-2"),
            ("AWS_SESSION_TOKEN", "fixture-token"),
            ("AWS_ENDPOINT_URL_S3", "https://s3-fallback.example"),
            ("S3UI_S3_ENDPOINT", "https://s3.example"),
            ("S3UI_S3_BUCKET", "fixture-bucket"),
        ]);
        let (connection, credentials) = read(&settings)?.unwrap();
        assert_eq!(connection.id, ENVIRONMENT_CONNECTION_ID);
        assert_eq!(connection.bucket, "fixture-bucket");
        assert_eq!(connection.endpoint, "https://s3.example");
        assert_eq!(connection.region, "eu-west-3");
        assert!(connection.path_style);
        assert_eq!(credentials.token, "fixture-token");
        settings.push(("S3UI_S3_PATH_STYLE", "false"));
        assert!(!read(&settings)?.unwrap().0.path_style);
        Ok(())
    }

    use super::*;
    use ureq::unversioned::transport::set_handler_cb;

    #[test]
    fn matches_the_aws_get_object_signature_example() {
        let canonical = format!(
            "GET\n/test.txt\n\nhost:examplebucket.s3.amazonaws.com\nrange:bytes=0-9\nx-amz-content-sha256:{EMPTY_HASH}\nx-amz-date:20130524T000000Z\n\nhost;range;x-amz-content-sha256;x-amz-date\n{EMPTY_HASH}"
        );
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n20130524T000000Z\n20130524/us-east-1/s3/aws4_request\n{:x}",
            Sha256::digest(canonical)
        );
        assert_eq!(
            signature(
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
                "20130524",
                "us-east-1",
                &to_sign
            ),
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn discovers_the_bucket_region_on_aws() -> Result<()> {
        set_handler_cb(
            "bucket.s3.us-east-1.amazonaws.com",
            301,
            &[
                ("Content-Length", "0"),
                ("x-amz-bucket-region", "eu-west-3"),
            ],
            b"",
            |_| {},
        );
        let listing = "<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>";
        set_handler_cb(
            "bucket.s3.eu-west-3.amazonaws.com",
            200,
            &[("Content-Length", &listing.len().to_string())],
            listing.as_bytes(),
            |request| {
                assert!(
                    request.headers()["authorization"]
                        .to_str()
                        .unwrap()
                        .contains("/eu-west-3/s3/aws4_request")
                );
            },
        );
        let client = S3::new(
            Connection {
                id: "test".into(),
                credential_id: String::new(),
                name: "Test".into(),
                endpoint: String::new(),
                region: "us-east-1".into(),
                bucket: "bucket".into(),
                access_key: "test-id".into(),
                path_style: false,
            },
            Credentials {
                secret: "test-key".into(),
                token: String::new(),
            },
        )?;
        let page = client.list(Some("bucket"), "", None)?;
        assert!(page.entries.is_empty());
        assert_eq!(client.bucket_regions.lock().unwrap()["bucket"], "eu-west-3");
        Ok(())
    }

    #[test]
    fn lists_buckets_and_paginated_prefixes_and_transfers_objects() -> Result<()> {
        fn mock(
            pattern: &'static str,
            status: u16,
            body: &'static str,
            check: impl Fn(&Request<()>) + Send + Sync + 'static,
        ) {
            set_handler_cb(
                pattern,
                status,
                &[
                    ("Content-Length", &body.len().to_string()),
                    ("Connection", "close"),
                ],
                body.as_bytes(),
                check,
            );
        }

        mock(
            "continuation-token=first%2B%2F%3D",
            200,
            "<ListBucketResult><IsTruncated>false</IsTruncated><EncodingType>url</EncodingType></ListBucketResult>",
            |_| {},
        );
        mock(
            "list-type=2",
            200,
            "<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><IsTruncated>true</IsTruncated><EncodingType>url</EncodingType><Contents><Key>docs%2F%20report%2B%C3%A9.txt%20</Key><LastModified>2026-01-02T03:04:05Z</LastModified><Size>5</Size></Contents><CommonPrefixes><Prefix>docs%2Fnested%2F</Prefix></CommonPrefixes><NextContinuationToken>first+/=</NextContinuationToken></ListBucketResult>",
            |req| {
                assert_eq!(req.uri().path(), "/my-bucket/");
                assert!(req.uri().query().unwrap().ends_with("prefix=docs%2F"));
                assert_eq!(req.headers()["x-amz-security-token"], "session-token");
                assert!(
                    req.headers()["authorization"]
                        .to_str()
                        .unwrap()
                        .contains("/us-east-1/s3/aws4_request")
                );
            },
        );
        mock("report%2B%C3%A9.txt%20", 200, "hello", |req| {
            assert_eq!(req.method(), "GET");
            assert_eq!(
                req.uri().path(),
                "/my-bucket/docs/%20report%2B%C3%A9.txt%20"
            );
        });
        mock("new%20file.txt", 200, "", |req| {
            assert_eq!(req.method(), "PUT");
            assert_eq!(req.headers()["content-length"], "5");
            assert_eq!(req.headers()["if-none-match"], "*");
            assert_eq!(
                req.headers()["x-amz-content-sha256"],
                format!("{:x}", Sha256::digest(b"hello"))
            );
        });
        mock("already-there", 412, "", |_| {});
        mock("delete%20%2B%20me.txt", 204, "", |req| {
            assert_eq!(req.method(), "DELETE");
            assert_eq!(req.uri().path(), "/my-bucket/docs/delete%20%2B%20me.txt");
            assert!(req.headers().contains_key("authorization"));
        });
        mock(
            "delete-forbidden",
            403,
            "<Error><Code>AccessDenied</Code></Error>",
            |_| {},
        );
        mock(
            "127.0.0.1/",
            200,
            "<ListAllMyBucketsResult><Buckets><Bucket><Name>my-bucket</Name></Bucket></Buckets></ListAllMyBucketsResult>",
            |_| {},
        );
        let client = S3::new(
            Connection {
                id: "test".into(),
                credential_id: String::new(),
                name: "Test".into(),
                endpoint: "http://127.0.0.1".into(),
                region: "us-east-1".into(),
                bucket: String::new(),
                access_key: "test-id".into(),
                path_style: true,
            },
            Credentials {
                secret: "test-key".into(),
                token: "session-token".into(),
            },
        )?;
        let buckets = client.list(None, "", None)?;
        assert_eq!(buckets.entries[0].key, "my-bucket");
        let page = client.list(Some("my-bucket"), "docs/", None)?;
        assert_eq!(page.entries[0].key, "docs/nested/");
        assert_eq!(page.entries[1].key, "docs/ report+é.txt ");
        assert_eq!(page.next.as_deref(), Some("first+/="));
        assert!(
            client
                .list(Some("my-bucket"), "docs/", page.next.as_deref())?
                .next
                .is_none()
        );
        let target = tempfile::tempdir()?;
        let path = target.path().join("download");
        let mut download_updates = Vec::new();
        assert_eq!(
            client.download(
                "my-bucket",
                &page.entries[1].key,
                &path,
                true,
                None,
                |update| { download_updates.push(update) },
            )?,
            5
        );
        assert_eq!(
            download_updates.first(),
            Some(&TransferUpdate::Streaming {
                bytes: 0,
                total: Some(5)
            })
        );
        assert_eq!(
            download_updates.last(),
            Some(&TransferUpdate::Streaming {
                bytes: 5,
                total: Some(5)
            })
        );
        assert_eq!(fs::read(&path)?, b"hello");
        let batch_path = target.path().join("batch-download");
        client.download(
            "my-bucket",
            &page.entries[1].key,
            &batch_path,
            false,
            None,
            |_| {},
        )?;
        assert_eq!(fs::read(&batch_path)?, b"hello");
        fs::write(&batch_path, b"preserve me")?;
        assert!(
            client
                .download(
                    "my-bucket",
                    &page.entries[1].key,
                    &batch_path,
                    false,
                    None,
                    |_| {}
                )
                .is_err()
        );
        assert_eq!(fs::read(&batch_path)?, b"preserve me");
        client.delete_object("my-bucket", "docs/delete + me.txt")?;
        assert!(
            client
                .delete_object("my-bucket", "delete-forbidden")
                .unwrap_err()
                .to_string()
                .contains("AccessDenied")
        );
        let upload_updates = std::sync::Arc::new(Mutex::new(Vec::new()));
        let captured = upload_updates.clone();
        assert_eq!(
            client.upload("my-bucket", "docs/new file.txt", &path, move |update| {
                captured.lock().unwrap().push(update);
            })?,
            5
        );
        assert_eq!(
            *upload_updates.lock().unwrap(),
            vec![
                TransferUpdate::Preparing { bytes: 0, total: 5 },
                TransferUpdate::Preparing { bytes: 5, total: 5 },
                TransferUpdate::Streaming {
                    bytes: 0,
                    total: Some(5)
                },
                TransferUpdate::Streaming {
                    bytes: 5,
                    total: Some(5)
                },
            ]
        );
        assert!(
            client
                .upload("my-bucket", "already-there", &path, |_| {})
                .unwrap_err()
                .to_string()
                .contains("already exists")
        );
        Ok(())
    }
}
