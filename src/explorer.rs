mod batch;
mod edit;
mod preview;
mod transfers;
mod view;
mod workspace_tools;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use futures_channel::oneshot;
use gpui::*;
use gpui_component::input::{InputEvent, InputState};

use crate::storage::{self, Connection, Credentials, Entry, Kind, Page, S3};
use transfers::{FileJob, TransferQueue};

actions!(
    explorer,
    [
        Search,
        Reload,
        Up,
        Open,
        QuickPreview,
        Previous,
        Next,
        SelectAll,
        Deselect,
        Upload,
        ToggleSidebar
    ]
);

pub fn init(cx: &mut App) {
    preview::init(cx);
    cx.bind_keys([
        KeyBinding::new("secondary-f", Search, Some("Explorer")),
        KeyBinding::new("secondary-r", Reload, Some("Explorer")),
        KeyBinding::new("secondary-up", Up, Some("Explorer")),
        KeyBinding::new("secondary-u", Upload, Some("Explorer")),
        KeyBinding::new("secondary-shift-s", ToggleSidebar, Some("Explorer")),
        KeyBinding::new("enter", Open, Some("Explorer")),
        KeyBinding::new("space", QuickPreview, Some("Explorer && !Input")),
        KeyBinding::new("up", Previous, Some("Explorer")),
        KeyBinding::new("down", Next, Some("Explorer")),
        KeyBinding::new("secondary-a", SelectAll, Some("Explorer")),
        KeyBinding::new("escape", Deselect, Some("Explorer")),
    ]);
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Location {
    bucket: Option<String>,
    prefix: String,
}

struct Form {
    editing: Option<String>,
    name: Entity<InputState>,
    endpoint: Entity<InputState>,
    region: Entity<InputState>,
    bucket: Entity<InputState>,
    access: Entity<InputState>,
    secret: Entity<InputState>,
    token: Entity<InputState>,
    path_style: bool,
    confirm_remove: bool,
    saving: bool,
    tested: bool,
    error: Option<String>,
}

impl Form {
    fn new(
        connection: Option<&Connection>,
        window: &mut Window,
        cx: &mut Context<Explorer>,
    ) -> Self {
        let field =
            |placeholder, value: &str, masked, window: &mut Window, cx: &mut Context<Explorer>| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(value.to_owned())
                        .masked(masked)
                })
            };
        Self {
            editing: connection.map(|c| c.id.clone()),
            name: field(
                "My storage",
                connection.map_or("", |c| &c.name),
                false,
                window,
                cx,
            ),
            endpoint: field(
                "AWS default, or https://s3.example.com",
                connection.map_or("", |c| &c.endpoint),
                false,
                window,
                cx,
            ),
            region: field(
                "us-east-1",
                connection.map_or("us-east-1", |c| &c.region),
                false,
                window,
                cx,
            ),
            bucket: field(
                "Optional if your key can list buckets",
                connection.map_or("", |c| &c.bucket),
                false,
                window,
                cx,
            ),
            access: field(
                "Access key ID",
                connection.map_or("", |c| &c.access_key),
                false,
                window,
                cx,
            ),
            secret: field("Secret access key", "", true, window, cx),
            token: field("Optional session token", "", true, window, cx),
            path_style: connection.is_some_and(|c| c.path_style),
            confirm_remove: false,
            saving: false,
            tested: false,
            error: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Name,
    Kind,
    Size,
    Modified,
}

struct Transfer {
    title: String,
    detail: String,
    error: bool,
    running: bool,
}

struct SidebarTransition {
    started: Instant,
    from: f32,
}

pub struct Explorer {
    focus: FocusHandle,
    search: Entity<InputState>,
    _subscription: Subscription,
    connections: Vec<Connection>,
    clients: HashMap<String, Arc<S3>>,
    active: Option<String>,
    pins: Vec<storage::PinnedFolder>,
    location: Location,
    history: Vec<Location>,
    entries: Vec<Entry>,
    next: Option<String>,
    listed_cursors: HashSet<String>,
    request: u64,
    loading: bool,
    error: Option<String>,
    form: Option<Form>,
    selected: Option<(Kind, String)>,
    checked_files: HashSet<String>,
    sidebar_open: bool,
    sidebar_transition: Option<SidebarTransition>,
    pins_expanded: bool,
    pins_transition: Option<SidebarTransition>,
    inspector: bool,
    grid: bool,
    sort: Sort,
    ascending: bool,
    scroll: ScrollHandle,
    list_scroll: UniformListScrollHandle,
    breadcrumb_scroll: ScrollHandle,
    transfer: Option<Transfer>,
    file_transfers: TransferQueue,
    copied_path: Option<(String, Task<()>)>,
}

