use std::{
    fs::OpenOptions,
    io::{BufWriter, Cursor, SeekFrom},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
};

use super::*;

pub(super) const PARALLEL_THRESHOLD: u64 = 64 * 1024 * 1024;
const PART_SIZE: u64 = 16 * 1024 * 1024;
const PART_WORKERS: usize = 3;

pub(super) struct MultipartCopy<'a> {
    pub source: &'a str,
    pub etag: &'a str,
    pub size: u64,
    pub headers: &'a [(&'a str, &'a str)],
    pub protect_destination: bool,
}

impl S3 {
    pub(super) fn download_ranges(
        &self,
        bucket: &str,
        key: &str,
        destination: &Path,
        callback: impl FnMut(TransferUpdate) + Send,
        cancellation: Option<&Cancellation>,
    ) -> Result<Option<u64>> {
        // A single GET stays the fallback for endpoints lacking a usable range capability.
        let head = match retry_part(|| self.request("HEAD", Some(bucket), key, &[], &[], None)) {
            Ok(head) => head,
            Err(error) if status_is(&error, &[400, 403, 405, 501]) => return Ok(None),
            Err(error) => return Err(error),
        };
        let headers = head.headers();
        let size = headers
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());
        let Some(size) = size.filter(|size| *size >= PARALLEL_THRESHOLD) else {
            return Ok(None);
        };
        let etag = headers.get("etag").and_then(|value| value.to_str().ok());
        let Some(etag) = etag.filter(|etag| etag.starts_with('"') && etag.ends_with('"')) else {
            return Ok(None);
        };
        if !headers
            .get("accept-ranges")
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"bytes"))
        {
            return Ok(None);
        }

        OpenOptions::new()
            .write(true)
            .open(destination)?
            .set_len(size)?;
        let count = size.div_ceil(PART_SIZE) as usize;
        let progress = PartProgress::new(size, count, callback);
        let result = run_parts(count, |index| {
            let part = Part::new(index, size);
            let range = format!("bytes={}-{}", part.offset, part.end());
            let expected = format!("bytes {}-{}/{size}", part.offset, part.end());
            retry_part(|| {
                check_cancel(cancellation)?;
                let response = self.request(
                    "GET",
                    Some(bucket),
                    key,
                    &[],
                    &[("range", &range), ("if-match", etag)],
                    None,
                )?;
                if response.status().as_u16() == 200 {
                    return Err(RangesUnsupported.into());
                }
                ensure!(
                    response.status().as_u16() == 206,
                    "S3 did not return partial object data."
                );
                ensure!(
                    response
                        .headers()
                        .get("content-range")
                        .is_some_and(|range| range.as_bytes() == expected.as_bytes()),
                    "S3 returned an unexpected byte range."
                );
                let received_etag = response
                    .headers()
                    .get("etag")
                    .and_then(|value| value.to_str().ok());
                if received_etag.is_none() {
                    return Err(RangesUnsupported.into());
                }
                ensure!(
                    received_etag == Some(etag),
                    "The S3 object changed during download."
                );

                let mut file = OpenOptions::new().write(true).open(destination)?;
                file.seek(SeekFrom::Start(part.offset))?;
                let mut output = BufWriter::with_capacity(128 * 1024, file);
                let mut body = response.into_body().into_reader();
                let mut reader = ProgressReader::new((&mut body).take(part.length), |bytes| {
                    progress.update(index, bytes)
                })
                .cancellable(cancellation);
                let received = io::copy(&mut reader, &mut output)?;
                if received != part.length {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "S3 returned a shorter byte range.",
                    )
                    .into());
                }
                ensure!(
                    body.read(&mut [0])? == 0,
                    "S3 returned extra bytes for a range."
                );
                output.flush()?;
                Ok(())
            })
        });
        match result {
            Ok(_) => Ok(Some(size)),
            Err(error) if error.is::<RangesUnsupported>() || status_is(&error, &[405, 501]) => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn upload_parts(
        &self,
        bucket: &str,
        key: &str,
        source: &mut File,
        size: u64,
        callback: impl FnMut(TransferUpdate) + Send,
        cancellation: Option<&Cancellation>,
    ) -> Result<Option<u64>> {
        let initial_modified = source.metadata()?.modified().ok();
        let source = Mutex::new(source);
        let mime = mime_guess::from_path(key).first_or_octet_stream();
        let initiated = match self.request(
            "POST",
            Some(bucket),
            key,
            &[("uploads", "")],
            &[("content-type", mime.essence_str())],
            None,
        ) {
            Ok(response) => response,
            Err(error) if status_is(&error, &[400, 403, 405, 501]) => return Ok(None),
            Err(error) => return Err(error),
        };
        let upload: InitiatedUpload = xml(initiated)?;
        ensure!(
            !upload.upload_id.is_empty(),
            "S3 returned an empty multipart upload ID."
        );
        let upload_id = upload.upload_id.as_str();
        let count = size.div_ceil(PART_SIZE) as usize;
        let progress = PartProgress::new(size, count, callback);

        let result = (|| {
            let parts = run_parts(count, |index| {
                check_cancel(cancellation)?;
                let part = Part::new(index, size);
                let number = index + 1;
                let number_text = number.to_string();
                let mut bytes = vec![0; part.length as usize];
                {
                    let mut source = source.lock().unwrap();
                    source.seek(SeekFrom::Start(part.offset))?;
                    source
                        .read_exact(&mut bytes)
                        .context("The upload source changed or could not be read.")?;
                }
                let hash = format!("{:x}", Sha256::digest(&bytes));
                let tag = retry_part(|| {
                    check_cancel(cancellation)?;
                    let mut stream =
                        ProgressReader::new(bytes.as_slice(), |sent| progress.update(index, sent))
                            .cancellable(cancellation);
                    let response = self.request(
                        "PUT",
                        Some(bucket),
                        key,
                        &[("partNumber", &number_text), ("uploadId", upload_id)],
                        &[],
                        Some(SignedBody {
                            hash: &hash,
                            body: SendBody::from_reader(&mut stream),
                            length: part.length,
                            content_type: "application/octet-stream",
                        }),
                    )?;
                    let tag = response
                        .headers()
                        .get("etag")
                        .and_then(|value| value.to_str().ok())
                        .context("S3 did not return an ETag for an uploaded part.")?;
                    Ok(tag.to_owned())
                })?;
                Ok(CompletedPart {
                    etag: tag,
                    part_number: number,
                })
            })?;

            let metadata = source.lock().unwrap().metadata()?;
            ensure!(
                metadata.len() == size && metadata.modified().ok() == initial_modified,
                "The local file changed during the multipart upload."
            );
            check_cancel(cancellation)?;
            self.complete_parts(bucket, key, upload_id, parts, true)?;
            Ok(size)
        })();

        self.abort_parts_on_failure(bucket, key, upload_id, result)
            .map(Some)
    }

    pub(super) fn copy_parts(
        &self,
        bucket: &str,
        key: &str,
        copy: MultipartCopy<'_>,
    ) -> Result<()> {
        let MultipartCopy {
            source,
            etag,
            size,
            headers,
            protect_destination,
        } = copy;
        let response =
            self.request("POST", Some(bucket), key, &[("uploads", "")], headers, None)?;
        let upload: InitiatedUpload = xml(response)?;
        ensure!(
            !upload.upload_id.is_empty(),
            "S3 returned an empty multipart upload ID."
        );
        let upload_id = upload.upload_id.as_str();
        let part_size = size.div_ceil(10_000).max(128 * 1024 * 1024);
        let count = size.div_ceil(part_size) as usize;
        let result = run_parts(count, |index| {
            let first = index as u64 * part_size;
            let last = (first + part_size).min(size) - 1;
            let range = format!("bytes={first}-{last}");
            let number = index + 1;
            let number_text = number.to_string();
            let tag = retry_part(|| {
                let part = self.request(
                    "PUT",
                    Some(bucket),
                    key,
                    &[("partNumber", &number_text), ("uploadId", upload_id)],
                    &[
                        ("x-amz-copy-source", source),
                        ("x-amz-copy-source-if-match", etag),
                        ("x-amz-copy-source-range", &range),
                    ],
                    None,
                )?;
                edit::copied_etag(part)
            })?;
            Ok(CompletedPart {
                etag: tag,
                part_number: number,
            })
        })
        .and_then(|parts| self.complete_parts(bucket, key, upload_id, parts, protect_destination));
        self.abort_parts_on_failure(bucket, key, upload_id, result)
    }

    fn complete_parts(
        &self,
        bucket: &str,
        key: &str,
        upload_id: &str,
        parts: Vec<CompletedPart>,
        protect_destination: bool,
    ) -> Result<()> {
        let body = quick_xml::se::to_string(&CompleteRequest { parts })?.into_bytes();
        let hash = format!("{:x}", Sha256::digest(&body));
        let mut reader = Cursor::new(&body);
        let headers = [("if-none-match", "*")];
        let complete = self.request(
            "POST",
            Some(bucket),
            key,
            &[("uploadId", upload_id)],
            if protect_destination { &headers } else { &[] },
            Some(SignedBody {
                hash: &hash,
                length: body.len() as u64,
                body: SendBody::from_reader(&mut reader),
                content_type: "application/xml",
            }),
        )?;
        let result: CompleteResult = xml(complete)?;
        if let Some(code) = result.code {
            bail!("S3 could not complete the multipart upload ({code}).");
        }
        ensure!(
            result.etag.is_some_and(|etag| !etag.is_empty()),
            "S3 did not confirm multipart completion."
        );
        Ok(())
    }

    fn abort_parts_on_failure<T>(
        &self,
        bucket: &str,
        key: &str,
        upload_id: &str,
        result: Result<T>,
    ) -> Result<T> {
        if result.is_err() {
            let abort = self.request(
                "DELETE",
                Some(bucket),
                key,
                &[("uploadId", upload_id)],
                &[],
                None,
            );
            if let Err(abort) = abort
                && !status_is(&abort, &[404])
            {
                return result.context(format!(
                    "Could not abort the incomplete multipart upload ({abort})."
                ));
            }
        }
        result
    }
}

