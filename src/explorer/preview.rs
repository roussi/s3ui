use crate::theme::{paint, primary_surface};

mod find;
mod grid;

use gpui::prelude::FluentBuilder;
use gpui_component::{Disableable, WindowExt, spinner::Spinner};

use super::{
    view::{
        BLUE, CANVAS, LINE, MUTED, SELECTED, SIDEBAR_PRESSED, TEXT, WASH, button_label, bytes,
        explorer_button, icon, icon_button,
    },
    *,
};
use crate::preview::{self, Content, Format, Picture};
use find::FindState;
use grid::Grid;

actions!(file_preview, [FindInFile, PreviousFile, NextFile]);

pub(super) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-f", FindInFile, Some("FilePreview")),
        KeyBinding::new("left", PreviousFile, Some("FilePreview && !Input")),
        KeyBinding::new("right", NextFile, Some("FilePreview && !Input")),
    ]);
}

const ZOOM_LEVELS: [u16; 5] = [75, 100, 125, 150, 200];
const FIT_WIDTH: usize = 1;
const HEADER_HEIGHT: Pixels = px(54.);

type Target = (Arc<S3>, String, String);

struct Preview {
    entry: Entry,
    target: Option<Target>,
    explorer: WeakEntity<Explorer>,
    state: State,
    task: Option<Task<()>>,
    scroll: ScrollHandle,
    zoom: usize,
    focus: FocusHandle,
    find_input: Entity<InputState>,
    _subscription: Subscription,
    find: FindState,
}

enum State {
    Loading,
    Unavailable(String),
    Image(Picture),
    Workbook(Grid),
    Pdf(Pdf),
    Text {
        lines: Arc<[SharedString]>,
        scroll: ListState,
        truncated: bool,
        extracted: bool,
    },
}

struct Pdf {
    source: Arc<[u8]>,
    page: usize,
    pages: usize,
    picture: Option<Picture>,
    page_error: Option<String>,
}

impl Explorer {
    pub(super) fn open_preview(&self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }

        let target = self.upload_target().filter(|_| !self.deleting());
        let explorer = cx.weak_entity();
        let preview = cx.new(|cx| Preview::new(entry, target, explorer, window, cx));
        let focus = preview.read(cx).focus.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            let viewport = window.viewport_size();
            let cleanup = preview.downgrade();
            dialog
                .w((viewport.width - px(36.)).clamp(px(1.), px(1000.)))
                .margin_top((viewport.height * 0.025).clamp(px(8.), px(24.)))
                .p_0()
                .gap_0()
                .bg(paint(cx, CANVAS))
                .border_color(paint(cx, LINE))
                .rounded(px(12.))
                .overflow_hidden()
                .close_button(false)
                .child(preview.clone())
                .on_close(move |_, _, cx| {
                    let _ = cleanup.update(cx, |preview, cx| preview.release_picture(cx));
                })
        });
        focus.focus(window);
    }
}

impl Preview {
    fn new(
        entry: Entry,
        target: Option<Target>,
        explorer: WeakEntity<Explorer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let find_input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in file"));
        let subscription = cx.subscribe(&find_input, |this, _, event, cx| match event {
            InputEvent::Change => this.update_find(cx),
            InputEvent::PressEnter { .. } => this.step_match(true, cx),
            _ => {}
        });
        let mut this = Self {
            entry,
            target,
            explorer,
            state: State::Loading,
            task: None,
            scroll: ScrollHandle::new(),
            zoom: FIT_WIDTH,
            focus: cx.focus_handle(),
            find_input,
            _subscription: subscription,
            find: FindState::default(),
        };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((client, bucket, _)) = self.target.clone() else {
            self.state =
                State::Unavailable("Select an object in a connected bucket to preview it.".into());
            return;
        };
        let Some(format) = Format::from_name(self.entry.name()) else {
            self.state = State::Unavailable("Download it to open it in a compatible app.".into());
            return;
        };
        let size = self.entry.size;
        let limit = format.limit();
        let oversized = size > limit as u64;
        if oversized && !format.allows_partial() {
            self.state = State::Unavailable(format!(
                "Files larger than {} can be downloaded for offline viewing.",
                bytes(limit as u64)
            ));
            return;
        }
        let key = self.entry.key.clone();
        let work = worker(move || {
            let data = client
                .read_preview(&bucket, &key, limit, oversized)
                .context("Couldn’t load the file from S3.")?;
            preview::decode(format, data)
        });
        self.task = Some(cx.spawn_in(window, async move |entity, cx| {
            let result = work
                .await
                .context("The preview stopped.")
                .and_then(|result| result);
            let _ = entity.update_in(cx, |this, window, cx| {
                this.state = match result {
                    Ok(Content::Pdf {
                        source,
                        pages,
                        first,
                    }) => State::Pdf(Pdf {
                        source,
                        pages,
                        page: 0,
                        picture: Some(first),
                        page_error: None,
                    }),
                    Ok(Content::Workbook(workbook)) => {
                        State::Workbook(Grid::new(workbook, window, cx))
                    }
                    Ok(Content::Image(picture)) => State::Image(picture),
                    Ok(Content::Text {
                        text,
                        truncated,
                        extracted,
                    }) => {
                        let lines: Arc<[_]> = if text.is_empty() {
                            vec!["This file is empty.".into()].into()
                        } else {
                            text.split('\n').map(SharedString::new).collect()
                        };
                        State::Text {
                            scroll: ListState::new(lines.len(), ListAlignment::Top, px(150.)),
                            lines,
                            truncated,
                            extracted,
                        }
                    }
                    Err(error) => State::Unavailable(error.to_string()),
                };
                cx.notify();
            });
        }));
    }

