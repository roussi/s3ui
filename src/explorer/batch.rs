use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui_component::WindowExt;

use super::view::{
    CANVAS, ERROR, LINE, MUTED, SIDEBAR_HOVER, SIDEBAR_PRESSED, TEXT, WASH, button_label,
    explorer_button, icon, side_label,
};

use super::*;

impl Explorer {
    pub(super) fn toggle_file(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.checked_files.remove(key) {
            self.checked_files.insert(key.into());
        }
        cx.notify();
    }

    pub(super) fn select_visible_files(&mut self, toggle: bool, cx: &mut Context<Self>) {
        let keys: HashSet<_> = self
            .visible_entries(cx)
            .into_iter()
            .filter(|entry| entry.kind == Kind::Object)
            .map(|entry| entry.key.clone())
            .collect();
        if toggle && keys == self.checked_files {
            self.checked_files.clear();
        } else {
            self.checked_files = keys;
        }
        cx.notify();
    }

    fn checked_entries(&self, cx: &App) -> Vec<Entry> {
        self.visible_entries(cx)
            .into_iter()
            .filter(|entry| entry.kind == Kind::Object && self.checked_files.contains(&entry.key))
            .cloned()
            .collect()
    }

    pub(super) fn download_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.checked_entries(cx);
        match entries.as_slice() {
            [] => self.download(window, cx),
            [entry] => self.download_one(entry.clone(), cx),
            _ => self.pick_batch_download(entries, cx),
        }
    }

    fn pick_batch_download(&mut self, entries: Vec<Entry>, cx: &mut Context<Self>) {
        let Some((client, bucket, _)) = self.upload_target().filter(|_| !self.transferring())
        else {
            return;
        };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Download here".into()),
        });
        cx.spawn(async move |entity, cx| {
            let result = picker.await;
            let _ = entity.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) if !this.transferring() => {
                    if let Some(directory) = paths.into_iter().next() {
                        this.run_batch(
                            entries,
                            Batch::Download {
                                directory,
                                client,
                                bucket,
                            },
                            cx,
                        );
                    }
                }
                Ok(Err(error)) => {
                    this.report("Could not choose a destination", error.to_string(), true);
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    pub(super) fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((client, bucket, prefix)) = self.upload_target().filter(|_| !self.transferring())
        else {
            return;
        };
        let entries = self.checked_entries(cx);
        let count = entries.len();
        if count == 0 || window.has_active_dialog(cx) {
            return;
        }
        let target = if count == 1 { &entries[0].key } else { &prefix };
        let location = format!("s3://{bucket}/{target}");
        let preview: Vec<_> = entries
            .iter()
            .take(3)
            .map(|entry| entry.name().to_owned())
            .collect();
        let delete_label = if count == 1 {
            "Delete file".into()
        } else {
            format!("Delete {count} files")
        };
        let active = self.active.clone();
        let folder = self.location.clone();
        let entity = cx.weak_entity();
        let delete = Rc::new(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            window.close_dialog(cx);
            let _ = entity.update(cx, |this, cx| {
                if !this.transferring() && this.active == active && this.location == folder {
                    this.run_batch(
                        entries.clone(),
                        Batch::Delete {
                            client: client.clone(),
                            bucket: bucket.clone(),
                        },
                        cx,
                    );
                }
            });
        });
        window.open_dialog(cx, move |dialog, _, _| {
            let delete = delete.clone();
            let delete_label = delete_label.clone();
            dialog
                .confirm()
                .w(px(440.))
                .title(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .size(px(34.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(8.))
                                .bg(rgb(0xfcecef))
                                .text_color(rgb(ERROR))
                                .child(icon("trash", 17.)),
                        )
                        .child(div().text_size(px(17.)).child(format!("{delete_label}?"))),
                )
                .child(delete_details(&location, &preview, count))
                .footer(move |_, _, _, cx| {
                    let delete = delete.clone();
                    vec![
                        explorer_button(
                            "cancel-delete-files",
                            rgb(CANVAS).into(),
                            TEXT,
                            SIDEBAR_HOVER,
                            SIDEBAR_PRESSED,
                            cx,
                        )
                        .border_color(rgb(LINE))
                        .h(px(34.))
                        .px_3()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(TEXT))
                                .child("Cancel"),
                        )
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                        explorer_button(
                            "confirm-delete-files",
                            rgb(ERROR).into(),
                            CANVAS,
                            0x8e2638,
                            0x791b2b,
                            cx,
                        )
                        .h(px(34.))
                        .px_3()
                        .child(button_label(
                            "trash",
                            delete_label.clone(),
                            CANVAS,
                            FontWeight::SEMIBOLD,
                        ))
                        .on_click(move |event, window, cx| delete(event, window, cx)),
                    ]
                })
        });
    }

    fn run_batch(&mut self, entries: Vec<Entry>, operation: Batch, cx: &mut Context<Self>) {
        let active = self.active.clone();
        let location = self.location.clone();
        let count = entries.len();
        let action = operation.action();
        let refresh = matches!(operation, Batch::Delete { .. });
        self.transfer = Some(Transfer {
            title: action.0.into(),
            detail: format!("{count} {}", if count == 1 { "file" } else { "files" }),
            error: false,
            running: true,
        });
        cx.notify();
        let job = worker(move || {
            let mut completed = 0;
            let mut first_error = None;
            for entry in &entries {
                match operation.apply(entry) {
                    Ok(()) => completed += 1,
                    Err(error) => {
                        first_error.get_or_insert_with(|| format!("{} · {error:#}", entry.name()));
                    }
                }
            }
            (completed, first_error)
        });
        cx.spawn(async move |entity, cx| {
            let (completed, error) = job
                .await
                .unwrap_or((0, Some("The operation stopped.".into())));
            let _ = entity.update(cx, |this, cx| {
                let failed = error.is_some();
                this.report(
                    format!("{completed} of {count} {}", action.1),
                    error.unwrap_or_default(),
                    failed,
                );
                if refresh && this.active == active && this.location == location {
                    this.fetch(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn delete_details(location: &str, preview: &[String], count: usize) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .text_size(px(13.))
                .text_color(rgb(MUTED))
                .child("Recovery depends on the bucket’s versioning settings."),
        )
        .child(
            div()
                .rounded(px(8.))
                .bg(rgb(WASH))
                .px_3()
                .py_2()
                .flex()
                .flex_col()
                .gap_1()
                .child(side_label(if count == 1 {
                    "S3 object"
                } else {
                    "S3 location"
                }))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_size(px(12.))
                        .child(location.to_owned()),
                )
                .when(count > 1, |details| {
                    details.child(
                        div()
                            .border_t_1()
                            .border_color(rgb(LINE))
                            .mt_1()
                            .pt_2()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(preview.iter().enumerate().map(|(index, name)| {
                                let label = name.clone();
                                div()
                                    .id(("delete-preview", index))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(px(12.))
                                    .child(icon("file", 13.).text_color(rgb(MUTED)))
                                    .child(div().min_w_0().truncate().child(name.clone()))
                                    .tooltip(move |window, cx| {
                                        gpui_component::tooltip::Tooltip::new(label.clone())
                                            .build(window, cx)
                                    })
                            }))
                            .when(count > preview.len(), |list| {
                                list.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(MUTED))
                                        .child(format!("+ {} more", count - preview.len())),
                                )
                            }),
                    )
                }),
        )
}

enum Batch {
    Download {
        directory: PathBuf,
        client: Arc<S3>,
        bucket: String,
    },
    Delete {
        client: Arc<S3>,
        bucket: String,
    },
}

impl Batch {
    fn action(&self) -> (&'static str, &'static str) {
        match self {
            Self::Download { .. } => ("Downloading files", "downloaded"),
            Self::Delete { .. } => ("Deleting files", "deleted"),
        }
    }

    fn apply(&self, entry: &Entry) -> Result<()> {
        match self {
            Self::Download {
                directory,
                client,
                bucket,
            } => {
                let destination = directory.join(local_filename(entry.name()));
                client.download_new(bucket, &entry.key, &destination)
            }
            Self::Delete { client, bucket } => client.delete_object(bucket, &entry.key),
        }
    }
}