struct Part {
    offset: u64,
    length: u64,
}

impl Part {
    fn new(index: usize, total: u64) -> Self {
        let offset = index as u64 * PART_SIZE;
        Self {
            offset,
            length: PART_SIZE.min(total - offset),
        }
    }

    fn end(&self) -> u64 {
        self.offset + self.length - 1
    }
}

fn run_parts<T: Send>(count: usize, run: impl Fn(usize) -> Result<T> + Sync) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let workers: Vec<_> = (0..PART_WORKERS.min(count))
            .map(|_| {
                scope.spawn(|| {
                    let mut completed = Vec::new();
                    while !stopped.load(Ordering::Relaxed) {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= count {
                            break;
                        }
                        match run(index) {
                            Ok(part) => completed.push((index, part)),
                            Err(error) => {
                                stopped.store(true, Ordering::Relaxed);
                                return Err(error);
                            }
                        }
                    }
                    Ok(completed)
                })
            })
            .collect();

        let mut completed = Vec::with_capacity(count);
        let mut failure = None;
        for worker in workers {
            match worker.join() {
                Ok(Ok(parts)) => completed.extend(parts),
                Ok(Err(error)) => {
                    failure.get_or_insert(error);
                }
                Err(_) => {
                    failure.get_or_insert_with(|| {
                        anyhow::anyhow!("A transfer part stopped unexpectedly.")
                    });
                }
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        completed.sort_unstable_by_key(|(index, _)| *index);
        Ok(completed.into_iter().map(|(_, part)| part).collect())
    })
}