    fn step_file(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let key = self.entry.key.clone();
        let entry = self
            .explorer
            .update(cx, |explorer, cx| {
                let objects = explorer
                    .visible_entries(cx)
                    .into_iter()
                    .filter(|entry| entry.kind == Kind::Object)
                    .collect::<Vec<_>>();
                let index = objects.iter().position(|entry| entry.key == key)?;
                let index = if forward {
                    index + 1
                } else {
                    index.checked_sub(1)?
                };
                let entry = (*objects.get(index)?).clone();
                explorer.selected = Some((entry.kind, entry.key.clone()));
                cx.notify();
                Some(entry)
            })
            .ok()
            .flatten();
        if let Some(entry) = entry {
            self.task.take();
            self.release_picture(cx);
            self.entry = entry;
            self.state = State::Loading;
            self.find = FindState::default();
            self.find_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.scroll.set_offset(Point::default());
            self.zoom = FIT_WIDTH;
            self.load(window, cx);
            cx.notify();
        }
    }

    fn release_picture(&mut self, cx: &mut Context<Self>) {
        let picture = match &mut self.state {
            State::Image(picture) => Some(picture.image.clone()),
            State::Pdf(pdf) => pdf.picture.take().map(|picture| picture.image),
            _ => None,
        };
        if let Some(picture) = picture {
            cx.drop_image(picture, None);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_picture(cx);
        window.close_dialog(cx);
    }

    fn download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        let entry = self.entry.clone();
        self.close(window, cx);
        let _ = self
            .explorer
            .update(cx, |explorer, cx| explorer.download_from(entry, target, cx));
    }

    fn change_page(&mut self, forward: bool, cx: &mut Context<Self>) {
        let State::Pdf(pdf) = &mut self.state else {
            return;
        };
        let page = if forward {
            (pdf.page + 1).min(pdf.pages - 1)
        } else {
            pdf.page.saturating_sub(1)
        };
        self.go_to_page(page, cx);
    }

