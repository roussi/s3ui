use std::collections::BTreeMap;

use super::*;

const COPY_LIMIT: u64 = 5_000_000_000;

/// A validated edit within a single bucket.
pub struct ObjectEdit {
    action: EditAction,
    destination: String,
}

enum EditAction {
    CreateFolder,
    RenameFile(String),
    RenameFolder(String),
}

#[derive(Default, Serialize)]
pub struct FolderDeletion {
    pub deleted: usize,
    pub failed: usize,
    pub first_error: Option<String>,
}

impl ObjectEdit {
    pub fn folder(prefix: &str, name: &str) -> Result<Self> {
        ensure!(
            prefix.is_empty() || prefix.ends_with('/'),
            "Choose a folder."
        );
        validate_name(name)?;
        let destination = format!("{prefix}{name}/");
        validate_key(&destination)?;
        Ok(Self {
            action: EditAction::CreateFolder,
            destination,
        })
    }

    pub fn rename(key: &str, name: &str) -> Result<Self> {
        validate_key(key)?;
        ensure!(!key.ends_with('/'), "Choose a file to rename.");
        validate_name(name)?;
        let destination = match key.rsplit_once('/') {
            Some((parent, _)) => format!("{parent}/{name}"),
            None => name.to_owned(),
        };
        validate_key(&destination)?;
        ensure!(destination != key, "Enter a different name.");
        Ok(Self {
            action: EditAction::RenameFile(key.to_owned()),
            destination,
        })
    }

    pub fn rename_folder(prefix: &str, name: &str) -> Result<Self> {
        validate_folder_prefix(prefix)?;
        let folder = prefix.strip_suffix('/').unwrap();
        let parent = folder.rfind('/').map_or("", |index| &folder[..=index]);
        let mut edit = Self::folder(parent, name)?;
        ensure!(edit.destination != prefix, "Enter a different name.");
        edit.action = EditAction::RenameFolder(prefix.to_owned());
        Ok(edit)
    }

    pub fn apply(self, client: &S3, bucket: &str) -> Result<()> {
        match self.action {
            EditAction::CreateFolder => {
                client.request(
                    "PUT",
                    Some(bucket),
                    &self.destination,
                    &[],
                    &[("if-none-match", "*")],
                    Some(SignedBody {
                        hash: EMPTY_HASH,
                        body: SendBody::from_reader(&mut io::empty()),
                        length: 0,
                        content_type: "application/octet-stream",
                    }),
                )?;
                Ok(())
            }
            EditAction::RenameFile(source) => {
                client.rename_file(bucket, &source, &self.destination)
            }
            EditAction::RenameFolder(source) => {
                client.rename_folder(bucket, &source, &self.destination)
            }
        }
    }
}

fn validate_folder_prefix(prefix: &str) -> Result<()> {
    validate_key(prefix)?;
    ensure!(
        prefix.ends_with('/') && !prefix.trim_matches('/').is_empty(),
        "Choose a folder inside the bucket."
    );
    Ok(())
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty()
            && !matches!(name, "." | "..")
            && !name.contains('/')
            && !name.chars().any(char::is_control),
        "Enter a name without slashes or control characters."
    );
    Ok(())
}

fn validate_key(key: &str) -> Result<()> {
    ensure!(
        !key.is_empty() && key.len() <= 1024,
        "An S3 key must be 1–1024 bytes."
    );
    ensure!(
        !key.split('/').any(|part| matches!(part, "." | ".."))
            && !key.chars().any(char::is_control),
        "This S3 path contains an unsupported segment or control character."
    );
    Ok(())
}

impl S3 {
    fn rename_file(&self, bucket: &str, source: &str, destination: &str) -> Result<()> {
        let moved = self.relocate_file(bucket, source, destination, true, Conflict::Skip)?;
        ensure!(moved, "An object with this name already exists.");
        Ok(())
    }

    fn destination_exists(&self, bucket: &str, key: &str) -> Result<bool> {
        match self.request("HEAD", Some(bucket), key, &[], &[], None) {
            Ok(_) => Ok(true),
            Err(error)
                if error
                    .downcast_ref::<HttpFailure>()
                    .is_some_and(|e| e.status == 404) =>
            {
                Ok(false)
            }
            Err(error) => Err(error).context("Could not check the destination."),
        }
    }

