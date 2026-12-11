use crate::theme::paint;

use gpui_component::{
    Selectable, Sizable, WindowExt, button::Button, dialog::DialogButtonProps, input::Input,
};

use crate::storage::{Conflict, FolderPath, PinnedFolder, Relocation, VersionCursor, VersionPage};

use super::*;

impl Explorer {
    pub(super) fn pinned_here(&self) -> bool {
        self.pins.iter().any(|pin| {
            Some(&pin.connection) == self.active.as_ref()
                && Some(&pin.path.bucket) == self.location.bucket.as_ref()
                && pin.path.prefix == self.location.prefix
        })
    }

    pub(super) fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let (Some(connection), Some(bucket)) = (&self.active, &self.location.bucket) else {
            return;
        };
        let pin = PinnedFolder {
            connection: connection.clone(),
            path: FolderPath {
                bucket: bucket.clone(),
                prefix: self.location.prefix.clone(),
            },
        };
        if self.pins.contains(&pin) {
            self.pins.retain(|candidate| candidate != &pin);
        } else {
            self.pins.push(pin);
        }
        self.persist_pins(cx);
    }

    pub(super) fn remove_pin(&mut self, pin: &PinnedFolder, cx: &mut Context<Self>) {
        self.pins.retain(|candidate| candidate != pin);
        self.persist_pins(cx);
    }

    fn persist_pins(&mut self, cx: &mut Context<Self>) {
        if self.pins.is_empty() {
            self.pins_expanded = false;
            self.pins_transition = None;
        }
        if let Err(error) = storage::save_pins(&self.pins) {
            self.report("Could not save pinned folders", error.to_string(), true);
        }
        cx.notify();
    }

    pub(super) fn open_pin(
        &mut self,
        pin: PinnedFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active.as_ref() != Some(&pin.connection) {
            self.activate(Some(pin.connection), window, cx);
        }
        self.go_to(pin.path, window, cx);
    }

    fn go_to(&mut self, path: FolderPath, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_connection().is_some_and(|connection| {
            !connection.bucket.is_empty() && connection.bucket != path.bucket
        }) {
            self.report(
                "Could not open folder",
                "This connection is scoped to a different bucket.".into(),
                true,
            );
            cx.notify();
            return;
        }
        self.navigate(
            Location {
                bucket: Some(path.bucket),
                prefix: path.prefix,
            },
            window,
            cx,
        );
    }

    pub(super) fn go_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .location
            .bucket
            .clone()
            .map(|bucket| {
                FolderPath {
                    bucket,
                    prefix: self.location.prefix.clone(),
                }
                .to_string()
            })
            .unwrap_or_default();
        let entity = cx.weak_entity();
        text_dialog(
            "Go to S3 path",
            ("Folder path", "s3://bucket/folder/"),
            current,
            "Go to folder",
            window,
            cx,
            move |value, window, cx| {
                let path = FolderPath::parse(value)?;
                let _ = entity.update(cx, |this, cx| this.go_to(path, window, cx));
                Ok(())
            },
        );
    }

    pub(super) fn share_download_link(
        &self,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((client, bucket, _)) = self.upload_target() else {
            return;
        };
        let entity = cx.weak_entity();
        text_dialog(
            "Temporary download link",
            ("Link duration in minutes (1–1,440)", "60"),
            "60".into(),
            "Copy link",
            window,
            cx,
            move |value, _, cx| {
                let minutes = value
                    .trim()
                    .parse::<u64>()
                    .context("Enter a duration in minutes.")?;
                anyhow::ensure!(
                    (1..=1440).contains(&minutes),
                    "Choose a duration between 1 minute and 24 hours."
                );
                let (client, bucket, key) = (client.clone(), bucket.clone(), entry.key.clone());
                let job = worker(move || client.presign_download(&bucket, &key, minutes * 60));
                let entity = entity.clone();
                cx.spawn(async move |cx| {
                    let result = job
                        .await
                        .context("The storage request stopped.")
                        .and_then(|result| result);
                    let _ = entity.update(cx, |this, cx| {
                        match result {
                            Ok((url, expires)) => {
                                cx.write_to_clipboard(ClipboardItem::new_string(url));
                                if this.deleting() {
                                    return;
                                }
                                this.report(
                                    "Download link copied",
                                    format!(
                                        "Expires {}",
                                        expires
                                            .with_timezone(&chrono::Local)
                                            .format("%b %d at %H:%M")
                                    ),
                                    false,
                                );
                            }
                            Err(error) if !this.deleting() => this.report(
                                "Could not create download link",
                                error.to_string(),
                                true,
                            ),
                            Err(_) => return,
                        }
                        cx.notify();
                    });
                })
                .detach();
                Ok(())
            },
        );
    }

    pub(super) fn relocate_dialog(
        &mut self,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((client, bucket, prefix)) = self.upload_target().filter(|_| !self.transferring())
        else {
            return;
        };
        if entries.is_empty() || window.has_active_dialog(cx) {
            return;
        }
        let current = FolderPath {
            bucket: bucket.clone(),
            prefix,
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("s3://bucket/folder/")
                .default_value(current.to_string())
        });
        let field = input.clone();
        let choice = cx.new(|_| (false, Conflict::Skip));
        let error = cx.new(|_| String::new());
        let entity = cx.weak_entity();
        let pinned = self
            .pins
            .iter()
            .filter(|pin| {
                Some(&pin.connection) == self.active.as_ref() && pin.path.bucket == bucket
            })
            .map(|pin| pin.path.to_string())
            .collect::<Vec<_>>();
        let count = entries.len();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (moving, policy) = *choice.read(cx);
            let mode = choice.clone();
            let conflict = choice.clone();
            let name = field.clone();
            let error_entity = error.clone();
            let owner = entity.clone();
            let client = client.clone();
            let bucket = bucket.clone();
            let entries = entries.clone();
            dialog
                .confirm()
                .title("Copy or move items")
                .w(px(480.))
                .button_props(DialogButtonProps::default().ok_text(if moving {
                    "Move items"
                } else {
                    "Copy items"
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(format!(
                            "{count} selected {}",
                            if count == 1 { "item" } else { "items" }
                        ))
                        .child(Input::new(&field))
                        .children((!pinned.is_empty()).then(|| {
                            div().flex().flex_wrap().gap_1().children(
                                pinned.iter().enumerate().map(|(index, path)| {
                                    let field = field.clone();
                                    let path = path.clone();
                                    Button::new(("destination-pin", index))
                                        .small()
                                        .outline()
                                        .label(path.clone())
                                        .on_click(move |_, window, cx| {
                                            field.update(cx, |input, cx| {
                                                input.set_value(path.clone(), window, cx)
                                            });
                                        })
                                }),
                            )
                        }))
                        .child(div().flex().gap_2().children(
                            [(false, "Copy"), (true, "Move")].map(|(value, label)| {
                                let mode = mode.clone();
                                Button::new(label)
                                    .small()
                                    .outline()
                                    .selected(moving == value)
                                    .label(label)
                                    .on_click(move |_, _, cx| {
                                        mode.update(cx, |state, cx| {
                                            state.0 = value;
                                            cx.notify();
                                        })
                                    })
                            }),
                        ))
                        .child(
                            div().flex().gap_2().children(
                                [
                                    (Conflict::Skip, "Skip existing"),
                                    (Conflict::Replace, "Replace"),
                                    (Conflict::KeepBoth, "Keep both"),
                                ]
                                .map(|(value, label)| {
                                    let conflict = conflict.clone();
                                    Button::new(label)
                                        .small()
                                        .outline()
                                        .selected(policy == value)
                                        .label(label)
                                        .on_click(move |_, _, cx| {
                                            conflict.update(cx, |state, cx| {
                                                state.1 = value;
                                                cx.notify();
                                            })
                                        })
                                }),
                            ),
                        )
                        .child(
                            div()
                                .text_color(paint(cx, view::ERROR))
                                .child(error.read(cx).clone()),
                        ),
                )
                .on_ok(move |_, _, cx| {
                    let path = FolderPath::parse(&name.read(cx).value()).and_then(|path| {
                        anyhow::ensure!(
                            path.bucket == bucket,
                            "Choose a destination in the same bucket."
                        );
                        Ok(path)
                    });
                    match path {
                        Ok(destination) => {
                            let _ = owner.update(cx, |this, cx| {
                                let job = Relocation {
                                    entries: entries.clone(),
                                    destination,
                                    moving,
                                    conflict: policy,
                                };
                                this.run_relocation(client.clone(), bucket.clone(), job, cx);
                            });
                            true
                        }
                        Err(error) => {
                            error_entity.update(cx, |message, cx| {
                                *message = error.to_string();
                                cx.notify();
                            });
                            false
                        }
                    }
                })
        });
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn run_relocation(
        &mut self,
        client: Arc<S3>,
        bucket: String,
        job: Relocation,
        cx: &mut Context<Self>,
    ) {
        if self.transferring() {
            return;
        }
        self.transfer = Some(Transfer {
            title: "Working on selected items".into(),
            detail: String::new(),
            error: false,
            running: true,
        });
        cx.notify();
        let active = self.active.clone();
        let work_bucket = bucket.clone();
        let work = worker(move || client.relocate(&work_bucket, job));
        cx.spawn(async move |entity, cx| {
            let result = work
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("The storage request stopped.")));
            let _ = entity.update(cx, |this, cx| {
                match result {
                    Ok(report) => {
                        let mut detail = format!(
                            "{} completed · {} skipped",
                            report.completed, report.skipped
                        );
                        if !report.errors.is_empty() {
                            detail.push_str(&format!(
                                " · {} failed. {}",
                                report.errors.len(),
                                report.errors[0]
                            ));
                        }
                        this.report("Copy / move", detail, !report.errors.is_empty());
                    }
                    Err(error) => this.report("Could not copy or move", format!("{error:#}"), true),
                }
                if this.active == active && this.location.bucket.as_ref() == Some(&bucket) {
                    this.fetch(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn inspect_object(
        &mut self,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((client, bucket, _)) = self.upload_target() else {
            return;
        };
        if window.has_active_dialog(cx) {
            return;
        }
        let panel = cx.new(|_| InspectorData::default());
        let state = panel.clone();
        let key = entry.key.clone();
        let file_name = entry.name().to_owned();
        let entity = cx.weak_entity();
        let version_key = key.clone();
        let download_target = (client.clone(), bucket.clone(), String::new());
        let version_client = client.clone();
        let version_bucket = bucket.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let data = state.read(cx);
            let mut fields = div().flex().flex_col().gap_2();
            for (label, values) in [("Metadata", &data.metadata), ("Tags", &data.tags)] {
                fields = fields.child(div().font_weight(FontWeight::SEMIBOLD).child(label));
                match values {
                    Some(Ok(pairs)) if !pairs.is_empty() => {
                        fields = fields.children(pairs.iter().map(|(key, value)| {
                            div().text_size(px(12.)).child(format!("{key} · {value}"))
                        }));
                    }
                    Some(Ok(_)) => fields = fields.child("None"),
                    Some(Err(error)) => fields = fields.child(error.clone()),
                    None => fields = fields.child("Loading…"),
                }
            }
            fields = fields.child(
                div()
                    .mt_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Versions"),
            );
            for version in &data.versions {
                let owner = entity.clone();
                let target = download_target.clone();
                let entry = entry.clone();
                let id = version.version_id.clone();
                let size = version.size;
                fields = fields.child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(if version.deleted {
                                    "Delete marker"
                                } else if version.is_latest {
                                    "Current version"
                                } else {
                                    "Previous version"
                                })
                                .child(div().text_size(px(11.)).truncate().child(format!(
                                    "{} · {}",
                                    version.last_modified, version.version_id
                                ))),
                        )
                        .children((!version.deleted).then(|| {
                            Button::new(SharedString::from(format!("version-{id}")))
                                .outline()
                                .small()
                                .label("Download")
                                .on_click(move |_, _, cx| {
                                    let _ = owner.update(cx, |this, cx| {
                                        let mut entry = entry.clone();
                                        entry.size = size;
                                        this.download_version(
                                            entry,
                                            target.clone(),
                                            Some(id.clone()),
                                            cx,
                                        );
                                    });
                                })
                        })),
                );
            }
            if let Some(message) = &data.version_status {
                fields = fields.child(message.clone());
            }
            if let Some(cursor) = &data.next {
                let (state, client, bucket, key, cursor) = (
                    state.clone(),
                    version_client.clone(),
                    version_bucket.clone(),
                    version_key.clone(),
                    cursor.clone(),
                );
                fields = fields.child(
                    Button::new("more-versions")
                        .outline()
                        .small()
                        .label("Load more versions")
                        .on_click(move |_, _, cx| {
                            load_versions(
                                state.clone(),
                                client.clone(),
                                bucket.clone(),
                                key.clone(),
                                Some(cursor.clone()),
                                cx,
                            );
                        }),
                );
            }
            dialog.title(file_name.clone()).w(px(530.)).child(fields)
        });
        let info_client = client.clone();
        let info_bucket = bucket.clone();
        let info_key = key.clone();
        let work = worker(move || {
            (
                info_client
                    .object_info(&info_bucket, &info_key)
                    .map(|info| info.headers.into_iter().collect()),
                info_client
                    .object_tags(&info_bucket, &info_key)
                    .map(|tags| tags.into_iter().collect()),
            )
        });
        let info_state = panel.clone();
        cx.spawn(async move |_, cx| {
            if let Ok((info, tags)) = work.await {
                let _ = info_state.update(cx, |panel, cx| {
                    panel.metadata = Some(info.map_err(|error| error.to_string()));
                    panel.tags = Some(tags.map_err(|error| error.to_string()));
                    cx.notify();
                });
            }
        })
        .detach();
        load_versions(panel, client, bucket, key, None, cx);
    }
}

