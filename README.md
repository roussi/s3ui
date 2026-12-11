# S3UI

A desktop and browser client for browsing and transferring files in Amazon S3 and S3-compatible storage. Both editions share the Rust S3 client. The native explorer takes cues from [Storage UI](https://storageui.dev/) and uses GPUI and [GPUI Component](https://gpui-kit.com/component/).

Use the moon or sun button in the top-right toolbar to switch between light and dark mode. S3UI starts with the system appearance and saves your choice on macOS and in the current browser profile.

## Run S3UI Web with Docker

```sh
docker compose up --build -d
```

Open [http://localhost:8080](http://localhost:8080) and choose **Add connection**. Compose builds the local `s3ui-web:local` image and binds the published port to loopback. Set `S3UI_PORT` to change the host port. Use `docker compose down` to stop the app and keep your saved connections.

The browser edition supports bucket and prefix navigation, filtering, parallel uploads, streamed downloads, and deletion with confirmation. The **Transfers** panel shows uploads and downloads. Download one object in its original format or select multiple objects to download a single ZIP archive. S3UI opens the browser’s save dialog when available. Other browsers use their normal download location and honor the browser’s setting to ask where to save each file. File previews support common images, CSV, TSV, Excel, plain text, and extracted text from DOCX and ODT. PDFs use your browser’s built-in PDF viewer.

The `s3ui-data` volume holds saved connection profiles and their S3 credentials in a file accessible to the container user. Treat the volume and its backups as secrets. The web edition is a single-user workspace. For an optional browser sign-in, set `S3UI_PASSWORD` before starting Compose and use the username `s3ui`. A deployment behind an HTTPS reverse proxy can set `S3UI_HOST` to its public host and optional port and pass that Host header through. A custom host requires a password. S3 endpoints are reached from inside the container, so use an HTTPS address that the container can reach.

For a local S3 server at `http://localhost:9090`, enter `http://host.docker.internal:9090` when running S3UI in Docker. Docker Desktop and OrbStack provide this hostname. On Docker Engine for Linux, add a Compose `extra_hosts` mapping from `host.docker.internal` to `host-gateway`.

Run `make web-dev` for local development with Python 3. It starts at `http://127.0.0.1:8081` when that port is free. If it is occupied, the watcher prints the available address it picked and keeps it across rebuilds. The browser refreshes after successful builds when Rust, HTML, CSS, or JavaScript files change. Development profiles are stored in `target/web-dev-data`. Set `S3UI_BIND` to require a specific address or `S3UI_DATA_DIR` to change the profiles directory.

Run `make web` to start the standalone server at `127.0.0.1:8080` without live reload. It keeps profiles in memory unless `S3UI_DATA_DIR` is set. Run `make web-test` to verify the web API and S3 behavior with mock endpoints.

## Development on macOS

```sh
make run       # Build and launch the debug app
make dev       # Rebuild and relaunch when source or assets change
make help      # List all tasks
```

`make dev` requires Python 3. It keeps the currently running app open if a build fails. A successful build restarts the app, so unsaved UI state resets. Press Ctrl-C to stop the watcher and app.

Build and launch a local macOS app bundle:

```sh
make bundle
open target/release/S3UI.app
```

The bundle is signed locally for development. It is unsigned by a Developer ID and has not been notarized.

## Connect

Open **Add connection** and enter a name, region, access key, and secret. Leave the endpoint blank for standard AWS S3, or enter your provider's full HTTPS endpoint. Specify a bucket when the key is scoped to one bucket. For temporary AWS credentials, enter the session token too. Enable **Use path-style URLs** if your custom endpoint requires them.

The sample bucket is available without credentials. Live connections support browsing by prefix, sorting, filtering loaded entries, list and icon views, and copying S3 paths. Upload files with the picker or drop them into the explorer. Select an object and click **Download** to save it locally. Uploads use a single PUT up to 5 GB per file and request conditional creation to protect existing keys.

Use the actions on a file or folder row to rename, download, or delete it. Folder operations include nested objects. Folder deletion asks for confirmation before removing any objects. Use **New folder** to create a folder in the current bucket or prefix. Renaming copies the object to the new key and then removes the original. It requires permission to read and delete the source and write the destination.

For multiple files, use the row checkboxes. The header checkbox selects all loaded files matching the current filter. Changing the filter clears the selection. Open **Download** to save the checked files to a local folder, or **Delete** to review and confirm removal. Batch downloads skip existing local filenames. The bottom-right **Transfers** panel shows per-file progress, queued files, and upload or download results. Collapse it while working or clear completed entries.

Up to three uploads and three downloads run at the same time. Files of 64 MiB or more use up to three concurrent 16 MiB parts per file when the endpoint supports multipart uploads or verified byte ranges. Unsupported endpoints fall back to a single stream. Transient part errors retry without restarting the whole file.

Connection settings are stored under `~/Library/Application Support/S3UI` on macOS. Secret keys and session tokens are stored in the macOS Keychain. On other platforms, connections are held for the current session.

## Browse and manage objects

- **Go to S3 path** opens a folder from an `s3://bucket/prefix/` address. The star pins the current folder for the active connection. Pinned folders are saved locally on macOS and in the current browser profile on the web.
- **Filter items** narrows the current folder listing.
- **Copy / move** accepts a file, folder, or multiple checked files and a destination prefix in the same bucket. It supports **Skip existing**, **Replace**, and **Keep both**. Folder operations include nested objects. A move removes each source after its copy succeeds and reports partial failures.
- **Metadata and versions** shows object headers, tags, and version history when the endpoint and credentials allow it. Older versions can be downloaded directly. Delete markers appear in the history.
- **Transfers** supports cancellation and retry, with speed and estimated time remaining while bytes are moving. Single-object downloads can automatically resume a dropped stream when the endpoint returns a matching ETag and byte range. On the web this applies when S3UI writes through the save dialog API. Browser-managed downloads follow the browser’s behavior. ZIP downloads and uploads restart when retried.

- **Upload folder** preserves the relative paths of the files you select or drop. The native app and browsers with folder drag-and-drop support also upload empty folders. Browser file pickers only supply files.
- **Download folder** is available in Details. The native app creates the folder at the chosen destination and queues its files in Transfers. The web app downloads a ZIP with the folder structure intact. Keys that cannot be represented safely as local paths are reported as errors.
- **Test connection** checks bucket listing or access to the configured bucket without saving the draft connection.
- In list view, S3UI renders the rows around the viewport and loads more objects near the bottom. **Load more** remains available with a filter active.
- **Copy temporary link** in Details creates a signed S3 download URL. Recipients need network access to the S3 endpoint. Temporary S3 credentials can expire before the selected link duration.

## File previews in the native app

Double-click a file, press **Enter** or **Space** on its row, or choose **Preview file** in Details. With the preview focused, use **←** and **→** to switch between files in the loaded listing.

| File type | Native preview and search | Platform |
| --- | --- | --- |
| CSV, TSV, Excel (`.xlsx`, `.xlsm`) | Scrollable tables with search. Excel shows stored cell values and supports worksheet switching. | Cross-platform Rust |
| Common raster images | In-app image preview | Cross-platform Rust |
| Plain text and source files | Text preview and search | Cross-platform Rust |
| PDF | Page navigation, zoom, and text-layer search using Core Graphics and PDFKit | macOS only |
| Word (`.doc`, `.docx`), RTF, OpenDocument Text (`.odt`) | Searchable extracted text using Apple's `textutil` | macOS only |

Use **Find in file** or **Cmd+F** on macOS to jump between matches. Search covers the current worksheet, the rows or lines available in a partial preview, or the text layer in a PDF. Text previews show up to 64 KiB and delimited previews use up to 4 MiB.

Use **Download file** for unsupported formats or to open the full file locally. On non-macOS builds, this is also the fallback for PDFs and the document formats listed above. The native app has been verified on macOS. The cross-platform preview code has no macOS dependency, and Linux and Windows builds have yet to be verified.

## Checks

```sh
make verify    # Formatting, Clippy, and tests
make test      # Tests only
```

The storage test uses an in-memory HTTP transport to verify bucket listing, pagination, escaped object keys, uploads, downloads, and conflict handling.

Icons use the [Lucide set cataloged by All SVG Icons](https://allsvgicons.com/pack/lucide/). See [icon license and credits](assets/icons/LICENSE).