impl Explorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter items"));
        let subscription = cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.checked_files.clear();
                this.scroll.set_offset(Point::default());
                this.list_scroll
                    .scroll_to_item_strict(0, ScrollStrategy::Top);
                cx.notify();
            }
        });
        let (mut connections, error) = match storage::load_connections() {
            Ok(connections) => (connections, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let (pins, pin_error) = match storage::load_pins() {
            Ok(pins) => (pins, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let mut clients = HashMap::new();
        let environment = storage::environment_connection().and_then(|draft| {
            draft
                .map(|(connection, credentials)| {
                    let client = Arc::new(S3::new(connection.clone(), credentials)?);
                    Ok((connection, client))
                })
                .transpose()
        });
        let environment_error = match environment {
            Ok(Some((connection, client))) => {
                clients.insert(connection.id.clone(), client);
                connections.insert(0, connection);
                None
            }
            Ok(None) => None,
            Err(error) => Some(format!("Environment connection: {error:#}")),
        };
        let mut this = Self {
            focus,
            search,
            _subscription: subscription,
            active: None,
            pins,
            clients,
            connections,
            location: demo_root(),
            history: Vec::new(),
            entries: Vec::new(),
            next: None,
            listed_cursors: HashSet::new(),
            request: 0,
            loading: false,
            error: None,
            form: None,
            selected: None,
            checked_files: HashSet::new(),
            sidebar_open: true,
            sidebar_transition: None,
            pins_expanded: false,
            pins_transition: None,
            inspector: true,
            grid: false,
            sort: Sort::Name,
            ascending: true,
            scroll: ScrollHandle::new(),
            list_scroll: UniformListScrollHandle::new(),
            breadcrumb_scroll: ScrollHandle::new(),
            transfer: None,
            file_transfers: TransferQueue::default(),
            copied_path: None,
        };
        if let Some(first) = this.connections.first() {
            this.activate(Some(first.id.clone()), window, cx);
        } else {
            this.fetch(false, cx);
        }
        if let Some(error) = environment_error.or(error).or(pin_error) {
            this.report("Connection settings", error, true);
        }
        this
    }

    fn activate(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.location = if let Some(id) = &id {
            Location {
                bucket: self
                    .connections
                    .iter()
                    .find(|c| &c.id == id)
                    .and_then(|c| (!c.bucket.is_empty()).then(|| c.bucket.clone())),
                prefix: String::new(),
            }
        } else {
            demo_root()
        };
        self.active = id;
        self.form = None;
        self.history.clear();
        self.reset_view(window, cx);
        self.fetch(false, cx);
    }

    fn reset_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        self.checked_files.clear();
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.focus.focus(window);
        self.scroll.set_offset(Point::default());
        self.list_scroll
            .scroll_to_item_strict(0, ScrollStrategy::Top);
        self.breadcrumb_scroll.set_offset(Point::default());
        if self.location.bucket.is_some() {
            let prefix = &self.location.prefix;
            let prefix_segments = prefix.bytes().filter(|byte| *byte == b'/').count()
                + usize::from(!prefix.is_empty() && !prefix.ends_with('/'));
            let parent_segments = usize::from(self.can_list_buckets()) + prefix_segments;
            // Each parent is followed by a separator before the current folder.
            self.breadcrumb_scroll.scroll_to_item(parent_segments * 2);
        }
    }

    fn navigate(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        if location != self.location {
            self.history
                .push(std::mem::replace(&mut self.location, location));
            self.reset_view(window, cx);
            self.fetch(false, cx);
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(location) = self.history.pop() {
            self.location = location;
            self.reset_view(window, cx);
            self.fetch(false, cx);
        }
    }

    fn fetch(&mut self, append: bool, cx: &mut Context<Self>) {
        if append && (self.loading || self.next.is_none()) {
            return;
        }
        self.request += 1;
        let request = self.request;
        self.error = None;
        let cursor = append.then(|| self.next.clone()).flatten();
        if !append {
            self.checked_files.clear();
            self.entries.clear();
            self.next = None;
            self.listed_cursors.clear();
        }
        let Some(id) = self.active.clone() else {
            self.entries = demo_entries(&self.location.prefix);
            self.loading = false;
            cx.notify();
            return;
        };
        let Some(connection) = self.connections.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        let client = self.clients.get(&id).cloned();
        let location = self.location.clone();
        self.loading = true;
        cx.notify();
        let result = worker(move || -> Result<(Arc<S3>, Page)> {
            let client = match client {
                Some(client) => client,
                None => {
                    let credentials = storage::read_credentials(connection.credential_id())?;
                    Arc::new(S3::new(connection, credentials)?)
                }
            };
            let page = client.list(
                location.bucket.as_deref(),
                &location.prefix,
                cursor.as_deref(),
            )?;
            Ok((client, page))
        });
        cx.spawn(async move |entity, cx| {
            let result = result
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("The storage request stopped.")));
            let _ = entity.update(cx, |this, cx| {
                if request != this.request {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((client, page)) => {
                        if let Some(id) = &this.active {
                            this.clients.insert(id.clone(), client);
                        }
                        if page.next.as_ref().is_some_and(|cursor| !this.listed_cursors.insert(cursor.clone())) {
                            this.error = Some("The endpoint repeated a listing cursor. Refresh the folder to try again.".into());
                            this.next = None;
                        } else {
                            this.entries.extend(page.entries);
                            this.next = page.next;
                        }
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn edit(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if id.as_deref() == Some(storage::ENVIRONMENT_CONNECTION_ID) {
            return;
        }
        let connection = id.and_then(|id| self.connections.iter().find(|c| c.id == id));
        let form = Form::new(connection, window, cx);
        form.name.update(cx, |input, cx| input.focus(window, cx));
        self.form = Some(form);
        cx.notify();
    }

    fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_connection(false, window, cx);
    }

    fn submit_connection(&mut self, test_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|form| !form.saving) else {
            return;
        };
        let get = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let editing = form.editing.clone();
        let mut connection = Connection {
            id: editing
                .clone()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            credential_id: String::new(),
            name: get(&form.name),
            endpoint: get(&form.endpoint),
            region: get(&form.region),
            bucket: get(&form.bucket),
            access_key: get(&form.access),
            path_style: form.path_style,
        };
        let credentials = Credentials {
            secret: get(&form.secret),
            token: get(&form.token),
        };
        if connection.name.is_empty() {
            form.error = Some("Enter a name for this connection.".into());
            cx.notify();
            return;
        }
        let previous_credential = editing.as_ref().and_then(|id| {
            self.connections
                .iter()
                .find(|c| &c.id == id)
                .map(|c| c.credential_id().to_owned())
        });
        let reuse = previous_credential.is_some()
            && credentials.secret.is_empty()
            && credentials.token.is_empty();
        connection.credential_id = if reuse {
            previous_credential.clone().unwrap_or_default()
        } else {
            uuid::Uuid::new_v4().to_string()
        };
        let mut connections = self.connections.clone();
        if let Some(previous) = connections.iter_mut().find(|c| c.id == connection.id) {
            *previous = connection.clone();
        } else {
            connections.push(connection.clone());
        }
        let active = connection.id.clone();
        let bucket = (!connection.bucket.is_empty()).then(|| connection.bucket.clone());
        let client = self.clients.get(&active).cloned();
        form.error = None;
        form.tested = false;
        form.saving = true;
        cx.notify();
        let job = worker(move || -> Result<_> {
            let client = if reuse {
                if let Some(previous) = client {
                    Arc::new(previous.reconfigure(connection.clone())?)
                } else {
                    Arc::new(S3::new(
                        connection.clone(),
                        storage::read_credentials(connection.credential_id())?,
                    )?)
                }
            } else {
                Arc::new(S3::new(connection.clone(), credentials.clone())?)
            };
            let page = client.list(bucket.as_deref(), "", None)?;
            if test_only {
                return Ok((connections, client, page, bucket));
            }
            // New profiles leave no orphaned keychain item when writing metadata fails.
            if !reuse {
                storage::save_credentials(connection.credential_id(), &credentials)?;
            }
            if let Err(error) = storage::save_connections(&connections) {
                if !reuse {
                    storage::remove_credentials(connection.credential_id());
                }
                return Err(error);
            }
            if !reuse && let Some(previous) = previous_credential {
                storage::remove_credentials(&previous);
            }
            Ok((connections, client, page, bucket))
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = job
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Connection setup stopped.")));
            let _ = entity.update_in(cx, |this, window, cx| {
                match result {
                    Ok(_) if test_only => {
                        if let Some(form) = &mut this.form {
                            form.saving = false;
                            form.tested = true;
                        }
                    }
                    Ok((connections, client, page, bucket)) => {
                        this.request += 1;
                        this.connections = connections;
                        this.clients.insert(active.clone(), client);
                        this.active = Some(active);
                        this.location = Location {
                            bucket,
                            prefix: String::new(),
                        };
                        this.history.clear();
                        this.form = None;
                        this.loading = false;
                        this.error = None;
                        this.entries = page.entries;
                        this.listed_cursors.clear();
                        this.listed_cursors.extend(page.next.iter().cloned());
                        this.next = page.next;
                        this.reset_view(window, cx);
                    }
                    Err(error) => {
                        if let Some(form) = &mut this.form {
                            form.saving = false;
                            form.error = Some(error.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|form| !form.saving) else {
            return;
        };
        let Some(id) = form.editing.clone() else {
            return;
        };
        if !form.confirm_remove {
            form.confirm_remove = true;
            cx.notify();
            return;
        }
        let updated: Vec<_> = self
            .connections
            .iter()
            .filter(|c| c.id != id)
            .cloned()
            .collect();
        if let Err(error) = storage::save_connections(&updated) {
            form.error = Some(error.to_string());
        } else {
            if let Some(connection) = self
                .connections
                .iter()
                .find(|connection| connection.id == id)
            {
                storage::remove_credentials(connection.credential_id());
            }
            self.connections = updated;
            self.clients.remove(&id);
            self.form = None;
            if self.active.as_ref() == Some(&id) {
                self.activate(self.connections.first().map(|c| c.id.clone()), window, cx);
            }
        }
        cx.notify();
    }

    fn selected_entry(&self) -> Option<&Entry> {
        let (kind, key) = self.selected.as_ref()?;
        self.entries
            .iter()
            .find(|e| e.kind == *kind && e.key == *key)
    }

    fn visible_entries(&self, cx: &App) -> Vec<&Entry> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.name().to_lowercase().contains(&query))
            .collect();
        entries.sort_by_cached_key(|e| {
            let name = e.name().to_lowercase();
            let key = match self.sort {
                Sort::Name => (name.clone(), 0),
                Sort::Kind => (view::entry_kind(e).to_string(), 0),
                Sort::Size => (String::new(), e.size),
                Sort::Modified => (e.modified.clone(), 0),
            };
            (e.kind == Kind::Object, key, name, &e.key)
        });
        if !self.ascending {
            let split = entries.partition_point(|entry| entry.kind != Kind::Object);
            entries[..split].reverse();
            entries[split..].reverse();
        }
        entries
    }

    fn sort_by(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.ascending = self.sort != sort || !self.ascending;
        self.sort = sort;
        cx.notify();
    }

    fn select(&mut self, entry: Entry, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window);
        self.selected = Some((entry.kind, entry.key.clone()));
        if open {
            match entry.kind {
                Kind::Bucket => self.navigate(
                    Location {
                        bucket: Some(entry.key),
                        prefix: String::new(),
                    },
                    window,
                    cx,
                ),
                Kind::Prefix => self.navigate(
                    Location {
                        bucket: self.location.bucket.clone(),
                        prefix: entry.key,
                    },
                    window,
                    cx,
                ),
                Kind::Object => {
                    self.open_preview(entry, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let entries = self.visible_entries(cx);
        let selected = self.selected.as_ref().and_then(|(kind, key)| {
            entries
                .iter()
                .position(|e| e.kind == *kind && &e.key == key)
        });
        if let Some(index) = match (forward, selected) {
            (true, Some(i)) => Some((i + 1).min(entries.len().saturating_sub(1))),
            (false, Some(i)) => Some(i.saturating_sub(1)),
            (true, None) => Some(0),
            (false, None) => entries.len().checked_sub(1),
        } && let Some(entry) = entries.get(index)
        {
            self.selected = Some((entry.kind, entry.key.clone()));
            if self.grid {
                self.scroll.scroll_to_item(0);
            } else {
                self.list_scroll.scroll_to_item(index, ScrollStrategy::Top);
            }
            cx.notify();
        }
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut location = self.location.clone();
        if !location.prefix.is_empty() {
            let prefix = location.prefix.trim_end_matches('/');
            let end = location
                .prefix
                .strip_suffix('/')
                .unwrap_or(prefix)
                .rfind('/')
                .map_or(0, |i| i + 1);
            location.prefix.truncate(end);
        } else if self.can_list_buckets() {
            location.bucket = None;
        }
        self.navigate(location, window, cx);
    }

    fn can_list_buckets(&self) -> bool {
        self.active_connection()
            .is_some_and(|connection| connection.bucket.is_empty())
    }

    fn active_connection(&self) -> Option<&Connection> {
        self.connections
            .iter()
            .find(|c| Some(&c.id) == self.active.as_ref())
    }

    fn upload_target(&self) -> Option<(Arc<S3>, String, String)> {
        let client = self.clients.get(self.active.as_ref()?)?.clone();
        Some((
            client,
            self.location.bucket.clone()?,
            self.location.prefix.clone(),
        ))
    }

    fn transferring(&self) -> bool {
        self.file_transfers.running() || self.deleting()
    }

    fn deleting(&self) -> bool {
        self.transfer
            .as_ref()
            .is_some_and(|transfer| transfer.running)
    }

    fn upload_prompt(&mut self, cx: &mut Context<Self>) {
        self.pick_upload(false, cx);
    }

    fn pick_upload(&mut self, folders: bool, cx: &mut Context<Self>) {
        let Some(target) = self
            .upload_target()
            .filter(|_| !self.deleting() && self.form.is_none())
        else {
            return;
        };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some(
                if folders {
                    "Upload folder"
                } else {
                    "Upload files"
                }
                .into(),
            ),
        });
        cx.spawn(async move |entity, cx| {
            let result = picker.await;
            let _ = entity.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => this.upload(paths, target, cx),
                Ok(Err(error)) => {
                    this.report("Could not choose files", error.to_string(), true);
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    fn upload(
        &mut self,
        paths: Vec<PathBuf>,
        target: (Arc<S3>, String, String),
        cx: &mut Context<Self>,
    ) {
        let scan = worker(move || -> Result<Vec<FileJob>> {
            let mut pending = Vec::new();
            for path in paths {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .context("The file or folder name must be valid UTF-8.")?
                    .to_owned();
                pending.push((path, name));
            }
            let mut jobs = Vec::new();
            while let Some((path, relative)) = pending.pop() {
                let kind = std::fs::symlink_metadata(&path)?.file_type();
                if kind.is_file() {
                    jobs.push(FileJob::Upload {
                        path,
                        relative,
                        directory: false,
                    });
                } else if kind.is_dir() {
                    let mut children = std::fs::read_dir(&path)?.peekable();
                    if children.peek().is_none() {
                        jobs.push(FileJob::Upload {
                            path,
                            relative,
                            directory: true,
                        });
                        continue;
                    }
                    for child in children {
                        let child = child?;
                        let name = child.file_name();
                        let name = name
                            .to_str()
                            .context("The file or folder name must be valid UTF-8.")?;
                        pending.push((child.path(), format!("{relative}/{name}")));
                    }
                } else {
                    anyhow::bail!("Cannot upload the link or special file {}.", path.display());
                }
            }
            let mut keys = HashSet::new();
            anyhow::ensure!(
                jobs.iter().all(|job| match job {
                    FileJob::Upload { relative, .. } => keys.insert(relative.clone()),
                    _ => unreachable!(),
                }),
                "Two selected items have the same upload path."
            );
            Ok(jobs)
        });
        cx.spawn(async move |entity, cx| {
            let result = scan
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Folder scan stopped.")));
            let _ = entity.update(cx, |this, cx| match result {
                Ok(jobs) => this.start_file_transfers(jobs, target, cx),
                Err(error) => {
                    this.report("Could not prepare uploads", error.to_string(), true);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn copy_path(&mut self, path: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
        let timer = cx.background_executor().timer(Duration::from_secs(2));
        let reset = cx.spawn(async move |entity, cx| {
            timer.await;
            let _ = entity.update(cx, |this, cx| {
                this.copied_path = None;
                cx.notify();
            });
        });
        self.copied_path = Some((path, reset));
        cx.notify();
    }

    fn download_one(&mut self, entry: Entry, cx: &mut Context<Self>) {
        let Some(target) = self.upload_target().filter(|_| !self.deleting()) else {
            return;
        };
        self.download_from(entry, target, cx);
    }

    fn download_from(
        &mut self,
        entry: Entry,
        target: (Arc<S3>, String, String),
        cx: &mut Context<Self>,
    ) {
        self.download_version(entry, target, None, cx);
    }

    fn download_version(
        &mut self,
        entry: Entry,
        target: (Arc<S3>, String, String),
        version: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let directory = std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|p| p.join("Downloads"))
            .unwrap_or_default();
        let name = local_filename(entry.name());
        let picker = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn(async move |entity, cx| {
            let result = picker.await;
            let _ = entity.update(cx, |this, cx| match result {
                Ok(Ok(Some(destination))) => {
                    let file = FileJob::Download {
                        name: entry.name().to_owned(),
                        key: entry.key,
                        destination,
                        overwrite: true,
                        size: entry.size,
                        version,
                    };
                    this.start_file_transfers(vec![file], target, cx);
                }
                Ok(Err(error)) => {
                    this.report("Could not choose destination", error.to_string(), true);
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    fn report(&mut self, title: impl Into<String>, detail: String, error: bool) {
        self.transfer = Some(Transfer {
            title: title.into(),
            detail,
            error,
            running: false,
        });
    }
}

fn local_filename(name: &str) -> String {
    let name = name.replace(
        |c: char| matches!(c, '/' | '\\' | ':') || c.is_control(),
        "_",
    );
    if matches!(name.as_str(), "" | "." | "..") {
        "object".into()
    } else {
        name
    }
}

fn worker<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx
}

fn demo_root() -> Location {
    Location {
        bucket: Some("studio-assets".into()),
        prefix: String::new(),
    }
}

fn demo_entries(prefix: &str) -> Vec<Entry> {
    let folders: &[&str] = if prefix.is_empty() {
        &["brand/", "exports/", "photography/"]
    } else {
        &[]
    };
    let files: &[(&str, u64, &str)] = match prefix {
        "" => &[
            ("asset-manifest.json", 21_710, "2026-12-05"),
            ("brand-guidelines.pdf", 4_090_120, "2026-12-03"),
            ("cover-photo.jpg", 2_851_663, "2026-12-04"),
            ("icons.zip", 660_000, "2026-11-28"),
            ("README.md", 2_830, "2026-11-24"),
            ("release-notes.txt", 8_144, "2026-12-02"),
        ],
        "brand/" => &[
            ("color-palette.json", 2_051, "2026-12-03"),
            ("wordmark.svg", 9_550, "2026-12-04"),
        ],
        "exports/" => &[("export-index.csv", 14_020, "2026-12-05")],
        "photography/" => &[
            ("studio-interior.jpg", 4_324_501, "2026-12-03"),
            ("studio-window.jpg", 2_509_510, "2026-12-01"),
        ],
        _ => &[],
    };
    folders
        .iter()
        .map(|name| Entry {
            key: format!("{prefix}{name}"),
            kind: Kind::Prefix,
            size: 0,
            modified: String::new(),
        })
        .chain(files.iter().map(|(name, size, date)| Entry {
            key: format!("{prefix}{name}"),
            kind: Kind::Object,
            size: *size,
            modified: format!("{date}T12:00:00Z"),
        }))
        .collect()
}