type MetadataRows = Option<Result<Vec<(String, String)>, String>>;

#[derive(Default)]
struct InspectorData {
    metadata: MetadataRows,
    tags: MetadataRows,
    versions: Vec<storage::ObjectVersion>,
    next: Option<VersionCursor>,
    version_status: Option<String>,
}

fn load_versions(
    panel: Entity<InspectorData>,
    client: Arc<S3>,
    bucket: String,
    key: String,
    cursor: Option<VersionCursor>,
    cx: &mut App,
) {
    panel.update(cx, |data, cx| {
        data.next = None;
        data.version_status = Some("Loading versions…".into());
        cx.notify();
    });
    let old = cursor.clone();
    let work = worker(move || client.object_versions(&bucket, &key, cursor.as_ref()));
    cx.spawn(async move |cx| {
        let result = work
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("The storage request stopped.")));
        let _ = panel.update(cx, |data, cx| {
            match result {
                Ok(VersionPage { items, next }) => {
                    data.versions.extend(items);
                    data.next = next;
                    data.version_status = data
                        .versions
                        .is_empty()
                        .then(|| "No versions returned.".into());
                }
                Err(error) => {
                    data.next = old;
                    data.version_status = Some(error.to_string());
                }
            }
            cx.notify();
        });
    })
    .detach();
}

