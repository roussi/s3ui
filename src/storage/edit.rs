use super::*;

const COPY_LIMIT: u64 = 5_000_000_000;

/// A validated edit within a single bucket.
pub struct ObjectEdit {
    source: Option<String>,
    destination: String,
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
            source: None,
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
            source: Some(key.to_owned()),
            destination,
        })
    }

    pub fn apply(self, client: &S3, bucket: &str) -> Result<()> {
        let Some(source) = self.source else {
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
            return Ok(());
        };
        client.rename_file(bucket, &source, &self.destination)
    }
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
        let head = self.request("HEAD", Some(bucket), source, &[], &[], None)?;
        let headers = head.headers();
        let etag =
            object_etag(headers).context("S3 did not return an ETag for the original file.")?;
        let size = headers
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .context("S3 did not return the size of the original file.")?;
        // Check for a collision even on compatible providers that ignore conditional copies.
        match self.request("HEAD", Some(bucket), destination, &[], &[], None) {
            Ok(_) => bail!("An object with this name already exists."),
            Err(error)
                if error
                    .downcast_ref::<HttpFailure>()
                    .is_some_and(|e| e.status == 404) => {}
            Err(error) => return Err(error).context("Could not check the new name."),
        }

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
            self.copy_parts(bucket, destination, &copy_source, etag, size, &copy_headers)?;
        } else {
            copy_headers.extend([
                ("if-none-match", "*"),
                ("x-amz-copy-source", &copy_source),
                ("x-amz-copy-source-if-match", etag),
            ]);
            let result =
                self.request("PUT", Some(bucket), destination, &[], &copy_headers, None)?;
            copied_etag(result)?;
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
        Ok(())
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