    fn relocate_file(
        &self,
        bucket: &str,
        source: &str,
        destination: &str,
        moving: bool,
        conflict: Conflict,
    ) -> Result<bool> {
        let head = self.request("HEAD", Some(bucket), source, &[], &[], None)?;
        let headers = head.headers();
        let etag =
            object_etag(headers).context("S3 did not return an ETag for the original file.")?;
        let size = headers
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .context("S3 did not return the size of the original file.")?;
        let mut candidate = destination.to_owned();
        if self.destination_exists(bucket, &candidate)? {
            match conflict {
                Conflict::Skip => return Ok(false),
                Conflict::Replace => {}
                Conflict::KeepBoth => {
                    let mut available = false;
                    for index in 2..=1000 {
                        candidate = alternate_key(destination, index);
                        validate_key(&candidate)?;
                        if !self.destination_exists(bucket, &candidate)? {
                            available = true;
                            break;
                        }
                    }
                    ensure!(available, "Could not find an available destination name.");
                }
            }
        }
        let destination = candidate.as_str();

        let copy_source = format!("/{bucket}/{}", encode(source, true));
        let mut copy_headers = Vec::new();
        for (name, value) in headers {
            let name = name.as_str();
            if matches!(
                name,
                "x-amz-storage-class"
                    | "x-amz-server-side-encryption"
                    | "x-amz-server-side-encryption-aws-kms-key-id"
                    | "x-amz-server-side-encryption-bucket-key-enabled"
                    | "x-amz-website-redirect-location"
            ) || (size > COPY_LIMIT
                && (name.starts_with("x-amz-meta-")
                    || matches!(
                        name,
                        "cache-control"
                            | "content-disposition"
                            | "content-encoding"
                            | "content-language"
                            | "content-type"
                            | "expires"
                    )))
            {
                copy_headers.push((name, value.to_str()?));
            }
        }
        if size > COPY_LIMIT {
            let tags = self.copy_tags(bucket, source, headers)?;
            if !tags.is_empty() {
                copy_headers.push(("x-amz-tagging", &tags));
            }
            self.copy_parts(
                bucket,
                destination,
                parallel::MultipartCopy {
                    source: &copy_source,
                    etag,
                    size,
                    protect_destination: conflict != Conflict::Replace,
                    headers: &copy_headers,
                },
            )?;
        } else {
            copy_headers.extend([
                ("x-amz-copy-source", copy_source.as_str()),
                ("x-amz-copy-source-if-match", etag),
            ]);
            if conflict != Conflict::Replace {
                copy_headers.push(("if-none-match", "*"));
            }
            let result =
                self.request("PUT", Some(bucket), destination, &[], &copy_headers, None)?;
            copied_etag(result)?;
        }

        if !moving {
            return Ok(true);
        }
        // Recheck the version as well as the ETag before removing the current key.
        let current = self
            .request("HEAD", Some(bucket), source, &[], &[], None)
            .context(
                "The copy succeeded, but S3 could not verify the original file before removing it.",
            )?;
        ensure!(
            object_etag(current.headers()) == Some(etag)
                && current.headers().get("x-amz-version-id") == headers.get("x-amz-version-id")
                && current.headers().get("last-modified") == headers.get("last-modified"),
            "The copy succeeded, but the original file changed and was kept."
        );
        self.request(
            "DELETE",
            Some(bucket),
            source,
            &[],
            &[("if-match", etag)],
            None,
        )
        .context("The copy succeeded, but S3 could not confirm removal of the original file.")?;
        Ok(true)
    }

