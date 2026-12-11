use super::*;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FolderPath {
    pub bucket: String,
    pub prefix: String,
}

impl FolderPath {
    pub fn parse(address: &str) -> Result<Self> {
        let address = address.trim();
        let address = address
            .strip_prefix("s3://")
            .context("Enter a folder path beginning with s3://.")?;
        let (bucket, prefix) = address.split_once('/').unwrap_or((address, ""));
        validate_bucket(bucket)?;
        let mut prefix = prefix.to_owned();
        if !prefix.is_empty() && !prefix.ends_with('/') {
            prefix.push('/');
        }
        ensure!(
            prefix.len() <= 1024
                && !prefix.chars().any(char::is_control)
                && !prefix.split('/').any(|part| matches!(part, "." | "..")),
            "This folder path is not supported."
        );
        Ok(Self {
            bucket: bucket.into(),
            prefix,
        })
    }
}

impl std::fmt::Display for FolderPath {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "s3://{}/{}", self.bucket, self.prefix)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PinnedFolder {
    pub connection: String,
    pub path: FolderPath,
}

pub fn load_pins() -> Result<Vec<PinnedFolder>> {
    let Some(path) = profile_path().map(|path| path.with_file_name("pinned-folders.json")) else {
        return Ok(Vec::new());
    };
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

pub fn save_pins(pins: &[PinnedFolder]) -> Result<()> {
    let Some(path) = profile_path().map(|path| path.with_file_name("pinned-folders.json")) else {
        return Ok(());
    };
    let folder = path
        .parent()
        .context("Could not locate the settings folder.")?;
    fs::create_dir_all(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    serde_json::to_writer_pretty(&mut file, pins)?;
    file.flush()?;
    file.persist(path)?;
    Ok(())
}

#[derive(Serialize)]
pub struct ObjectInfo {
    pub headers: std::collections::BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ObjectVersion {
    pub version_id: String,
    pub is_latest: bool,
    pub last_modified: String,
    #[serde(default)]
    pub size: u64,
    #[serde(skip_deserializing)]
    pub deleted: bool,
    #[serde(skip_serializing)]
    key: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VersionCursor {
    pub key: String,
    pub version: String,
}

#[derive(Serialize)]
pub struct VersionPage {
    pub items: Vec<ObjectVersion>,
    pub next: Option<VersionCursor>,
}

impl S3 {
    pub(super) fn folder_objects(
        &self,
        bucket: &str,
        prefix: &str,
        cancellation: Option<&Cancellation>,
    ) -> Result<Vec<Entry>> {
        ensure!(
            !prefix.is_empty() && prefix.ends_with('/'),
            "Choose an S3 folder."
        );
        let mut objects = Vec::new();
        let mut keys = std::collections::HashSet::new();
        let mut cursors = std::collections::HashSet::new();
        let mut cursor = None;
        loop {
            ensure!(
                !cancellation.is_some_and(Cancellation::requested),
                "Download canceled."
            );
            let page = self.list_bucket(bucket, prefix, cursor.as_deref(), false)?;
            for entry in page.entries {
                ensure!(
                    entry.kind == Kind::Object && entry.key.starts_with(prefix),
                    "The endpoint returned an unexpected entry while listing the folder."
                );
                if keys.insert(entry.key.clone()) {
                    objects.push(entry);
                }
            }
            cursor = page.next;
            let Some(token) = &cursor else { break };
            ensure!(
                cursors.insert(token.clone()),
                "The endpoint repeated a folder listing cursor."
            );
        }
        Ok(objects)
    }

    /// Lists all objects in a folder and checks that their keys can become local paths.
    pub fn folder_download(
        &self,
        bucket: &str,
        prefix: &str,
        cancellation: Option<&Cancellation>,
    ) -> Result<Vec<(Entry, String)>> {
        let folder = prefix.strip_suffix('/').context("Choose an S3 folder.")?;
        let root = folder.rsplit('/').next().unwrap_or_default();
        validate_download_segment(root)?;

        let mut files = Vec::new();
        let mut paths = std::collections::BTreeMap::new();
        for entry in self.folder_objects(bucket, prefix, cancellation)? {
            let relative = entry
                .key
                .strip_prefix(prefix)
                .context("The endpoint returned an object outside the requested folder.")?;
            let directory = entry.size == 0 && entry.key.ends_with('/');
            if relative.is_empty() && directory {
                continue;
            }
            let relative = if directory {
                relative.strip_suffix('/').unwrap_or(relative)
            } else {
                relative
            };
            let mut path = root.to_owned();
            let mut components = relative.split('/').peekable();
            while let Some(segment) = components.next() {
                validate_download_segment(segment)?;
                path.push('/');
                path.push_str(segment);
                let is_directory = components.peek().is_some() || directory;
                match paths.entry(path.to_lowercase()) {
                    std::collections::btree_map::Entry::Vacant(slot) => {
                        slot.insert((path.clone(), is_directory));
                    }
                    std::collections::btree_map::Entry::Occupied(slot) => {
                        ensure!(
                            is_directory && slot.get() == &(path.clone(), true),
                            "Two S3 keys would use the same local path: {path}."
                        );
                    }
                }
            }
            if directory {
                path.push('/');
            }
            files.push((entry, path));
        }
        Ok(files)
    }

    pub(super) fn download_stream(
        &self,
        bucket: &str,
        key: &str,
        destination: &mut impl Write,
        options: &DownloadOptions<'_>,
        progress: &mut impl FnMut(TransferUpdate),
    ) -> Result<u64> {
        let mut response = self.stream_version(bucket, key, None, options.version)?;
        let etag = response
            .headers()
            .get("etag")
            .and_then(|value| value.to_str().ok())
            .filter(|value| value.starts_with('"') && value.ends_with('"'))
            .map(str::to_owned);
        let total = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());
        let mut received = 0;
        let mut resumes = 0;
        let mut buffer = vec![0; 128 * 1024];
        'request: loop {
            let mut reader = response.into_body().into_reader();
            progress(TransferUpdate::Streaming {
                bytes: received,
                total,
            });
            loop {
                check_cancel(options.cancellation)?;
                let error = match reader.read(&mut buffer) {
                    Ok(0) if total.is_none_or(|total| total == received) => return Ok(received),
                    Ok(0) => {
                        io::Error::new(io::ErrorKind::UnexpectedEof, "S3 ended the download early.")
                    }
                    Ok(count) => {
                        destination.write_all(&buffer[..count])?;
                        received += count as u64;
                        ensure!(
                            total.is_none_or(|total| received <= total),
                            "S3 sent more data than expected."
                        );
                        progress(TransferUpdate::Streaming {
                            bytes: received,
                            total,
                        });
                        continue;
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => error,
                };
                let (Some(etag), Some(total)) = (etag.as_deref(), total) else {
                    return Err(error.into());
                };
                if resumes == 2 || received == 0 || received >= total {
                    return Err(error.into());
                }
                resumes += 1;
                let range = format!("bytes={received}-");
                response = self
                    .object_response(bucket, key, Some(&range), options.version, Some(etag))
                    .context("Could not resume the download.")?;
                let expected_range = format!("bytes {received}-{}/{total}", total - 1);
                ensure!(
                    response.status() == 206
                        && response
                            .headers()
                            .get("content-range")
                            .is_some_and(|value| value.as_bytes() == expected_range.as_bytes())
                        && response
                            .headers()
                            .get("etag")
                            .is_some_and(|value| value.as_bytes() == etag.as_bytes()),
                    "S3 could not resume the same object at the expected byte."
                );
                continue 'request;
            }
        }
    }

    pub fn search_page(
        &self,
        bucket: &str,
        prefix: &str,
        term: &str,
        cursor: Option<&str>,
    ) -> Result<Page> {
        let term = term.to_lowercase();
        ensure!(!term.trim().is_empty(), "Enter a search term.");
        let mut page = self.list_bucket(bucket, prefix, cursor, false)?;
        page.entries.retain(|entry| {
            !(entry.size == 0 && entry.key.ends_with('/'))
                && entry.key.to_lowercase().contains(&term)
        });
        Ok(page)
    }

    pub fn object_info(&self, bucket: &str, key: &str) -> Result<ObjectInfo> {
        let response = self.request("HEAD", Some(bucket), key, &[], &[], None)?;
        let headers = response
            .headers()
            .iter()
            .filter(|(name, _)| {
                let name = name.as_str();
                name.starts_with("x-amz-meta-")
                    || matches!(
                        name,
                        "etag"
                            | "content-type"
                            | "content-length"
                            | "content-encoding"
                            | "cache-control"
                            | "content-disposition"
                            | "last-modified"
                            | "x-amz-storage-class"
                            | "x-amz-version-id"
                            | "x-amz-server-side-encryption"
                    )
            })
            .map(|(name, value)| {
                (
                    name.to_string(),
                    value.to_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        Ok(ObjectInfo { headers })
    }

    pub fn object_tags(
        &self,
        bucket: &str,
        key: &str,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Tagging {
            tag_set: TagSet,
        }
        #[derive(Deserialize)]
        struct TagSet {
            #[serde(default, rename = "Tag")]
            items: Vec<Tag>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Tag {
            key: String,
            value: String,
        }
        let response = self.request("GET", Some(bucket), key, &[("tagging", "")], &[], None)?;
        let tags: Tagging = xml(response)?;
        Ok(tags
            .tag_set
            .items
            .into_iter()
            .map(|tag| (tag.key, tag.value))
            .collect())
    }

    pub fn object_versions(
        &self,
        bucket: &str,
        key: &str,
        cursor: Option<&VersionCursor>,
    ) -> Result<VersionPage> {
        #[derive(Deserialize)]
        enum Record {
            Version(ObjectVersion),
            DeleteMarker(ObjectVersion),
            #[serde(other)]
            Other,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Listing {
            #[serde(default, rename = "$value")]
            records: Vec<Record>,
            #[serde(default)]
            encoding_type: String,
            #[serde(default)]
            is_truncated: bool,
            next_key_marker: Option<String>,
            #[serde(rename = "NextVersionIdMarker")]
            next_version_id_marker: Option<String>,
        }
        let mut query = vec![
            ("versions", ""),
            ("prefix", key),
            ("encoding-type", "url"),
            ("max-keys", "100"),
        ];
        if let Some(cursor) = cursor {
            query.push(("key-marker", &cursor.key));
            query.push(("version-id-marker", &cursor.version));
        }
        let response = self.request("GET", Some(bucket), "", &query, &[], None)?;
        let listing: Listing = xml(response)?;
        let decode = |value: &str| -> Result<String> {
            if listing.encoding_type == "url" {
                Ok(percent_decode_str(value).decode_utf8()?.into_owned())
            } else {
                Ok(value.into())
            }
        };
        let mut items = Vec::new();
        for record in listing.records {
            let (mut item, deleted) = match record {
                Record::Version(item) => (item, false),
                Record::DeleteMarker(item) => (item, true),
                Record::Other => continue,
            };
            if decode(&item.key)? == key {
                item.deleted = deleted;
                items.push(item);
            }
        }
        items.sort_by(|a, b| b.last_modified.cmp(&a.last_modified));
        let next = match (listing.next_key_marker, listing.next_version_id_marker) {
            (Some(marker), Some(version)) if listing.is_truncated && decode(&marker)? == key => {
                let next = VersionCursor {
                    key: key.into(),
                    version,
                };
                ensure!(
                    Some(&next) != cursor,
                    "The endpoint repeated the version cursor."
                );
                Some(next)
            }
            _ => None,
        };
        Ok(VersionPage { items, next })
    }
}

fn validate_download_segment(segment: &str) -> Result<()> {
    let device = segment
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    ensure!(
        !segment.is_empty()
            && !segment.ends_with(['.', ' '])
            && !segment
                .chars()
                .any(|c| c.is_control()
                    || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            && !matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !(device.len() == 4
                && (device.starts_with("COM") || device.starts_with("LPT"))
                && matches!(device.as_bytes()[3], b'1'..=b'9')),
        "The S3 path segment {segment:?} cannot be saved as a local name."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::middleware::{Middleware, MiddlewareNext};

    struct InterruptedObject;

    impl Middleware for InterruptedObject {
        fn handle(
            &self,
            request: Request<SendBody<'_>>,
            _: MiddlewareNext<'_>,
        ) -> std::result::Result<Response<Body>, ureq::Error> {
            assert_eq!(request.uri().path(), "/fixture/data");
            let mut response = Response::builder().header("etag", "\"fixture\"");
            let data: &[u8] = if let Some(range) = request.headers().get("range") {
                assert_eq!(range, "bytes=4-");
                assert_eq!(request.headers()["if-match"], "\"fixture\"");
                response = response
                    .status(206)
                    .header("content-range", "bytes 4-7/8")
                    .header("content-length", "4");
                b"efgh"
            } else {
                response = response.header("content-length", "8");
                b"abcd"
            };
            Ok(response.body(Body::builder().data(data)).unwrap())
        }
    }

    #[test]
    fn download_resumes_at_verified_byte_boundary() -> Result<()> {
        let mut client = S3::new(
            Connection {
                id: "fixture".into(),
                credential_id: String::new(),
                name: "Fixture".into(),
                endpoint: "http://127.0.0.1".into(),
                region: "us-east-1".into(),
                bucket: "fixture".into(),
                access_key: "fixture".into(),
                path_style: true,
            },
            Credentials {
                secret: "fixture".into(),
                token: String::new(),
            },
        )?;
        client.agent = Agent::config_builder()
            .middleware(InterruptedObject)
            .build()
            .new_agent();
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("download");
        assert_eq!(
            client.download("fixture", "data", &path, false, Some(8), |_| {})?,
            8
        );
        assert_eq!(fs::read(path)?, b"abcdefgh");
        Ok(())
    }
}
