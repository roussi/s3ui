use crate::theme::paint;

use gpui_component::{WindowExt, dialog::DialogButtonProps, input::Input};

use super::{view::ERROR, *};
use crate::storage::ObjectEdit;

impl Explorer {
    pub(super) fn edit_object(
        &mut self,
        entry: Option<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((client, bucket, prefix)) = self.upload_target().filter(|_| !self.deleting())
        else {
            return;
        };
        let rename = entry.is_some();
        if window.has_active_dialog(cx) || (rename && self.transferring()) {
            return;
        }
        let (title, placeholder, action, running, done) =
            match entry.as_ref().map(|entry| entry.kind) {
                Some(Kind::Prefix) => (
                    "Rename folder",
                    "Folder name",
                    "Rename",
                    "Renaming folder",
                    "Folder renamed",
                ),
                Some(_) => (
                    "Rename file",
                    "File name",
                    "Rename",
                    "Renaming file",
                    "File renamed",
                ),
                None => (
                    "New folder",
                    "Folder name",
                    "Create folder",
                    "Creating folder",
                    "Folder created",
                ),
            };
        let initial_name = entry
            .as_ref()
            .map(Entry::name)
            .unwrap_or_default()
            .to_owned();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(initial_name)
        });
        let dialog_input = input.clone();
        let error = cx.new(|_| None::<String>);
        let explorer = cx.weak_entity();
        let active = self.active.clone();
        let location = self.location.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let input = dialog_input.clone();
            let validation = error.clone();
            let entry = entry.clone();
            let (client, bucket, prefix) = (client.clone(), bucket.clone(), prefix.clone());
            let (explorer, active, location) = (explorer.clone(), active.clone(), location.clone());
            dialog
                .confirm()
                .title(title)
                .w(px(416.))
                .button_props(DialogButtonProps::default().ok_text(action))
                .child(Input::new(&dialog_input))
                .children(error.read(cx).as_ref().map(|message| {
                    div()
                        .mt_2()
                        .text_size(px(13.))
                        .text_color(paint(cx, ERROR))
                        .child(message.clone())
                }))
                .on_ok(move |_, _, cx| {
                    let name = input.read(cx).value();
                    let edit = match &entry {
                        Some(entry) if entry.kind == Kind::Prefix => {
                            ObjectEdit::rename_folder(&entry.key, &name)
                        }
                        Some(entry) => ObjectEdit::rename(&entry.key, &name),
                        None => ObjectEdit::folder(&prefix, &name),
                    };
                    let edit = match edit {
                        Ok(edit) => edit,
                        Err(error) => {
                            validation.update(cx, |message, cx| {
                                *message = Some(error.to_string());
                                cx.notify();
                            });
                            return false;
                        }
                    };
                    let _ = explorer.update(cx, |this, cx| {
                        if this.active == active
                            && this.location == location
                            && !this.deleting()
                            && !(rename && this.transferring())
                        {
                            this.run_object_edit(
                                edit,
                                client.clone(),
                                bucket.clone(),
                                running,
                                done,
                                cx,
                            );
                        }
                    });
                    true
                })
        });
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn run_object_edit(
        &mut self,
        edit: ObjectEdit,
        client: Arc<S3>,
        bucket: String,
        running: &'static str,
        done: &'static str,
        cx: &mut Context<Self>,
    ) {
        let active = self.active.clone();
        let location = self.location.clone();
        self.transfer = Some(Transfer {
            title: running.into(),
            detail: String::new(),
            error: false,
            running: true,
        });
        cx.notify();
        let job = worker(move || edit.apply(&client, &bucket));
        cx.spawn(async move |entity, cx| {
            let result = job
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("The storage request stopped.")));
            let _ = entity.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.report(done, String::new(), false),
                    Err(error) => this.report(
                        "Could not complete the operation",
                        format!("{error:#}"),
                        true,
                    ),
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