struct PartProgress<F> {
    total: u64,
    state: Mutex<(Vec<u64>, u64, F)>,
}

impl<F: FnMut(TransferUpdate)> PartProgress<F> {
    fn new(total: u64, count: usize, mut report: F) -> Self {
        report(TransferUpdate::Streaming {
            bytes: 0,
            total: Some(total),
        });
        Self {
            total,
            state: Mutex::new((vec![0; count], 0, report)),
        }
    }

    fn update(&self, index: usize, bytes: u64) {
        let mut state = self.state.lock().unwrap();
        let (parts, total_bytes, report) = &mut *state;
        if bytes > parts[index] {
            *total_bytes += bytes - parts[index];
            parts[index] = bytes;
            report(TransferUpdate::Streaming {
                bytes: *total_bytes,
                total: Some(self.total),
            });
        }
    }
}

fn retry_part<T>(mut request: impl FnMut() -> Result<T>) -> Result<T> {
    for delay in [150, 450] {
        match request() {
            Err(error) if transient(&error) => thread::sleep(Duration::from_millis(delay)),
            result => return result,
        }
    }
    request()
}

fn transient(error: &anyhow::Error) -> bool {
    if status_is(error, &[408, 429, 500, 502, 503, 504]) {
        return true;
    }
    let retry_io = |kind| {
        matches!(
            kind,
            io::ErrorKind::TimedOut
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::UnexpectedEof
        )
    };
    if let Some(error) = error.downcast_ref::<ureq::Error>() {
        return match error {
            ureq::Error::Timeout(_) => true,
            ureq::Error::Io(error) => retry_io(error.kind()),
            _ => false,
        };
    }
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| retry_io(error.kind()))
}

