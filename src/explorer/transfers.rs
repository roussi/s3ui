mod panel;

use std::{
    cell::Cell,
    collections::VecDeque,
    rc::Rc,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::bail;

use crate::storage::{Cancellation, DownloadOptions, TransferUpdate};

use super::*;

const FILES_PER_DIRECTION: usize = 3;

#[derive(Default)]
pub(super) struct TransferQueue {
    rows: Vec<Arc<TransferRow>>,
    scroll: ScrollHandle,
    expanded: bool,
    pending: [VecDeque<QueuedFile>; 2],
    active: [usize; 2],
    destinations: HashSet<PathBuf>,
}

impl TransferQueue {
    pub(super) fn running(&self) -> bool {
        self.pending.iter().any(|lane| !lane.is_empty()) || self.active != [0, 0]
    }
}

struct TransferRow {
    id: SharedString,
    name: String,
    remote: String,
    direction: Direction,
    status: Mutex<FileStatus>,
    changed: Arc<AtomicBool>,
    cancel: Cancellation,
    retry: FileJob,
    target: (Arc<S3>, String, String),
    started: Mutex<Option<Instant>>,
}

impl TransferRow {
    fn status(&self) -> FileStatus {
        self.status.lock().unwrap().clone()
    }

    fn set_status(&self, status: FileStatus) {
        *self.status.lock().unwrap() = status;
        self.changed.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Upload,
    Download,
}

impl Direction {
    fn slot(self) -> usize {
        self as usize
    }
}

struct QueuedFile {
    job: FileJob,
    row: Arc<TransferRow>,
    batch: Rc<FileBatch>,
}

struct FileBatch {
    target: (Arc<S3>, String, String),
    remaining: Cell<usize>,
    uploaded: Cell<bool>,
    changed: Arc<AtomicBool>,
}

#[derive(Clone)]
enum FileStatus {
    Queued,
    Connecting,
    Moving(TransferUpdate),
    Finished(u64),
    Failed(String),
    Canceled,
}

impl FileStatus {
    fn finished(&self) -> bool {
        matches!(self, Self::Finished(_) | Self::Failed(_) | Self::Canceled)
    }
}

#[derive(Clone)]
pub(super) enum FileJob {
    Upload {
        path: PathBuf,
        relative: String,
        directory: bool,
    },
    Download {
        key: String,
        name: String,
        destination: PathBuf,
        overwrite: bool,
        size: u64,
        version: Option<String>,
    },
}

impl FileJob {
    fn destination(&self) -> Option<&PathBuf> {
        match self {
            Self::Download { destination, .. } => Some(destination),
            Self::Upload { .. } => None,
        }
    }

    fn row(&self, target: &(Arc<S3>, String, String), changed: Arc<AtomicBool>) -> TransferRow {
        let (_, bucket, prefix) = target;
        let (direction, name, key) = match self {
            Self::Upload { relative, .. } => (
                Direction::Upload,
                relative.clone(),
                format!("{prefix}{relative}"),
            ),
            Self::Download { name, key, .. } => (Direction::Download, name.clone(), key.clone()),
        };
        TransferRow {
            id: uuid::Uuid::new_v4().to_string().into(),
            name,
            remote: format!("s3://{bucket}/{key}"),
            direction,
            status: Mutex::new(FileStatus::Queued),
            changed,
            cancel: Cancellation::default(),
            retry: self.clone(),
            target: target.clone(),
            started: Mutex::new(None),
        }
    }

    fn run(self, client: &S3, bucket: &str, prefix: &str, row: &Arc<TransferRow>) -> Result<u64> {
        if row.cancel.requested() {
            bail!("Transfer canceled.");
        }
        let progress = {
            let row = row.clone();
            move |update| {
                if matches!(update, TransferUpdate::Streaming { .. }) {
                    row.started.lock().unwrap().get_or_insert_with(Instant::now);
                }
                row.set_status(FileStatus::Moving(update));
            }
        };
        match self {
            Self::Upload {
                path,
                relative,
                directory,
            } => {
                let key = format!("{prefix}{relative}");
                if key.len() > 1024 {
                    bail!("The object key exceeds 1,024 bytes.");
                }
                if directory {
                    let (parent, name) = key
                        .rsplit_once('/')
                        .map_or(("", key.as_str()), |(parent, name)| {
                            (&key[..parent.len() + 1], name)
                        });
                    return storage::ObjectEdit::folder(parent, name)?
                        .apply(client, bucket)
                        .map(|()| 0);
                }
                client.upload_controlled(bucket, &key, &path, Some(&row.cancel), progress)
            }
            Self::Download {
                key,
                destination,
                overwrite,
                size,
                version,
                ..
            } => client.download_controlled(
                bucket,
                &key,
                &destination,
                DownloadOptions {
                    overwrite,
                    expected_size: Some(size),
                    version: version.as_deref(),
                    cancellation: Some(&row.cancel),
                },
                progress,
            ),
        }
    }
}

impl Explorer {
    pub(super) fn start_file_transfers(
        &mut self,
        jobs: Vec<FileJob>,
        target: (Arc<S3>, String, String),
        cx: &mut Context<Self>,
    ) {
        if self.deleting() || jobs.is_empty() {
            return;
        }

        let batch = Rc::new(FileBatch {
            target,
            remaining: Cell::new(0),
            uploaded: Cell::new(false),
            changed: Arc::new(AtomicBool::new(false)),
        });
        let mut rows = Vec::with_capacity(jobs.len());
        for job in jobs {
            let row = Arc::new(job.row(&batch.target, batch.changed.clone()));
            rows.push(row.clone());
            if let Some(destination) = job.destination()
                && !self.file_transfers.destinations.insert(destination.clone())
            {
                row.set_status(FileStatus::Failed(
                    "Another download already targets this file.".into(),
                ));
                continue;
            }
            batch.remaining.set(batch.remaining.get() + 1);
            self.file_transfers.pending[row.direction.slot()].push_back(QueuedFile {
                job,
                row,
                batch: batch.clone(),
            });
        }
        self.file_transfers.rows.splice(0..0, rows);
        self.file_transfers.expanded = true;
        self.file_transfers.scroll.set_offset(Point::default());
        self.schedule_transfers(cx);
        cx.notify();
    }

    fn schedule_transfers(&mut self, cx: &mut Context<Self>) {
        while let Some(file) = self.file_transfers.take_ready() {
            let QueuedFile { job, row, batch } = file;
            let direction = row.direction;
            let destination = job.destination().cloned();
            let (client, bucket, prefix) = batch.target.clone();
            let running = row.clone();
            row.set_status(FileStatus::Connecting);
            let mut work = worker(move || job.run(&client, &bucket, &prefix, &running));
            cx.spawn(async move |entity, cx| {
                let uploaded = loop {
                    match work.try_recv() {
                        Ok(Some(Ok(bytes))) => {
                            row.set_status(FileStatus::Finished(bytes));
                            break direction == Direction::Upload;
                        }
                        Ok(Some(Err(error))) => {
                            row.set_status(if row.cancel.requested() {
                                FileStatus::Canceled
                            } else {
                                FileStatus::Failed(format!("{error:#}"))
                            });
                            break false;
                        }
                        Err(_) => {
                            row.set_status(FileStatus::Failed("The transfer stopped.".into()));
                            break false;
                        }
                        Ok(None) => {}
                    }
                    if batch.changed.swap(false, Ordering::Relaxed)
                        && entity.update(cx, |_, cx| cx.notify()).is_err()
                    {
                        return;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                };

                let _ = entity.update(cx, |this, cx| {
                    this.file_transfers.active[direction.slot()] -= 1;
                    if let Some(destination) = destination {
                        this.file_transfers.destinations.remove(&destination);
                    }
                    batch.remaining.set(batch.remaining.get() - 1);
                    batch.uploaded.set(uploaded || batch.uploaded.get());
                    let (client, bucket, prefix) = &batch.target;
                    if batch.remaining.get() == 0
                        && batch.uploaded.get()
                        && this.upload_target().is_some_and(
                            |(active, current_bucket, current_prefix)| {
                                Arc::ptr_eq(&active, client)
                                    && *bucket == current_bucket
                                    && *prefix == current_prefix
                            },
                        )
                    {
                        this.fetch(false, cx);
                    }
                    this.schedule_transfers(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

impl TransferQueue {
    fn take_ready(&mut self) -> Option<QueuedFile> {
        for (pending, active) in self.pending.iter_mut().zip(&mut self.active) {
            if *active < FILES_PER_DIRECTION
                && let Some(file) = pending.pop_front()
            {
                *active += 1;
                return Some(file);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Arc, AtomicBool, Cell, Direction, FILES_PER_DIRECTION, FileBatch, FileJob, PathBuf,
        QueuedFile, Rc, S3, TransferQueue,
    };
    use crate::storage::{Connection, Credentials};
    use anyhow::Result;

    #[test]
    fn upload_saturation_leaves_independent_download_slots() -> Result<()> {
        let client = Arc::new(S3::new(
            Connection {
                id: "test".into(),
                credential_id: String::new(),
                name: "Test".into(),
                endpoint: "http://127.0.0.1".into(),
                region: "us-east-1".into(),
                bucket: "test-bucket".into(),
                access_key: "test-id".into(),
                path_style: true,
            },
            Credentials {
                secret: "test-key".into(),
                token: String::new(),
            },
        )?);
        let batch = Rc::new(FileBatch {
            target: (client, "test-bucket".into(), String::new()),
            remaining: Cell::new(8),
            uploaded: Cell::new(false),
            changed: Arc::new(AtomicBool::new(false)),
        });
        let mut queue = TransferQueue::default();
        for index in 0..4 {
            for job in [
                FileJob::Upload {
                    path: PathBuf::from(format!("upload-{index}")),
                    relative: format!("upload-{index}"),
                    directory: false,
                },
                FileJob::Download {
                    name: format!("download-{index}"),
                    key: format!("download-{index}"),
                    destination: PathBuf::from(format!("download-{index}")),
                    overwrite: false,
                    size: 0,
                    version: None,
                },
            ] {
                let row = Arc::new(job.row(&batch.target, batch.changed.clone()));
                queue.pending[row.direction.slot()].push_back(QueuedFile {
                    job,
                    row,
                    batch: batch.clone(),
                });
            }
        }
        for direction in [Direction::Upload, Direction::Download] {
            for _ in 0..FILES_PER_DIRECTION {
                assert!(
                    queue
                        .take_ready()
                        .is_some_and(|job| job.row.direction == direction)
                );
            }
        }
        assert!(queue.take_ready().is_none());
        queue.active[Direction::Download.slot()] -= 1;
        assert!(
            queue
                .take_ready()
                .is_some_and(|job| job.row.direction == Direction::Download)
        );
        assert_eq!(queue.pending[Direction::Upload.slot()].len(), 1);
        Ok(())
    }
}
