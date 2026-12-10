# S3UI

A native desktop client for browsing and transferring files in Amazon S3 and S3-compatible storage. The explorer takes cues from [Storage UI](https://storageui.dev/) and uses Rust, GPUI, and [GPUI Component](https://gpui-kit.com/component/).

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

For multiple files, use the row checkboxes. The header checkbox selects all loaded files matching the current filter. Open **Download** to save the checked files to a local folder, or **Delete** to review and confirm removal. Batch downloads skip existing local filenames. The bottom-right **Transfers** panel shows per-file progress, queued files, and upload or download results. Collapse it while working or clear completed entries.

Double-click a file, press **Enter** on its row, or choose **Preview file** in Details. CSV, TSV, and Excel workbooks (`.xlsx` and `.xlsm`) open in a table. Excel previews show stored cell values and let you switch worksheets. On macOS, PDFs have page and zoom controls, and Word, RTF, and OpenDocument files show extracted text.

Use **Find in file** or **Cmd+F** to jump between matches. Search covers the cells in the current worksheet, the rows or lines shown in a partial preview, or the text layer in a PDF. Text previews show up to 64 KiB and delimited files use up to 4 MiB. Use **Download file** for the full file or for unsupported formats.

Up to three uploads and three downloads run at the same time. Files of 64 MiB or more use up to three concurrent 16 MiB parts per file when the endpoint supports multipart uploads or verified byte ranges. Unsupported endpoints fall back to a single stream. Transient part errors retry without restarting the whole file.

Connection settings are stored under `~/Library/Application Support/S3UI` on macOS. Secret keys and session tokens are stored in the macOS Keychain. On other platforms, connections are held for the current session.

## Checks

```sh
make verify    # Formatting, Clippy, and tests
make test      # Tests only
```

The storage test uses an in-memory HTTP transport to verify bucket listing, pagination, escaped object keys, uploads, downloads, and conflict handling.

Icons use the [Lucide set cataloged by All SVG Icons](https://allsvgicons.com/pack/lucide/). See [icon license and credits](assets/icons/LICENSE).