    fn go_to_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let State::Pdf(pdf) = &mut self.state else {
            return;
        };
        if page == pdf.page || page >= pdf.pages {
            return;
        }
        pdf.page = page;
        pdf.page_error = None;
        let source = pdf.source.clone();
        self.release_picture(cx);
        self.scroll.set_offset(Point::default());
        let work = worker(move || preview::pdf_page(&source, page));
        self.task = Some(cx.spawn(async move |entity, cx| {
            let result = work
                .await
                .context("The page preview stopped.")
                .and_then(|result| result);
            let _ = entity.update(cx, |this, cx| {
                if let State::Pdf(pdf) = &mut this.state
                    && pdf.page == page
                {
                    match result {
                        Ok((picture, _)) => pdf.picture = Some(picture),
                        Err(error) => pdf.page_error = Some(error.to_string()),
                    }
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn change_zoom(&mut self, zoom: usize, cx: &mut Context<Self>) {
        self.zoom = zoom;
        self.scroll.set_offset(Point::default());
        cx.notify();
    }

    fn download_button(&self, primary: bool, cx: &Context<Self>) -> gpui_component::button::Button {
        let text = if primary { CANVAS } else { BLUE };
        explorer_button(
            if primary {
                "download-from-fallback"
            } else {
                "download-from-preview"
            },
            if primary {
                primary_surface(cx)
            } else {
                paint(cx, SELECTED)
            }
            .into(),
            text,
            if primary { 0x204fb7 } else { SIDEBAR_PRESSED },
            if primary { 0x19439e } else { 0xcdddf6 },
            cx,
        )
        .h(px(32.))
        .px_3()
        .child(button_label(
            "arrow-down-to-line",
            if primary { "Download file" } else { "Download" },
            text,
            FontWeight::SEMIBOLD,
            cx,
        ))
        .on_click(cx.listener(|this, _, window, cx| this.download(window, cx)))
    }

    fn pdf_toolbar(&self, pdf: &Pdf, cx: &Context<Self>) -> Div {
        div()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .bg(paint(cx, CANVAS))
            .border_b_1()
            .border_color(paint(cx, LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        icon_button("preview-prev", "chevron-left", "Previous page")
                            .disabled(
                                pdf.page == 0
                                    || (pdf.picture.is_none() && pdf.page_error.is_none()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.change_page(false, cx))),
                    )
                    .child(div().text_size(px(12.)).child(format!(
                        "Page {} of {}",
                        pdf.page + 1,
                        pdf.pages
                    )))
                    .child(
                        icon_button("preview-next", "chevron-right", "Next page")
                            .disabled(
                                pdf.page + 1 >= pdf.pages
                                    || (pdf.picture.is_none() && pdf.page_error.is_none()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.change_page(true, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        icon_button("preview-zoom-out", "minus", "Zoom out")
                            .disabled(self.zoom == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.change_zoom(this.zoom.saturating_sub(1), cx)
                            })),
                    )
                    .child(
                        gpui_component::button::Button::new("preview-reset-zoom")
                            .label(format!("{}%", ZOOM_LEVELS[self.zoom]))
                            .tooltip("Fit to width")
                            .text_size(px(12.))
                            .on_click(
                                cx.listener(|this, _, _, cx| this.change_zoom(FIT_WIDTH, cx)),
                            ),
                    )
                    .child(
                        icon_button("preview-zoom-in", "plus", "Zoom in")
                            .disabled(self.zoom + 1 >= ZOOM_LEVELS.len())
                            .on_click(
                                cx.listener(|this, _, _, cx| this.change_zoom(this.zoom + 1, cx)),
                            ),
                    ),
            )
    }

    fn unavailable(&self, detail: &str, cx: &Context<Self>) -> Div {
        div()
            .size_full()
            .p_5()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(52.))
                    .rounded(px(12.))
                    .bg(paint(cx, SELECTED))
                    .text_color(paint(cx, BLUE))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("file", 25.)),
            )
            .child(
                div()
                    .mt_4()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Can’t preview this file"),
            )
            .child(
                div()
                    .mt_2()
                    .max_w(px(360.))
                    .text_center()
                    .text_color(paint(cx, MUTED))
                    .child(detail.to_owned()),
            )
            .when(self.target.is_some(), |view| {
                view.child(div().mt_5().child(self.download_button(true, cx)))
            })
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let height = (viewport.height * 0.86).min(px(900.));
        let width = (viewport.width - px(36.)).clamp(px(1.), px(1000.));
        let content = match &self.state {
            State::Loading => loading("Loading file preview…", cx).into_any_element(),
            State::Unavailable(detail) => self.unavailable(detail, cx).into_any_element(),
            State::Image(picture) => {
                let natural_width = px(picture.width as f32);
                let natural_height = px(picture.height as f32);
                let scale = ((width - px(48.)) / natural_width)
                    .min((height - HEADER_HEIGHT - px(48.)) / natural_height)
                    .clamp(0., 1.);
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(picture.image.clone())
                            .w(natural_width * scale)
                            .h(natural_height * scale)
                            .object_fit(ObjectFit::Contain),
                    )
                    .into_any_element()
            }
            State::Workbook(grid) => grid.render(cx).into_any_element(),
            State::Text {
                lines,
                scroll,
                truncated,
                extracted,
            } => {
                let note = match (extracted, truncated) {
                    (true, true) => Some("Text preview · First 64 KiB"),
                    (true, false) => Some("Text preview"),
                    (false, true) => Some("Showing the first 64 KiB"),
                    (false, false) => None,
                };
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .when_some(note, |view, note| {
                        view.child(
                            div()
                                .px_4()
                                .py_2()
                                .bg(paint(cx, CANVAS))
                                .border_b_1()
                                .border_color(paint(cx, LINE))
                                .text_size(px(12.))
                                .text_color(paint(cx, MUTED))
                                .child(note),
                        )
                    })
                    .child({
                        let lines = lines.clone();
                        let selected = self.find.selected();
                        let matches = self.find.matches();
                        let extracted = *extracted;
                        list(scroll.clone(), move |index, _, cx| {
                            div()
                                .px_4()
                                .w_full()
                                .bg(paint(cx, CANVAS))
                                .text_size(px(13.))
                                .min_h(px(21.))
                                .line_height(px(21.))
                                .when(!extracted, |line| line.font_family("Menlo"))
                                .when(matches.binary_search(&(index, 0)).is_ok(), |line| {
                                    line.bg(paint(
                                        cx,
                                        if selected == Some((index, 0)) {
                                            0xf8df9b
                                        } else {
                                            0xffefbf
                                        },
                                    ))
                                })
                                .child(lines[index].clone())
                                .into_any_element()
                        })
                        .flex_1()
                        .min_h_0()
                        .w_full()
                    })
                    .into_any_element()
            }
            State::Pdf(pdf) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.pdf_toolbar(pdf, cx))
                .child(div().flex_1().min_h_0().child(match &pdf.picture {
                    Some(picture) => {
                        let page_width = (width - px(48.)).clamp(px(1.), px(620.));
                        let page_width = page_width * f32::from(ZOOM_LEVELS[self.zoom]) / 100.;
                        let page_height = page_width * picture.height as f32 / picture.width as f32;
                        div()
                            .id("preview-pdf-scroll")
                            .size_full()
                            .overflow_scroll()
                            .track_scroll(&self.scroll)
                            .child(
                                div()
                                    .p_4()
                                    .w_full()
                                    .min_w(page_width + px(32.))
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .w(page_width)
                                            .h(page_height)
                                            .flex_shrink_0()
                                            .bg(paint(cx, CANVAS))
                                            .shadow_sm()
                                            .child(
                                                img(picture.image.clone())
                                                    .size_full()
                                                    .object_fit(ObjectFit::Contain),
                                            ),
                                    ),
                            )
                            .into_any_element()
                    }
                    None => match &pdf.page_error {
                        Some(detail) => self.unavailable(detail, cx).into_any_element(),
                        None => loading("Rendering page…", cx).into_any_element(),
                    },
                }))
                .into_any_element(),
        };

        div()
            .id("file-preview")
            .track_focus(&self.focus)
            .key_context("FilePreview")
            .on_action(
                cx.listener(|this, _: &PreviousFile, window, cx| this.step_file(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &NextFile, window, cx| this.step_file(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &FindInFile, window, cx| {
                if this.searchable() {
                    this.find_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
            }))
            .w_full()
            .h(height)
            .flex()
            .flex_col()
            .bg(paint(cx, WASH))
            .text_color(paint(cx, TEXT))
            .child(
                div()
                    .h(HEADER_HEIGHT)
                    .flex_shrink_0()
                    .px_4()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .border_b_1()
                    .border_color(paint(cx, LINE))
                    .bg(paint(cx, CANVAS))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_color(paint(cx, MUTED)).child(icon("file", 17.)))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.entry.name().to_owned()),
                            )
                            .when(width >= px(480.), |head| {
                                head.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.))
                                        .text_color(paint(cx, MUTED))
                                        .child(bytes(self.entry.size)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(
                                self.target.is_some()
                                    && !matches!(self.state, State::Unavailable(_)),
                                |header| header.child(self.download_button(false, cx)),
                            )
                            .child(icon_button("close-preview", "x", "Close preview").on_click(
                                cx.listener(|this, _, window, cx| this.close(window, cx)),
                            )),
                    ),
            )
            .when(self.searchable(), |root| root.child(self.render_find(cx)))
            .child(div().flex_1().min_h_0().overflow_hidden().child(content))
    }
}

fn loading(message: &'static str, cx: &App) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .text_color(paint(cx, MUTED))
        .child(Spinner::new())
        .child(message)
}