fn text_dialog(
    title: &'static str,
    field: (&'static str, &'static str),
    value: String,
    action: &'static str,
    window: &mut Window,
    cx: &mut App,
    apply: impl Fn(&str, &mut Window, &mut App) -> Result<()> + 'static,
) {
    let (field_label, placeholder) = field;
    if window.has_active_dialog(cx) {
        return;
    }
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
    });
    let field = input.clone();
    let error = cx.new(|_| String::new());
    let apply = std::rc::Rc::new(apply);
    window.open_dialog(cx, move |dialog, _, cx| {
        let error_field = error.clone();
        let input = field.clone();
        let apply = apply.clone();
        dialog
            .confirm()
            .title(title)
            .w(px(440.))
            .button_props(DialogButtonProps::default().ok_text(action))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(field_label)
                    .child(Input::new(&field))
                    .child(
                        div()
                            .text_color(paint(cx, view::ERROR))
                            .child(error.read(cx).clone()),
                    ),
            )
            .on_ok(move |_, window, cx| {
                let value = input.read(cx).value();
                match apply(&value, window, cx) {
                    Ok(()) => true,
                    Err(error) => {
                        error_field.update(cx, |message, cx| {
                            *message = error.to_string();
                            cx.notify();
                        });
                        false
                    }
                }
            })
    });
    input.update(cx, |input, cx| input.focus(window, cx));
}
