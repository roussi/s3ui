use crate::theme::{danger_surface, paint};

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

    pub(super) fn checked_entries(&self, cx: &App) -> Vec<Entry> {
        self.visible_entries(cx)
            .into_iter()
            .filter(|entry| entry.kind == Kind::Object && self.checked_files.contains(&entry.key))
            .cloned()
            .collect()
    }

    pub(super) fn download_selection(&mut self, cx: &mut Context<Self>) {
        let entries = self.checked_entries(cx);
        if entries.len() > 1 {
            self.pick_batch_download(entries, cx);
        }
    }

    fn pick_batch_download(&mut self, entries: Vec<Entry>, cx: &mut Context<Self>) {
        let Some(target) = self.upload_target().filter(|_| !self.deleting()) else {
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
                Ok(Ok(Some(paths))) if !this.deleting() => {
                    if let Some(directory) = paths.into_iter().next() {
                        let jobs = entries
                            .into_iter()
                            .map(|entry| {
                                let name = entry.name().to_owned();
                                let destination = directory.join(local_filename(&name));
                                FileJob::Download {
                                    key: entry.key,
                                    name,
                                    destination,
                                    overwrite: false,
                                    size: entry.size,
                                    version: None,
                                }
                            })
                            .collect();
                        this.start_file_transfers(jobs, target, cx);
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

    pub(super) fn download_folder(&mut self, entry: Entry, cx: &mut Context<Self>) {
        let Some(target) = self.upload_target().filter(|_| !self.deleting()) else {
            return;
        };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Download folder here".into()),
        });
        let (client, bucket, _) = target.clone();
        cx.spawn(async move |entity, cx| {
            let prepare = async {
                let Some(directory) = picker.await??.and_then(|paths| paths.into_iter().next())
                else {
                    return Ok(None);
                };
                worker(move || -> Result<_> {
                    let entries = client.folder_download(&bucket, &entry.key, None)?;
                    let root = directory.join(entry.name());
                    std::fs::create_dir(&root).with_context(|| {
                        format!(
                            "Could not create {}. Choose a destination without this folder.",
                            root.display()
                        )
                    })?;
                    let mut jobs = Vec::new();
                    for (entry, relative) in entries {
                        let destination = directory.join(&relative);
                        if relative.ends_with('/') {
                            std::fs::create_dir_all(&destination)?;
                            continue;
                        }
                        if let Some(parent) = destination.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        jobs.push(FileJob::Download {
                            name: relative,
                            key: entry.key,
                            destination,
                            overwrite: false,
                            size: entry.size,
                            version: None,
                        });
                    }
                    Ok(Some(jobs))
                })
                .await?
            }
            .await;
            let _ = entity.update(cx, |this, cx| {
                match prepare {
                    Ok(Some(jobs)) if jobs.is_empty() => this.report(
                        "Folder created",
                        "This folder has no files to download.".into(),
                        false,
                    ),
                    Ok(Some(jobs)) => this.start_file_transfers(jobs, target, cx),
                    Ok(None) => (),
                    Err(error) => {
                        this.report("Could not prepare folder download", error.to_string(), true)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn confirm_delete(
        &mut self,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((client, bucket, prefix)) = self.upload_target().filter(|_| !self.transferring())
        else {
            return;
        };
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
        let folder_delete = count == 1 && entries[0].kind == Kind::Prefix;
        let delete_label = if folder_delete {
            "Delete folder".into()
        } else if count == 1 {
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
                    this.delete_files(entries.clone(), client.clone(), bucket.clone(), cx);
                }
            });
        });
        window.open_dialog(cx, move |dialog, _, cx| {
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
                                .bg(paint(cx, 0xfcecef))
                                .text_color(paint(cx, ERROR))
                                .child(icon("trash", 17.)),
                        )
                        .child(div().text_size(px(17.)).child(format!("{delete_label}?"))),
                )
                .child(delete_details(
                    &location,
                    &preview,
                    count,
                    folder_delete,
                    cx,
                ))
                .footer(move |_, _, _, cx| {
                    let delete = delete.clone();
                    vec![
                        explorer_button(
                            "cancel-delete-files",
                            paint(cx, CANVAS).into(),
                            TEXT,
                            SIDEBAR_HOVER,
                            SIDEBAR_PRESSED,
                            cx,
                        )
                        .border_color(paint(cx, LINE))
                        .h(px(34.))
                        .px_3()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(paint(cx, TEXT))
                                .child("Cancel"),
                        )
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                        explorer_button(
                            "confirm-delete-files",
                            danger_surface(cx).into(),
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
                            cx,
                        ))
                        .on_click(move |event, window, cx| delete(event, window, cx)),
                    ]
                })
        });
    }

    fn delete_files(
        &mut self,
        entries: Vec<Entry>,
        client: Arc<S3>,
        bucket: String,
        cx: &mut Context<Self>,
    ) {
        let active = self.active.clone();
        let location = self.location.clone();
        let count = entries.len();
        let folder = count == 1 && entries[0].kind == Kind::Prefix;
        self.transfer = Some(Transfer {
            title: if folder {
                "Deleting folder"
            } else {
                "Deleting files"
            }
            .into(),
            detail: if folder {
                entries[0].name().to_owned()
            } else {
                format!("{count} {}", if count == 1 { "file" } else { "files" })
            },
            error: false,
            running: true,
        });
        cx.notify();
        let job = worker(move || -> Result<_> {
            if folder {
                let report = client.delete_folder(&bucket, &entries[0].key)?;
                return Ok((
                    report.deleted,
                    report.deleted + report.failed,
                    report.first_error,
                ));
            }
            let mut completed = 0;
            let mut first_error = None;
            for entry in &entries {
                match client.delete_object(&bucket, &entry.key) {
                    Ok(()) => completed += 1,
                    Err(error) => {
                        first_error.get_or_insert_with(|| format!("{} · {error:#}", entry.name()));
                    }
                }
            }
            Ok((completed, count, first_error))
        });
        cx.spawn(async move |entity, cx| {
            let result = job
                .await
                .context("The operation stopped.")
                .and_then(|result| result);
            let _ = entity.update(cx, |this, cx| {
                match result {
                    Ok((completed, count, error)) => {
                        let title = if folder && error.is_none() {
                            "Folder deleted".into()
                        } else {
                            format!("{completed} of {count} deleted")
                        };
                        let failed = error.is_some();
                        this.report(title, error.unwrap_or_default(), failed);
                    }
                    Err(error) => {
                        this.report("Could not complete deletion", error.to_string(), true)
                    }
                }
                if this.active == active && this.location == location {
                    this.fetch(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn delete_details(location: &str, preview: &[String], count: usize, folder: bool, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .text_size(px(13.))
                .text_color(paint(cx, MUTED))
                .child(if folder {
                    "This removes the folder and all objects in it, including subfolders. Recovery depends on the bucket’s versioning settings."
                } else {
                    "Recovery depends on the bucket’s versioning settings."
                }),
        )
        .child(
            div()
                .rounded(px(8.))
                .bg(paint(cx, WASH))
                .px_3()
                .py_2()
                .flex()
                .flex_col()
                .gap_1()
                .child(side_label(
                    if folder {
                        "S3 folder"
                    } else if count == 1 {
                        "S3 object"
                    } else {
                        "S3 location"
                    },
                    cx,
                ))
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
                            .border_color(paint(cx, LINE))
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
                                    .child(icon("file", 13.).text_color(paint(cx, MUTED)))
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
                                        .text_color(paint(cx, MUTED))
                                        .child(format!("+ {} more", count - preview.len())),
                                )
                            }),
                    )
                }),
        )
}