fn status_is(error: &anyhow::Error, statuses: &[u16]) -> bool {
    error
        .downcast_ref::<HttpFailure>()
        .is_some_and(|error| statuses.contains(&error.status))
}

#[derive(Debug)]
struct RangesUnsupported;

impl std::fmt::Display for RangesUnsupported {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("The endpoint did not return a verifiable byte range.")
    }
}

impl std::error::Error for RangesUnsupported {}

#[derive(Deserialize)]
struct InitiatedUpload {
    #[serde(rename = "UploadId")]
    upload_id: String,
}

#[derive(Serialize)]
#[serde(rename = "CompleteMultipartUpload")]
struct CompleteRequest {
    #[serde(rename = "Part")]
    parts: Vec<CompletedPart>,
}

#[derive(Serialize)]
struct CompletedPart {
    #[serde(rename = "ETag")]
    etag: String,
    #[serde(rename = "PartNumber")]
    part_number: usize,
}

#[derive(Deserialize)]
struct CompleteResult {
    #[serde(rename = "ETag")]
    etag: Option<String>,
    #[serde(rename = "Code")]
    code: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Instant};

    use ureq::middleware::{Middleware, MiddlewareNext};

    const FIXTURE_SIZE: u64 = PART_SIZE * 6;

    use super::*;

    fn client(mock: impl Middleware) -> Result<S3> {
        let mut client = S3::new(
            Connection {
                id: "parallel-test".into(),
                credential_id: String::new(),
                name: "Fixture".into(),
                endpoint: "http://127.0.0.1".into(),
                region: "us-east-1".into(),
                bucket: "storage-test".into(),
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
            .middleware(mock)
            .build()
            .new_agent();
        Ok(client)
    }

    #[derive(Default)]
    struct ConcurrentReads {
        active: AtomicUsize,
        peak: AtomicUsize,
    }

    struct FixtureDownload {
        requests: Arc<ConcurrentReads>,
        ignore_range: bool,
    }

    // Adds a controlled delay to each 16 MiB delivered on one connection.
    struct FixtureReader {
        offset: u64,
        remaining: u64,
    }

    impl Read for FixtureReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.remaining == 0 || buf.is_empty() {
                return Ok(0);
            }
            if self.offset.is_multiple_of(PART_SIZE) {
                thread::sleep(Duration::from_millis(105));
            }
            let count = self
                .remaining
                .min(PART_SIZE - self.offset % PART_SIZE)
                .min(buf.len() as u64);
            buf[..count as usize].fill((self.offset / PART_SIZE) as u8);
            self.offset += count;
            self.remaining -= count;
            Ok(count as usize)
        }
    }

    impl Middleware for FixtureDownload {
        fn handle(
            &self,
            request: Request<SendBody<'_>>,
            _: MiddlewareNext<'_>,
        ) -> std::result::Result<Response<Body>, ureq::Error> {
            let response = Response::builder()
                .header("etag", "\"fixture\"")
                .header("accept-ranges", "bytes");
            let size = FIXTURE_SIZE;
            if request.method() == "HEAD" {
                return Ok(response
                    .header("content-length", size)
                    .body(Body::builder().data([]))
                    .unwrap());
            }
            if let Some(range) = request
                .headers()
                .get("range")
                .filter(|_| !self.ignore_range)
            {
                assert_eq!(request.headers()["if-match"], "\"fixture\"");
                assert!(
                    request.headers()["authorization"]
                        .to_str()
                        .unwrap()
                        .contains("if-match;range")
                );
                let bounds = range.to_str().unwrap().strip_prefix("bytes=").unwrap();
                let (start, end) = bounds.split_once('-').unwrap();
                let start: u64 = start.parse().unwrap();
                let end: u64 = end.parse().unwrap();
                let active = self.requests.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.requests.peak.fetch_max(active, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(45));
                self.requests.active.fetch_sub(1, Ordering::SeqCst);
                return Ok(response
                    .status(206)
                    .header("content-range", format!("bytes {start}-{end}/{size}"))
                    .body(Body::builder().reader(FixtureReader {
                        offset: start,
                        remaining: end - start + 1,
                    }))
                    .unwrap());
            }
            Ok(response
                .body(Body::builder().reader(FixtureReader {
                    offset: 0,
                    remaining: size,
                }))
                .unwrap())
        }
    }

    #[test]
    fn bounded_ranges_reassemble_the_same_bytes_as_a_single_get() -> Result<()> {
        let requests = Arc::new(ConcurrentReads::default());
        let client = client(FixtureDownload {
            requests: requests.clone(),
            ignore_range: false,
        })?;
        let directory = tempfile::tempdir()?;
        let single = directory.path().join("single");
        let parallel = directory.path().join("parallel");
        let start = Instant::now();
        client.download("storage-test", "file", &single, false, None, |_| {})?;
        let single_elapsed = start.elapsed();
        let start = Instant::now();
        let mut latest = 0;
        client.download(
            "storage-test",
            "file",
            &parallel,
            false,
            Some(FIXTURE_SIZE),
            |update| {
                if let TransferUpdate::Streaming { bytes, .. } = update {
                    assert!(bytes >= latest);
                    latest = bytes;
                }
            },
        )?;
        let parallel_elapsed = start.elapsed();
        assert_eq!(latest, FIXTURE_SIZE);
        assert_eq!(requests.peak.load(Ordering::SeqCst), PART_WORKERS);
        let digest = |path: &Path| -> Result<_> {
            let mut checksum = Sha256::new();
            io::copy(
                &mut io::BufReader::with_capacity(128 * 1024, File::open(path)?),
                &mut checksum,
            )?;
            Ok(checksum.finalize())
        };
        assert_eq!(digest(&single)?, digest(&parallel)?);
        eprintln!(
            "96 MiB throttled mock: single GET {single_elapsed:?}, parallel ranges {parallel_elapsed:?}"
        );
        Ok(())
    }

    #[test]
    fn falls_back_when_range_is_ignored() -> Result<()> {
        let client = client(FixtureDownload {
            requests: Arc::default(),
            ignore_range: true,
        })?;
        let directory = tempfile::tempdir()?;
        let destination = directory.path().join("file");
        assert_eq!(
            client.download(
                "storage-test",
                "file",
                &destination,
                false,
                Some(FIXTURE_SIZE),
                |_| {}
            )?,
            FIXTURE_SIZE,
        );
        assert_eq!(fs::metadata(destination)?.len(), FIXTURE_SIZE);
        Ok(())
    }

    struct FixtureUpload {
        attempts: AtomicUsize,
        aborted: Arc<AtomicBool>,
    }

    impl Middleware for FixtureUpload {
        fn handle(
            &self,
            request: Request<SendBody<'_>>,
            _: MiddlewareNext<'_>,
        ) -> std::result::Result<Response<Body>, ureq::Error> {
            let query = request.uri().query().unwrap_or("");
            let response = Response::builder();
            let body = if query == "uploads=" {
                assert_eq!(request.method(), "POST");
                assert!(!request.headers().contains_key("if-none-match"));
                "<InitiateMultipartUploadResult><UploadId>id+/=</UploadId></InitiateMultipartUploadResult>"
            } else if query.starts_with("partNumber=") {
                assert_eq!(request.method(), "PUT");
                assert!(query.ends_with("&uploadId=id%2B%2F%3D"));
                assert!(!request.headers().contains_key("if-none-match"));
                if query.starts_with("partNumber=2&")
                    && self.attempts.fetch_add(1, Ordering::SeqCst) == 0
                {
                    return Ok(response.status(503).body(Body::builder().data([])).unwrap());
                }
                let length: u64 = request.headers()["content-length"]
                    .to_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                let tag = if query.starts_with("partNumber=1&") {
                    "\"first\""
                } else {
                    "\"second\""
                };
                assert_eq!(
                    io::copy(&mut request.into_body().into_reader(), &mut io::sink())?,
                    length
                );
                return Ok(response
                    .header("etag", tag)
                    .body(Body::builder().data([]))
                    .unwrap());
            } else if request.method() == "POST" {
                assert_eq!(request.headers()["if-none-match"], "*");
                assert_eq!(query, "uploadId=id%2B%2F%3D");
                let mut body = String::new();
                request
                    .into_body()
                    .into_reader()
                    .read_to_string(&mut body)?;
                assert!(body.starts_with("<CompleteMultipartUpload>"));
                let first = body.find("<PartNumber>1</PartNumber>").unwrap();
                let second = body.find("<PartNumber>2</PartNumber>").unwrap();
                assert!(first < second);
                assert!(body.contains("first") && body.contains("second"));
                // S3 may return an embedded error with HTTP 200 on CompleteMultipartUpload.
                "<Error><Code>InternalError</Code></Error>"
            } else {
                assert_eq!(request.method(), "DELETE");
                assert_eq!(query, "uploadId=id%2B%2F%3D");
                self.aborted.store(true, Ordering::SeqCst);
                ""
            };
            Ok(response.body(Body::builder().data(body)).unwrap())
        }
    }

    #[test]
    fn multipart_retries_a_part_and_aborts_on_embedded_completion_error() -> Result<()> {
        let aborted = Arc::new(AtomicBool::new(false));
        let client = client(FixtureUpload {
            attempts: AtomicUsize::new(0),
            aborted: aborted.clone(),
        })?;
        let mut file = tempfile::tempfile()?;
        file.set_len(PART_SIZE + 1)?;
        let error = client
            .upload_parts(
                "storage-test",
                "file",
                &mut file,
                PART_SIZE + 1,
                |_| {},
                None,
            )
            .unwrap_err();
        assert!(error.to_string().contains("InternalError"), "{error:#}");
        assert!(aborted.load(Ordering::SeqCst));
        Ok(())
    }
}
