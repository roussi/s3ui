#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use super::*;
use sha2::{Digest, Sha256};
use ureq::unversioned::transport::set_handler_cb;

fn fixture() {
    fn mock(
        pattern: &'static str,
        status: u16,
        body: &'static [u8],
        check: impl Fn(&hyper::http::Request<()>) + Send + Sync + 'static,
    ) {
        set_handler_cb(
            pattern,
            status,
            &[
                ("Content-Length", &body.len().to_string()),
                ("Connection", "close"),
            ],
            body,
            check,
        );
    }

    mock("web-test-bucket/?delimiter=", 200,
        br#"<ListBucketResult><EncodingType>url</EncodingType><IsTruncated>false</IsTruncated><Contents><Key>data.csv</Key><Size>25</Size><LastModified>2026-01-02T03:04:05Z</LastModified></Contents></ListBucketResult>"#,
        |req| assert_eq!(req.method(), "GET"));
    mock(
        "web-test-bucket/?encoding-type=url&list-type=2&max-keys=250&prefix=deep%2F",
        200,
        br#"<ListBucketResult><EncodingType>url</EncodingType><IsTruncated>true</IsTruncated><NextContinuationToken>folder-page-two</NextContinuationToken><Contents><Key>deep%2Fsub%2Fnotes.txt</Key><Size>6</Size><LastModified>2026-01-02T03:04:05Z</LastModified></Contents></ListBucketResult>"#,
        |_| {},
    );
    mock(
        "web-test-bucket/?continuation-token=folder-page-two",
        200,
        br#"<ListBucketResult><EncodingType>url</EncodingType><IsTruncated>false</IsTruncated><Contents><Key>deep%2Fempty%2F</Key><Size>0</Size><LastModified>2026-01-02T03:04:05Z</LastModified></Contents></ListBucketResult>"#,
        |_| {},
    );
    mock(
        "/web-test-bucket/deep/sub/notes.txt",
        200,
        b"Notes\n",
        |req| {
            assert_eq!(req.method(), "GET");
        },
    );
    mock(
        "web-test-bucket/?encoding-type=url&list-type=2&max-keys=250&prefix=remove%2F",
        200,
        br#"<ListBucketResult><EncodingType>url</EncodingType><IsTruncated>true</IsTruncated><NextContinuationToken>delete-folder-two</NextContinuationToken><Contents><Key>remove%2F</Key><Size>0</Size><LastModified>2026-01-02T03:04:05Z</LastModified></Contents></ListBucketResult>"#,
        |_| {},
    );
    mock(
        "web-test-bucket/?continuation-token=delete-folder-two",
        200,
        br#"<ListBucketResult><EncodingType>url</EncodingType><IsTruncated>false</IsTruncated><Contents><Key>remove%2Fsub%2Fx</Key><Size>1</Size><LastModified>2026-01-02T03:04:05Z</LastModified></Contents></ListBucketResult>"#,
        |_| {},
    );
    mock(
        "/web-test-bucket/remove/sub/x",
        403,
        b"<Error><Code>AccessDenied</Code></Error>",
        |req| {
            assert_eq!(req.method(), "DELETE");
        },
    );
    mock("/web-test-bucket/remove/", 204, b"", |req| {
        assert_eq!(req.method(), "DELETE");
    });
    mock(
        "web-test-bucket/?encoding-type=url&list-type=2&max-keys=250&prefix=unsafe%2F",
        200,
        br#"<ListBucketResult><EncodingType>url</EncodingType><IsTruncated>false</IsTruncated><Contents><Key>other%2Ffile</Key><Size>1</Size><LastModified>2026-01-02T03:04:05Z</LastModified></Contents></ListBucketResult>"#,
        |_| {},
    );
    mock(
        "prefix=occupied%2F",
        200,
        br#"<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>occupied/file.txt</Key><Size>1</Size><LastModified>2026-01-02T03:04:05Z</LastModified></Contents></ListBucketResult>"#,
        |req| assert_eq!(req.method(), "GET"),
    );
    mock("web-test-bucket/?encoding-type=url&list-type=2", 200,
        br#"<ListBucketResult><EncodingType>url</EncodingType><IsTruncated>true</IsTruncated><NextContinuationToken>page-two</NextContinuationToken><Contents><Key>deep%2Fdata.csv</Key><Size>19</Size><LastModified>2026-01-02T03:04:05Z</LastModified></Contents><Contents><Key>skip.txt</Key><Size>5</Size><LastModified>2026-01-02T03:04:05Z</LastModified></Contents></ListBucketResult>"#,
        |req| assert!(!req.uri().query().unwrap().contains("delimiter")));
    mock(
        "web-test-bucket/data.csv?tagging=",
        200,
        b"<Tagging><TagSet><Tag><Key>environment</Key><Value>test</Value></Tag></TagSet></Tagging>",
        |_| {},
    );
    mock("web-test-bucket/?encoding-type=url&max-keys=100&prefix=data.csv&versions=", 200,
        br#"<ListVersionsResult><EncodingType>url</EncodingType><IsTruncated>false</IsTruncated><Version><Key>data.csv</Key><VersionId>old-1</VersionId><IsLatest>false</IsLatest><LastModified>2026-01-01T10:00:00Z</LastModified><Size>5</Size></Version><DeleteMarker><Key>data.csv</Key><VersionId>deleted-1</VersionId><IsLatest>true</IsLatest><LastModified>2026-01-02T10:00:00Z</LastModified></DeleteMarker><Version><Key>data.csv.bak</Key><VersionId>other</VersionId><IsLatest>true</IsLatest><LastModified>2026-01-01T10:00:00Z</LastModified><Size>6</Size></Version></ListVersionsResult>"#, |_| {});
    mock(
        "web-test-bucket/data.csv?versionId=old-1",
        200,
        b"old!\n",
        |_| {},
    );
    mock(
        "/web-test-bucket/data.csv",
        200,
        b"code;name\n001;Aurora\n",
        |req| {
            assert_eq!(req.method(), "GET");
            assert!(req.headers().contains_key("authorization"));
        },
    );
    mock("/web-test-bucket/notes.txt", 200, b"Notes\n", |req| {
        assert_eq!(req.method(), "GET");
    });
    mock("/web-test-bucket/new%20file.txt", 200, b"", |req| {
        assert_eq!(req.method(), "PUT");
        assert_eq!(req.headers()["content-length"], "10");
        assert_eq!(req.headers()["if-none-match"], "*");
        assert_eq!(
            req.headers()["x-amz-content-sha256"],
            format!("{:x}", Sha256::digest(b"hello, S3!"))
        );
    });
    mock("/web-test-bucket/to-remove.txt", 204, b"", |req| {
        assert_eq!(req.method(), "DELETE")
    });
    set_handler_cb(
        "/web-test-bucket/range.pdf",
        206,
        &[
            ("Content-Range", "bytes 0-3/7"),
            ("Content-Length", "4"),
            ("Connection", "close"),
        ],
        b"%PDF",
        |req| assert_eq!(req.headers()["range"], "bytes=0-3"),
    );
}

async fn send(app: &Arc<App>, method: Method, path: &str, body: impl Into<Bytes>) -> Reply {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1:8080")
        .header("x-s3ui", "1")
        .body(Full::new(body.into()))
        .unwrap();
    handle(app.clone(), request).await
}

async fn payload(reply: Reply) -> serde_json::Value {
    let status = reply.status();
    let data = reply.into_body().collect().await.unwrap().to_bytes();
    assert!(
        status.is_success(),
        "{status} {}",
        String::from_utf8_lossy(&data)
    );
    serde_json::from_slice(&data).unwrap()
}

#[test]
fn web_workflow_persists_connections_and_transfers_objects() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .on_thread_start(fixture)
        .enable_all()
        .build()?;
    let directory = tempfile::tempdir()?;
    runtime.block_on(async {
        let settings = Settings::fixture(Some(directory.path().to_owned()));
        let app = Arc::new(App::new(settings.clone(), None)?);
        let create = json!({
            "name": "Web fixture", "endpoint": "http://127.0.0.1", "region": "us-east-1",
            "bucket": "web-test-bucket", "access_key": "test-key", "secret": "synthetic-secret", "path_style": true
        });
        let tested = payload(send(&app, Method::POST, "/api/connections/test", create.to_string()).await).await;
        assert_eq!(tested["message"], "Connection test passed.");
        assert_eq!(payload(send(&app, Method::GET, "/api/connections", "").await).await, json!([]));
        assert!(!directory.path().join("connections.json").exists());
        let saved = payload(send(&app, Method::POST, "/api/connections", create.to_string()).await).await;
        assert!(saved.get("secret").is_none());
        let id = saved["id"].as_str().unwrap();
        let reloaded = Arc::new(App::new(settings, None)?);
        #[cfg(unix)]
        assert_eq!(std::fs::metadata(directory.path().join("connections.json"))?.permissions().mode() & 0o777, 0o600);
        let target = format!("?id={id}&bucket=web-test-bucket");
        let listing = payload(send(&reloaded, Method::GET, &format!("/api/list{target}"), "").await).await;
        assert_eq!(listing["entries"][0]["key"], "data.csv");

        let grid = payload(send(&reloaded, Method::GET, &format!("/api/contents{target}&key=data.csv"), "").await).await;
        assert_eq!(grid["sheets"][0]["headers"][0], "code");
        assert_eq!(grid["sheets"][0]["rows"][0][0], "001");

        let download = send(&reloaded, Method::GET, &format!("/api/download{target}&key=data.csv"), "").await;
        assert_eq!(download.status(), StatusCode::OK);
        assert!(download.headers()[header::CONTENT_DISPOSITION].to_str()?.starts_with("attachment"));
        assert_eq!(download.into_body().collect().await?.to_bytes(), b"code;name\n001;Aurora\n".as_slice());

        let selection = json!({"id": id, "bucket": "web-test-bucket", "keys": ["data.csv", "notes.txt"]});
        let prepared = payload(send(&reloaded, Method::POST, "/api/download-selection", selection.to_string()).await).await;
        let ticket = prepared["ticket"].as_str().unwrap();
        let progress_path = format!("/api/download-progress?ticket={ticket}");
        let progress = payload(send(&reloaded, Method::GET, &progress_path, "").await).await;
        assert_eq!(progress["status"], "pending");
        let request = Request::builder()
            .uri(format!("/api/download-selection?ticket={ticket}"))
            .header(header::HOST, "127.0.0.1:8080")
            .body(Full::new(Bytes::new()))?;
        let archive = handle(reloaded.clone(), request).await;
        assert_eq!(archive.status(), StatusCode::OK);
        assert_eq!(archive.headers()[header::CONTENT_TYPE], "application/zip");
        let archive = async_zip::base::read::mem::ZipFileReader::new(
            archive.into_body().collect().await?.to_bytes().to_vec(),
        ).await?;
        assert_eq!(archive.file().entries().len(), 2);
        let files = [("data.csv", b"code;name\n001;Aurora\n".as_slice()), ("notes.txt", b"Notes\n".as_slice())];
        for (index, (name, contents)) in files.into_iter().enumerate() {
            assert_eq!(archive.file().entries()[index].filename().as_str()?, name);
            let mut reader = archive.reader_with_entry(index).await?;
            let mut bytes = Vec::new();
            reader.read_to_end_checked(&mut bytes).await?;
            assert_eq!(bytes, contents);
        }
        let progress = payload(send(&reloaded, Method::GET, &progress_path, "").await).await;
        assert_eq!(progress["status"], "done");
        assert_eq!(progress["bytes"], files.iter().map(|(_, contents)| contents.len()).sum::<usize>());
        let reused = send(&reloaded, Method::GET, &format!("/api/download-selection?ticket={ticket}"), "").await;
        assert_eq!(reused.status(), StatusCode::CONFLICT);

        let folder = json!({"id": id, "bucket": "web-test-bucket", "folder": "deep/"});
        let prepared = payload(send(&reloaded, Method::POST, "/api/download-selection", folder.to_string()).await).await;
        let ticket = prepared["ticket"].as_str().unwrap();
        let reply = send(&reloaded, Method::GET, &format!("/api/download-selection?ticket={ticket}"), "").await;
        assert_eq!(reply.status(), StatusCode::OK);
        let archive = async_zip::base::read::mem::ZipFileReader::new(reply.into_body().collect().await?.to_bytes().to_vec()).await?;
        let names = archive.file().entries().iter().map(|entry| entry.filename().as_str()).collect::<Result<Vec<_>, _>>()?;
        assert_eq!(names, ["deep/", "deep/sub/notes.txt", "deep/empty/"]);
        let mut reader = archive.reader_with_entry(1).await?;
        let mut data = Vec::new();
        reader.read_to_end_checked(&mut data).await?;
        assert_eq!(data, b"Notes\n");

        let link = payload(send(&reloaded, Method::POST, &format!("/api/download-link{target}&key=deep%2Fsub%2Fnotes.txt"), "900").await).await;
        let signed = url::Url::parse(link["url"].as_str().unwrap())?;
        assert_eq!(signed.path(), "/web-test-bucket/deep/sub/notes.txt");
        let params = signed.query_pairs().collect::<std::collections::HashMap<_, _>>();
        assert_eq!(params["X-Amz-Expires"], "900");
        assert_eq!(params["X-Amz-Signature"].len(), 64);
        assert!(link["expires"].as_str().is_some());
        assert!(!signed.as_str().contains("synthetic-secret"));

        let upload = payload(send(&reloaded, Method::PUT, &format!("/api/upload{target}&key=new+file.txt"), "hello, S3!").await).await;
        assert_eq!(upload["size"], 10);

        let conflict = send(&reloaded, Method::POST, &format!("/api/rename-folder{target}&key=source%2F"), r#"{"name":"occupied"}"#).await;
        assert_eq!(conflict.status(), StatusCode::BAD_GATEWAY);
        let conflict = conflict.into_body().collect().await?.to_bytes();
        assert!(String::from_utf8_lossy(&conflict).contains("A folder with this name already exists."));
        let report = payload(send(&reloaded, Method::POST, &format!("/api/delete-folder{target}&key=remove%2F"), "").await).await;
        assert_eq!(report["deleted"], 1);
        assert_eq!(report["failed"], 1);
        assert!(report["first_error"].as_str().unwrap().contains("remove/sub/x"));
        for key in ["%2F", "unsafe%2F"] {
            let response = send(&reloaded, Method::POST, &format!("/api/delete-folder{target}&key={key}"), "").await;
            assert!(!response.status().is_success());
        }
        let delete = payload(send(&reloaded, Method::POST, &format!("/api/delete{target}"), r#"["to-remove.txt"]"#).await).await;
        assert_eq!(delete["deleted"][0], "to-remove.txt");

        let preview = Request::builder().uri(format!("/api/preview{target}&key=range.pdf"))
            .header(header::HOST, "localhost").header(header::RANGE, "bytes=0-3")
            .body(Full::new(Bytes::new()))?;
        let reply = handle(reloaded.clone(), preview).await;
        assert_eq!(reply.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(reply.headers()[header::CONTENT_RANGE], "bytes 0-3/7");
        assert_eq!(reply.headers()[header::CONTENT_TYPE], "application/pdf");
        assert_eq!(reply.into_body().collect().await?.to_bytes(), b"%PDF".as_slice());

        let matches = payload(send(&reloaded, Method::GET, &format!("/api/search{target}&term=DATA"), "").await).await;
        assert_eq!(matches["entries"].as_array().unwrap().len(), 1);
        assert_eq!(matches["entries"][0]["key"], "deep/data.csv");
        assert_eq!(matches["next"], "page-two");
        let tags = payload(send(&reloaded, Method::GET, &format!("/api/tags{target}&key=data.csv"), "").await).await;
        assert_eq!(tags["environment"], "test");
        let versions = payload(send(&reloaded, Method::GET, &format!("/api/versions{target}&key=data.csv"), "").await).await;
        assert_eq!(versions["items"].as_array().unwrap().len(), 2);
        assert_eq!(versions["items"][0]["Deleted"], true);
        assert_eq!(versions["items"][1]["VersionId"], "old-1");
        let previous = send(&reloaded, Method::GET, &format!("/api/download{target}&key=data.csv&version=old-1"), "").await;
        assert_eq!(previous.into_body().collect().await?.to_bytes(), b"old!\n".as_slice());

        let pending = payload(send(&reloaded, Method::POST, "/api/download-selection", selection.to_string()).await).await;
        let pending = pending["ticket"].as_str().unwrap();
        let reply = send(&reloaded, Method::POST, &format!("/api/cancel-transfer?ticket={pending}"), "").await;
        assert_eq!(reply.status(), StatusCode::NO_CONTENT);
        let reply = send(&reloaded, Method::GET, &format!("/api/download-selection?ticket={pending}"), "").await;
        assert_eq!(reply.status(), StatusCode::CONFLICT);

        let wrong_bucket = send(&reloaded, Method::GET, &format!("/api/list?id={id}&bucket=other-bucket"), "").await;
        assert_eq!(wrong_bucket.status(), StatusCode::FORBIDDEN);
        Ok(())
    })
}

#[tokio::test]
async fn environment_profile_is_usable_but_cannot_be_edited_or_saved() -> Result<()> {
    use s3ui::storage::{Credentials, ENVIRONMENT_CONNECTION_ID};

    let environment = Profile::from_credentials(
        Connection {
            id: ENVIRONMENT_CONNECTION_ID.into(),
            credential_id: String::new(),
            name: "Managed S3".into(),
            endpoint: "http://127.0.0.1".into(),
            region: "us-east-1".into(),
            bucket: "web-test-bucket".into(),
            access_key: "managed-key".into(),
            path_style: true,
        },
        Credentials {
            secret: "managed-secret".into(),
            token: "managed-token".into(),
        },
    )?;
    let directory = tempfile::tempdir()?;
    let settings = Settings::fixture(Some(directory.path().to_owned()));
    let app = Arc::new(App::new(settings.clone(), Some(environment))?);
    let profiles = payload(send(&app, Method::GET, "/api/connections", "").await).await;
    assert_eq!(profiles[0]["id"], ENVIRONMENT_CONNECTION_ID);
    assert_eq!(profiles[0]["managed"], true);
    assert!(profiles[0].get("access_key").is_none());
    assert!(
        app.profile_for_bucket(ENVIRONMENT_CONNECTION_ID, Some("web-test-bucket"))
            .is_ok()
    );
    let url = format!("/api/connection?id={ENVIRONMENT_CONNECTION_ID}");
    for method in [Method::GET, Method::DELETE] {
        assert_eq!(
            send(&app, method, &url, "").await.status(),
            StatusCode::NOT_FOUND
        );
    }

    let mut draft = json!({
        "name": "Saved S3", "endpoint": "http://127.0.0.1", "region": "us-east-1",
        "access_key": "user-key", "secret": "user-secret"
    });
    draft["id"] = json!(ENVIRONMENT_CONNECTION_ID);
    for route in ["/api/connections", "/api/connections/test"] {
        assert_eq!(
            send(&app, Method::POST, route, draft.to_string())
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    draft.as_object_mut().unwrap().remove("id");
    payload(send(&app, Method::POST, "/api/connections", draft.to_string()).await).await;
    let persisted = std::fs::read_to_string(directory.path().join("connections.json"))?;
    assert!(!persisted.contains(ENVIRONMENT_CONNECTION_ID));
    assert!(!persisted.contains("managed-secret"));
    assert!(!persisted.contains("managed-token"));
    let reloaded = Arc::new(App::new(settings, None)?);
    let profiles = payload(send(&reloaded, Method::GET, "/api/connections", "").await).await;
    assert_eq!(profiles.as_array().unwrap().len(), 1);
    assert_eq!(profiles[0]["name"], "Saved S3");
    Ok(())
}

#[tokio::test]
async fn web_rejects_unconfigured_hosts_and_cross_site_api_calls() -> Result<()> {
    let app = Arc::new(App::new(Settings::fixture(None), None)?);
    for (host, site) in [
        ("unconfigured.example", "same-origin"),
        ("localhost", "cross-site"),
    ] {
        let request = Request::builder()
            .uri("/api/connections")
            .header(header::HOST, host)
            .header("x-s3ui", "1")
            .header("sec-fetch-site", site)
            .body(Full::new(Bytes::new()))?;
        assert_eq!(
            handle(app.clone(), request).await.status(),
            StatusCode::FORBIDDEN
        );
    }
    let missing_header = Request::builder()
        .uri("/api/connections")
        .header(header::HOST, "localhost")
        .body(Full::new(Bytes::new()))?;
    assert_eq!(
        handle(app, missing_header).await.status(),
        StatusCode::FORBIDDEN
    );
    Ok(())
}

#[tokio::test]
async fn live_reload_version_is_only_exposed_in_dev_mode() -> Result<()> {
    let mut app = App::new(Settings::fixture(None), None)?;
    let version = "fixture-build-version";
    app.live_reload = Some(version.into());
    let app = Arc::new(app);
    let page = send(&app, Method::GET, "/", "").await;
    let body = page.into_body().collect().await?.to_bytes();
    assert!(
        std::str::from_utf8(&body)?
            .contains(r#"name="s3ui-live-reload" content="fixture-build-version""#)
    );
    let reply = send(&app, Method::GET, "/__dev/version", "").await;
    assert_eq!(reply.into_body().collect().await?.to_bytes(), version);

    let mut app = App::new(Settings::fixture(None), None)?;
    app.live_reload = None;
    let reply = send(&Arc::new(app), Method::GET, "/__dev/version", "").await;
    assert_eq!(reply.status(), StatusCode::NOT_FOUND);
    Ok(())
}
