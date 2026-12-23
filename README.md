# S3UI

Browse Amazon S3 and S3-compatible storage on macOS or in your browser. Preview files, transfer entire folders, and share time-limited download links.

[![S3UI Web in dark mode with three files selected for batch download and the object details panel open](docs/screenshots/web-dark.png)](docs/screenshots/web-dark.png)

*Web · Select files in list view for a batch download, inspect an object, or copy a temporary link.*

[![S3UI for macOS in light mode with pinned folders and a grid of studio assets](docs/screenshots/macos-light.png)](docs/screenshots/macos-light.png)

*macOS · Browse in grid view, jump to pinned folders, and open file previews.*

The native app uses Rust, GPUI, and [GPUI Component](https://gpui-kit.com/component/). The web edition runs as a standalone Rust server or in Docker. Both editions share the same S3 client.

[Quick start](#quick-start) · [Connect to S3](#connect-to-s3) · [Usage guide](#usage-guide) · [Configuration](#configuration-reference) · [Development](#development) · [Troubleshooting](#troubleshooting)

## Quick start

### Run the Docker Hub image

[Docker Hub](https://hub.docker.com/r/roussi/s3ui-web) · [Docker deployment guide](DOCKER.md) · [Environment file template](s3ui.env.example)

Docker selects Linux AMD64 or ARM64 automatically. No source checkout, build or credentials are required to open the UI.

```sh
docker pull roussi/s3ui-web:0.1.0
docker run -d --name s3ui --restart unless-stopped \
  -p 127.0.0.1:8080:8080 -v s3ui-data:/data \
  roussi/s3ui-web:0.1.0
curl -fsS http://127.0.0.1:8080/healthz
```

Open [http://localhost:8080](http://localhost:8080) and choose **Add connection**. To configure a connection at startup, copy [s3ui.env.example](s3ui.env.example) to `s3ui.env`, restrict its permissions with `chmod 600 s3ui.env`, and fill in [both AWS keys and any optional settings](#s3-connection-variables). Add `--env-file ./s3ui.env` before the image name in the command above. To replace an existing container, run `docker rm -f s3ui` after transfers finish and repeat the run command with the same volume.

Alternatively, place [compose.registry.yaml](compose.registry.yaml) and the optional `s3ui.env` in the same directory. With Docker Compose 2.30+ run the following commands there.

```sh
docker compose -f compose.registry.yaml pull
docker compose -f compose.registry.yaml up -d
docker compose -f compose.registry.yaml ps
```

Set `S3UI_PORT` (default `8080`) and `S3UI_IMAGE` (default `roussi/s3ui-web:0.1.0`) in the shell or Compose's `.env`. Only the registry Compose file reads `s3ui.env` directly. It passes literal values, including dollar signs, to the container. Use plain `KEY=value` lines without quotes. Recreate with `docker compose -f compose.registry.yaml up -d --force-recreate` after edits. Use `docker compose -f compose.registry.yaml down` to stop and retain the volume. Compose scopes the volume to the project, while the standalone command uses the global `s3ui-data` volume.

### Build the web image locally with Docker Compose

Run this command from the repository root with Docker and Docker Compose available.

```sh
docker compose up --build -d
```

Open [http://localhost:8080](http://localhost:8080), choose **Add connection**, and [connect to S3](#connect-to-s3). Compose builds the local `s3ui-web:local` image and publishes it on the host's loopback interface. Set `S3UI_PORT` when you need a different host port.

```sh
S3UI_PORT=8082 docker compose up -d
```

Use `docker compose logs -f s3ui` to see server logs. Run `docker compose down` to stop the app while keeping the saved connections in the `s3ui-data` volume.

### Native app on macOS

Install Rust, Cargo, Make, and the Xcode Command Line Tools, then run this command from the repository root.

```sh
make run
```

Choose **Sample bucket** to explore the interface without credentials, or **Add connection** to connect to your storage. Build and open the app bundle with these commands.

```sh
make bundle
open target/release/S3UI.app
```

The bundle is signed locally for development. Developer ID signing and notarization are outside the local build. The native app has been verified on macOS. Linux and Windows native builds have yet to be verified.

### Web without Docker

```sh
S3UI_DATA_DIR=./target/web-data make web
```

Open [http://localhost:8080](http://localhost:8080). Without `S3UI_DATA_DIR`, the standalone server keeps saved profiles in memory for the life of the process.

## Connect to S3

1. Choose **Add connection** and enter a name, region, access key ID, and secret access key. Include the session token when using temporary credentials.
2. For Amazon S3, leave **Endpoint** blank. For compatible storage, enter the endpoint origin, such as `https://s3.example.com`, and enable **Use path-style URLs** if your provider requires it. Enter the endpoint without an object path or bucket appended to it.
3. Enter a **Bucket** to open it directly. Leave it blank to discover buckets using the credentials supplied. Specifying a bucket is useful when the account can list that bucket but cannot list all buckets.
4. Choose **Test connection** to check listing access without saving the draft. The test checks bucket discovery or listing at the root of the configured bucket. Upload, delete, copy, and other operations require their own permissions.
5. Save the connection. Select the connection name to return to its starting location.

For S3 running on the same host as Docker, use `http://host.docker.internal:9090` if the service listens on port `9090`. Inside the container, `localhost` refers to S3UI's container. Docker Desktop and OrbStack provide the host gateway name. On Docker Engine for Linux, add the host gateway mapping under the `s3ui` service in a Compose override.

```yaml
services:
  s3ui:
    extra_hosts:
      - "host.docker.internal:host-gateway"
```

S3UI requires HTTPS for remote endpoints. HTTP is available for loopback endpoints and for the Docker host gateway in the web edition.

### Configure a connection at startup

S3UI supports one environment-managed connection alongside saved profiles. It appears first and opens at startup. Configure it using the [S3 environment variables](#s3-connection-variables). With AWS access keys already exported in the shell, this command starts S3UI in a specific bucket.

```sh
AWS_REGION=eu-west-3 S3UI_S3_BUCKET=my-bucket docker compose up --build -d
```

The supplied Compose file forwards the S3 variables. For the native app, launch it with `make run` from the shell containing the variables. To change the connection, update its launch environment and restart S3UI. If the Docker environment has changed, rerun `docker compose up -d` so Compose applies it to the container.

S3UI keeps the environment-managed connection in memory. It does not write its credentials to the profiles file or macOS Keychain. Temporary credentials need to be replaced when they expire. AWS profiles, AWS IAM Identity Center (SSO), and automatic role credential refresh are not currently supported.

## Usage guide

### Browse and organize objects

- **Navigate** by opening a bucket or folder. Use the breadcrumb to return to a parent location, or choose **Go to path** and enter an address such as `s3://my-bucket/reports/2026/`.
- **Pin a location** using the star next to the current path. Open **Pinned folders** in the sidebar to return to that location. Pins are stored locally on macOS and in the current browser profile on the web.
- **Sort and filter** by clicking a column heading or typing in **Filter items**. Filtering applies to loaded entries in the current location. List view loads additional pages near the bottom when the filter is empty. Use **Load more** to fetch additional pages while filtering.
- **Switch views** with the list and grid buttons. Open **Details** to inspect the selected item or copy its S3 path. The moon and sun button switches between light and dark appearance. S3UI starts with the system appearance and saves your choice on macOS and in the current browser profile.

### Upload and download

| Task | How to do it |
| --- | --- |
| Upload files | Open the destination, then choose **Upload files** or drop files into the listing. |
| Upload a folder | Choose **Upload folder** or drop a directory where supported. The relative paths are preserved. The native app and supported folder drag-and-drop can include empty folders. Browser directory pickers only supply files. |
| Download one file | Choose **Download** from the file's row or preview. |
| Download multiple files | Check the files and choose **Download**. On macOS, choose a local directory. Existing files in batch downloads are left in place. On the web, the selection is delivered as one ZIP. |
| Download a folder | Choose **Download** on the folder row or **Download folder** in Details. The native app creates a folder at the selected destination. The web edition delivers a ZIP that preserves the hierarchy. |

Web downloads use the browser's save dialog when the API is available. Otherwise, they go to the browser's configured download location or prompt according to the browser's settings.

The header checkbox selects all loaded files matching the current filter. Changing the filter clears the selection. Folder downloads report an error if an S3 key cannot safely be represented as a local path.

### Monitor transfers

The **Transfers** panel shows queued and active transfers, progress, speed, and estimated time remaining when available. Cancel active transfers, retry failures, or choose **Clear finished** to remove completed entries from the panel.

Uploads accept files up to 5 GB and request conditional creation to protect existing objects. The native queue runs up to three uploads and three downloads at the same time. The web edition also queues up to three simultaneous uploads. The shared transfer client can use multipart uploads and verified byte ranges, depending on the operation and the endpoint.

Single-object downloads can resume a dropped stream when S3UI can verify the expected byte range and a matching ETag. On the web, this applies to downloads written through the save dialog API. Browser-managed downloads follow the browser's behavior. Retrying a ZIP download or an upload starts a new transfer.

### Rename, delete, copy, and move

- **New folder** creates a folder in the current bucket or prefix.
- **Rename** and **Delete** are available on file and folder rows in list and grid views. Folder operations include nested objects. Deletion requires confirmation and reports failures.
- **Copy / move** accepts a file, folder, or multiple checked files. Choose a destination prefix in the same bucket and a conflict policy of **Skip existing**, **Replace**, or **Keep both**.
- A rename or move copies an object before attempting to remove its source. Folder operations span multiple S3 requests and may complete partially. Review the result if an operation stops midway. Recovery from deletion depends on bucket versioning.

### Preview and inspect files

Double-click a file, press **Enter** or **Space** with its row focused, or choose **Preview file** in Details. Within the preview, use **←** and **→** to switch between files in the loaded listing and **Esc** to close the preview.

| Format | Native app | Web |
| --- | --- | --- |
| CSV, TSV, Excel (`.xlsx`, `.xlsm`) | A scrollable table with search. Excel previews show stored values and allow worksheet switching. | A searchable table with worksheet switching for Excel. |
| Common raster images | In-app image preview. | Browser image preview. |
| Plain text and common source files | Text preview and search. | Text preview and search. |
| PDF | Page navigation, zoom, and text-layer search via Core Graphics and PDFKit on macOS. | Uses the browser's PDF viewer. |
| Office documents | Extracted text search for Word (`.doc`, `.docx`), RTF, and ODT via `textutil` on macOS. | Extracted text search for DOCX and ODT. |

**Find in file** searches the current worksheet or the available preview. Text previews show up to 64 KiB, and CSV and TSV previews use up to 4 MiB. Use **Download file** when the preview format is unavailable or you need the full file.

Open **Metadata and versions** in Details to inspect object headers, tags, and version history where the endpoint and credentials allow it. You can download an older version directly. Version history also shows delete markers.

### Share a temporary download link

Select a file, open **Details**, and choose **Copy temporary link**. Set a duration and use the generated signed URL. Recipients need network access to the S3 endpoint. Anyone with the URL can use it while it is valid, and temporary S3 credentials can expire before the selected duration.

### Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| Select the previous or next row on macOS | **↑** or **↓** |
| Open an item | **Enter** |
| Preview a selected file | **Space** |
| Switch files while a preview has focus | **←** or **→** |
| Find in preview | **Cmd+F** on macOS or **Ctrl+F** on other web platforms |
| Focus the listing filter on macOS | **Cmd+F** from the explorer |
| Refresh, go to parent, or upload on macOS | **Cmd+R**, **Cmd+↑**, or **Cmd+U** |
| Toggle the native sidebar | **Cmd+Shift+S** |

## Configuration reference

### Web server and Docker Compose

| Variable | Meaning and default |
| --- | --- |
| `S3UI_BIND` | Server address. Defaults to `127.0.0.1:8080` standalone and `0.0.0.0:8080` in the image. |
| `S3UI_PORT` | Host port published by Docker Compose. Defaults to `8080`. |
| `S3UI_IMAGE` | Image reference for `compose.registry.yaml` only. Defaults to `roussi/s3ui-web:0.1.0`. |
| `S3UI_DATA_DIR` | Directory containing saved profiles. Defaults to `/data` in Docker. Standalone profiles are in memory if unset. |
| `S3UI_HOST` | Public hostname and optional port for access through a reverse proxy. Requires a password. |
| `S3UI_PASSWORD` | Optional HTTP Basic authentication password for user `s3ui`. |
| `S3UI_PASSWORD_FILE` | File containing the HTTP Basic authentication password. Takes precedence over `S3UI_PASSWORD`. To use it with Compose, mount the file and pass the variable with the container path. |
| `S3UI_LIVE_RELOAD` | Set to `1` for development live reload. `make web-dev` sets it automatically. |

`S3UI_PORT` configures Compose. `S3UI_BIND` and `S3UI_DATA_DIR` configure the server inside the container. To override their image defaults with Compose, set them in the service's environment and keep the port mapping, volume, and health check consistent.

### S3 connection variables

Providing either AWS credential variable, a session token, or any of the `S3UI_S3_*` settings below enables the environment-managed connection. Both AWS keys are required once it is enabled.

| Variable | Purpose |
| --- | --- |
| `AWS_ACCESS_KEY_ID` | S3 access key ID. |
| `AWS_SECRET_ACCESS_KEY` | S3 secret access key. |
| `AWS_SESSION_TOKEN` | Optional STS session token. |
| `AWS_REGION`, `AWS_DEFAULT_REGION` | Signing region. S3UI uses the first nonempty value and otherwise defaults to `us-east-1`. |
| `S3UI_S3_ENDPOINT` | Optional S3 endpoint origin. Takes precedence over `AWS_ENDPOINT_URL_S3`. Leave both unset for Amazon S3. |
| `AWS_ENDPOINT_URL_S3` | Optional AWS-standard endpoint override for S3. |
| `S3UI_S3_BUCKET` | Optional bucket to open directly. |
| `S3UI_S3_NAME` | Connection label. Defaults to **Environment S3**. |
| `S3UI_S3_PATH_STYLE` | `true` or `false` (also accepts `1` or `0`). Defaults to path-style for custom endpoints and standard AWS addressing otherwise. The Docker host gateway uses path-style. |

### Deploy the web edition behind a reverse proxy

S3UI Web is a single-user workspace. Every person who can sign in can access the connections saved on that server.

1. Put the application behind an HTTPS reverse proxy that can reach the S3UI server.
2. Set `S3UI_HOST` to the public hostname and optional port. Configure the proxy to forward the matching `Host` header.
3. Set `S3UI_PASSWORD` or mount a readable password file and set `S3UI_PASSWORD_FILE`. Sign in as `s3ui`.
4. Keep the S3 endpoint reachable from the S3UI server or container. The browser talks to S3UI for normal browsing and transfers. Temporary download links point to the S3 endpoint itself.

### Where settings are stored

| Edition | Storage |
| --- | --- |
| macOS | Connection settings under `~/Library/Application Support/S3UI`. Secret keys and session tokens are stored in the macOS Keychain. |
| Web | Saved profiles and their S3 credentials are stored in `connections.json` in `S3UI_DATA_DIR`. The Docker volume and its backups contain credentials. |
| Environment-managed connection | Loaded at startup and held in memory. |
| Web appearance and pins | Stored in the current browser profile. |

## Development

```sh
make help       # List available tasks
make dev        # Rebuild and relaunch the native app on save
make web-dev    # Rebuild the web server and refresh the browser on save
make verify     # Formatting, Clippy, and default-feature tests
make web-test   # Web and shared storage tests
```

The development watchers require Python 3 and keep the current process running when a build fails. A successful build replaces it. Use **Ctrl+C** to stop the watcher. The web watcher starts on `127.0.0.1:8081` when available, prints the actual address, and stores its profiles in `target/web-dev-data` by default.

On macOS, validate the desktop and web editions together with these commands.

```sh
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo test --locked --all-features
```

The tests use local fixtures for S3 signing, pagination, downloads, uploads, conflict handling, and web profile persistence. They can run without an AWS account.

### Repository layout

| Path | Contents |
| --- | --- |
| [`src/storage.rs`](src/storage.rs) and [`src/storage/`](src/storage/) | Shared S3 client, signing, transfer logic, and object operations. |
| [`src/explorer/`](src/explorer/) and [`src/main.rs`](src/main.rs) | Native explorer and GPUI entry point. |
| [`src/web/`](src/web/) | Web server, API, and profile configuration. |
| [`web/`](web/) | Browser interface and static assets. |
| [`scripts/`](scripts/) | Development watcher and macOS bundle script. |

When proposing a change, include the edition, endpoint type, and steps to reproduce. Use synthetic bucket names and redact credentials and signed URLs from logs or screenshots. For shared S3 changes, verify both editions and include a regression test when it covers a new failure mode.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| The web server cannot bind to its port | Change `S3UI_PORT` for Compose or `S3UI_BIND` for standalone. Without a fixed bind address, `make web-dev` tries an available port. |
| S3UI in Docker cannot reach a host-local S3 server | Use `host.docker.internal` and the S3 service port. On Linux, check the host-gateway mapping. |
| **Test connection** returns access denied | Check the key, signing region, and session token. Set the bucket if bucket discovery is denied. A policy that only allows listing a specific prefix can still deny the root listing used by the test. |
| The web interface rejects the hostname | Check that the request's `Host` matches `S3UI_HOST` including any configured port. Set a password whenever you configure a public host. |
| A temporary link fails on another machine | Check whether the endpoint is reachable from that machine, and whether the link or the credentials used to sign it have expired. |
| A preview is incomplete or unavailable | Check the [preview format table](#preview-and-inspect-files) and use **Download file** to open the complete object locally. |

## Credits

The native explorer takes cues from [Storage UI](https://storageui.dev/). Icons use the [Lucide set cataloged by All SVG Icons](https://allsvgicons.com/pack/lucide/). See [icon license and credits](assets/icons/LICENSE).