    fn copy_tags(
        &self,
        bucket: &str,
        key: &str,
        headers: &ureq::http::HeaderMap,
    ) -> Result<String> {
        if headers
            .get("x-amz-tagging-count")
            .is_some_and(|count| count == "0")
        {
            return Ok(String::new());
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Tagging {
            tag_set: TagSet,
        }
        #[derive(Deserialize)]
        struct TagSet {
            #[serde(default, rename = "Tag")]
            entries: Vec<Tag>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Tag {
            key: String,
            value: String,
        }
        let result = self
            .request("GET", Some(bucket), key, &[("tagging", "")], &[], None)
            .context("Could not read the file’s tags for the multipart copy.")?;
        let tags: Tagging = xml(result)?;
        Ok(tags
            .tag_set
            .entries
            .iter()
            .map(|tag| format!("{}={}", encode(&tag.key, false), encode(&tag.value, false)))
            .collect::<Vec<_>>()
            .join("&"))
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Conflict {
    Skip,
    Replace,
    KeepBoth,
}

#[derive(Deserialize)]
pub struct Relocation {
    pub entries: Vec<Entry>,
    pub destination: FolderPath,
    pub moving: bool,
    pub conflict: Conflict,
}

#[derive(Default, Serialize)]
pub struct RelocationReport {
    pub completed: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

impl S3 {
    fn folder_exists(&self, bucket: &str, prefix: &str) -> Result<bool> {
        let listing = self.list_bucket(bucket, prefix, None, false)?;
        Ok(!listing.entries.is_empty() || listing.next.is_some())
    }

    fn rename_folder(&self, bucket: &str, source: &str, destination: &str) -> Result<()> {
        ensure!(
            !self.folder_exists(bucket, destination)?,
            "A folder with this name already exists."
        );
        let objects = self.folder_objects(bucket, source, None)?;
        ensure!(!objects.is_empty(), "This folder no longer exists.");
        let plan = objects
            .into_iter()
            .map(|entry| {
                let suffix = entry
                    .key
                    .strip_prefix(source)
                    .context("The object is outside the source folder.")?;
                let target = format!("{destination}{suffix}");
                validate_key(&entry.key)?;
                validate_key(&target)?;
                Ok((entry.key, target))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut moved = 0;
        for (key, target) in plan {
            match self.relocate_file(bucket, &key, &target, true, Conflict::Skip) {
                Ok(true) => moved += 1,
                Ok(false) => bail!(
                    "Renamed {moved} objects before stopping. The destination object {target} already exists."
                ),
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("Renamed {moved} objects before stopping at {key}.")
                    });
                }
            }
        }
        Ok(())
    }

    pub fn delete_folder(&self, bucket: &str, prefix: &str) -> Result<FolderDeletion> {
        validate_folder_prefix(prefix)?;
        let objects = self.folder_objects(bucket, prefix, None)?;
        for entry in &objects {
            validate_key(&entry.key)?;
        }
        let mut report = FolderDeletion::default();
        for entry in objects {
            match self.delete_object(bucket, &entry.key) {
                Ok(()) => report.deleted += 1,
                Err(error) => {
                    report.failed += 1;
                    report
                        .first_error
                        .get_or_insert_with(|| format!("{} · {error:#}", entry.key));
                }
            }
        }
        Ok(report)
    }

    pub fn relocate(&self, bucket: &str, job: Relocation) -> Result<RelocationReport> {
        let destination = FolderPath::parse(&job.destination.to_string())?;
        ensure!(
            destination.bucket == bucket,
            "Choose a destination in the same bucket."
        );
        ensure!(!job.entries.is_empty(), "Choose files or folders first.");
        let mut sources = BTreeMap::new();
        // Build the plan first so changing a prefix never affects enumeration.
        for entry in job.entries {
            validate_key(&entry.key)?;
            match entry.kind {
                Kind::Object => {
                    let target = format!("{}{}", destination.prefix, entry.name());
                    sources.insert(entry.key, target);
                }
                Kind::Prefix => {
                    ensure!(entry.key.ends_with('/'), "Choose a valid source folder.");
                    ensure!(
                        !destination.prefix.starts_with(&entry.key),
                        "Choose a destination outside the source folder."
                    );
                    let mut target = format!("{}{}/", destination.prefix, entry.name());
                    if job.conflict == Conflict::KeepBoth && self.folder_exists(bucket, &target)? {
                        let original = target;
                        let mut candidate = None;
                        for index in 2..=1000 {
                            let name = alternate_key(&original, index);
                            validate_key(&name)?;
                            if !self.folder_exists(bucket, &name)? {
                                candidate = Some(name);
                                break;
                            }
                        }
                        target = candidate.context("Could not find an available folder name.")?;
                    }
                    for item in self.folder_objects(bucket, &entry.key, None)? {
                        let relative = item.key.strip_prefix(&entry.key).context(
                            "The endpoint returned an object outside the source folder.",
                        )?;
                        sources.insert(item.key.clone(), format!("{target}{relative}"));
                    }
                }
                Kind::Bucket => bail!("Choose files or folders inside a bucket."),
            }
        }
        let mut destinations = std::collections::HashSet::new();
        for (source, target) in &sources {
            validate_key(source)?;
            validate_key(target)?;
            ensure!(
                !sources.contains_key(target)
                    || (source == target && !job.moving && job.conflict == Conflict::KeepBoth),
                "The destination overlaps the source selection."
            );
            ensure!(
                destinations.insert(target),
                "Multiple selected objects have the same destination."
            );
        }
        let mut report = RelocationReport::default();
        for (source, target) in sources {
            match self.relocate_file(bucket, &source, &target, job.moving, job.conflict) {
                Ok(true) => report.completed += 1,
                Ok(false) => report.skipped += 1,
                Err(error) => report.errors.push(format!("{source}: {error:#}")),
            }
        }
        Ok(report)
    }
}

fn alternate_key(key: &str, index: usize) -> String {
    let (parent, name) = key
        .rsplit_once('/')
        .map_or(("", key), |(prefix, name)| (&key[..prefix.len() + 1], name));
    if name.is_empty() {
        return format!("{} ({index})/", parent.trim_end_matches('/'));
    }
    let dot = name.rfind('.').filter(|dot| *dot > 0).unwrap_or(name.len());
    format!("{parent}{} ({index}){}", &name[..dot], &name[dot..])
}

fn object_etag(headers: &ureq::http::HeaderMap) -> Option<&str> {
    headers
        .get("etag")?
        .to_str()
        .ok()
        .filter(|etag| etag.starts_with('"') && etag.ends_with('"') && etag.len() > 2)
}

pub(super) fn copied_etag(response: Response<Body>) -> Result<String> {
    #[derive(Deserialize)]
    struct CopyResult {
        #[serde(rename = "ETag")]
        etag: Option<String>,
        #[serde(rename = "Code")]
        error: Option<String>,
    }
    let result: CopyResult = xml(response).context("Could not read the S3 copy result.")?;
    if let Some(error) = result.error {
        bail!("S3 could not copy the file ({error}).");
    }
    result
        .etag
        .filter(|etag| !etag.is_empty())
        .context("S3 did not confirm the copy.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use ureq::middleware::{Middleware, MiddlewareNext};

    #[derive(Clone)]
    struct RenameFixture {
        copy_body: &'static [u8],
        size: u64,
        source_changes: bool,
        heads: Arc<AtomicUsize>,
        deletes: Arc<AtomicUsize>,
        parts: Arc<AtomicUsize>,
        aborts: Arc<AtomicUsize>,
    }

    impl Middleware for RenameFixture {
        fn handle(
            &self,
            request: Request<SendBody<'_>>,
            _: MiddlewareNext<'_>,
        ) -> std::result::Result<Response<Body>, ureq::Error> {
            let response = match (
                request.method().as_str(),
                request.uri().path(),
                request.uri().query(),
            ) {
                ("HEAD", "/fixture/dir/a%20%2B%20%C3%A9.txt", None) => {
                    let old =
                        self.heads.fetch_add(1, Ordering::SeqCst) == 0 || !self.source_changes;
                    Response::builder()
                        .header("content-length", self.size)
                        .header("etag", "\"etag\"")
                        .header("content-type", "text/plain")
                        .header("x-amz-meta-owner", "fixture")
                        .header("x-amz-tagging-count", "1")
                        .header("x-amz-version-id", if old { "old" } else { "new" })
                        .body(Body::builder().data([]))
                }
                ("HEAD", "/fixture/dir/new.txt", None) => Response::builder()
                    .status(404)
                    .body(Body::builder().data([])),
                ("PUT", "/fixture/dir/new.txt", query) => {
                    assert_eq!(
                        request.headers()["x-amz-copy-source"],
                        "/fixture/dir/a%20%2B%20%C3%A9.txt"
                    );
                    assert_eq!(request.headers()["x-amz-copy-source-if-match"], "\"etag\"");
                    if let Some(query) = query {
                        assert!(query.ends_with("&uploadId=copy-id"));
                        let number = query.strip_prefix("partNumber=").unwrap()
                            .split_once('&').unwrap().0.parse::<u64>().unwrap();
                        let part = 128 * 1024 * 1024;
                        assert_eq!(request.headers()["x-amz-copy-source-range"].to_str().unwrap(),
                            format!("bytes={}-{}", (number - 1) * part, (number * part).min(self.size) - 1));
                        self.parts.fetch_add(1, Ordering::SeqCst);
                        Response::builder().body(Body::builder().data(b"<CopyPartResult><ETag>\"part\"</ETag></CopyPartResult>"))
                    } else {
                        assert_eq!(request.headers()["if-none-match"], "*");
                        Response::builder().body(Body::builder().data(self.copy_body))
                    }
                }
                ("GET", "/fixture/dir/a%20%2B%20%C3%A9.txt", Some("tagging=")) => Response::builder()
                    .body(Body::builder().data(b"<Tagging><TagSet><Tag><Key>type</Key><Value>test file</Value></Tag></TagSet></Tagging>")),
                ("POST", "/fixture/dir/new.txt", Some("uploads=")) => {
                    assert_eq!(request.headers()["content-type"], "text/plain");
                    assert_eq!(request.headers()["x-amz-meta-owner"], "fixture");
                    assert_eq!(request.headers()["x-amz-tagging"], "type=test%20file");
                    Response::builder().body(Body::builder().data(b"<InitiateMultipartUploadResult><UploadId>copy-id</UploadId></InitiateMultipartUploadResult>"))
                }
                ("POST", "/fixture/dir/new.txt", Some("uploadId=copy-id")) => {
                    assert_eq!(request.headers()["if-none-match"], "*");
                    assert_eq!(self.parts.load(Ordering::SeqCst) as u64, self.size.div_ceil(128 * 1024 * 1024));
                    Response::builder().body(Body::builder().data(self.copy_body))
                }
                ("DELETE", "/fixture/dir/new.txt", Some("uploadId=copy-id")) => {
                    self.aborts.fetch_add(1, Ordering::SeqCst);
                    Response::builder().status(204).body(Body::builder().data([]))
                }
                ("DELETE", "/fixture/dir/a%20%2B%20%C3%A9.txt", None) => {
                    assert_eq!(request.headers()["if-match"], "\"etag\"");
                    assert_eq!(self.heads.load(Ordering::SeqCst), 2);
                    self.deletes.fetch_add(1, Ordering::SeqCst);
                    Response::builder()
                        .status(204)
                        .body(Body::builder().data([]))
                }
                _ => panic!(
                    "Unexpected storage request: {} {}",
                    request.method(),
                    request.uri()
                ),
            };
            Ok(response.unwrap())
        }
    }

    #[test]
    fn rename_only_deletes_after_a_confirmed_copy_of_the_current_source() -> Result<()> {
        const COPIED: &[u8] = b"<CopyObjectResult><ETag>\"new\"</ETag></CopyObjectResult>";
        const ERROR: &[u8] = b"<Error><Code>InternalError</Code></Error>";
        for (size, copy_body, source_changes, expected_error) in [
            (123, COPIED, false, None),
            (123, ERROR, false, Some("InternalError")),
            (123, COPIED, true, Some("original file changed")),
            (COPY_LIMIT + 1, b"<CompleteMultipartUploadResult><ETag>\"new\"</ETag></CompleteMultipartUploadResult>".as_slice(), false, None),
            (COPY_LIMIT + 1, ERROR, false, Some("InternalError")),
        ] {
            let fixture = RenameFixture {
                copy_body,
                size,
                source_changes,
                heads: Arc::default(),
                deletes: Arc::default(),
                parts: Arc::default(),
                aborts: Arc::default(),
            };
            let mut client = S3::new(
                Connection {
                    id: "edit-test".into(),
                    credential_id: String::new(),
                    name: "Fixture".into(),
                    endpoint: "http://127.0.0.1".into(),
                    region: "us-east-1".into(),
                    bucket: "fixture".into(),
                    access_key: "test-id".into(),
                    path_style: true,
                },
                Credentials {
                    secret: "test-key".into(),
                    token: String::new(),
                },
            )?;
            client.agent = Agent::config_builder()
                .http_status_as_error(false)
                .middleware(fixture.clone())
                .build()
                .new_agent();
            let result = ObjectEdit::rename("dir/a + é.txt", "new.txt")?.apply(&client, "fixture");
            if let Some(expected) = expected_error {
                assert!(result.unwrap_err().to_string().contains(expected));
                assert_eq!(fixture.deletes.load(Ordering::SeqCst), 0);
            } else {
                result?;
                assert_eq!(fixture.deletes.load(Ordering::SeqCst), 1);
            }
            assert_eq!(fixture.aborts.load(Ordering::SeqCst), usize::from(size > COPY_LIMIT && expected_error.is_some()));
        }
        Ok(())
    }
}
