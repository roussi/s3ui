use crate::theme::paint;

use gpui_component::{Sizable, input::Input};

use super::*;

#[derive(Default)]
pub(super) struct FindState {
    query: String,
    matches: Arc<[grid::Hit]>,
    current: usize,
    pending: bool,
    task: Option<Task<()>>,
}

impl Preview {
    pub(super) fn searchable(&self) -> bool {
        matches!(
            self.state,
            State::Text { .. } | State::Workbook(_) | State::Pdf(_)
        )
    }

    pub(super) fn update_find(&mut self, cx: &mut Context<Self>) {
        let input = self.find_input.read(cx).value();
        self.find = FindState {
            query: input.trim().to_lowercase(),
            ..FindState::default()
        };
        let query = self.find.query.as_str();
        if query.is_empty() {
            self.select_match(cx);
            return;
        }

        match &self.state {
            State::Workbook(grid) => {
                let (sheet, has_headers) = grid.searchable_sheet();
                self.search_async(
                    move |query| {
                        let headers =
                            sheet
                                .headers
                                .iter()
                                .enumerate()
                                .filter_map(|(column, value)| {
                                    (has_headers && contains(value, query)).then_some((0, column))
                                });
                        let cells = sheet.rows.iter().enumerate().flat_map(|(row, cells)| {
                            cells.iter().enumerate().filter_map(move |(column, value)| {
                                contains(value, query).then_some((row + 1, column))
                            })
                        });
                        headers.chain(cells).collect()
                    },
                    cx,
                );
            }
            State::Pdf(pdf) => {
                let source = pdf.source.clone();
                let pages = pdf.pages;
                self.search_async(
                    move |query| {
                        preview::find_pdf_pages(&source, query, pages)
                            .into_iter()
                            .map(|page| (page, 0))
                            .collect()
                    },
                    cx,
                );
            }
            State::Text { lines, .. } => {
                self.find.matches = lines
                    .iter()
                    .enumerate()
                    .filter_map(|(line, value)| contains(value, query).then_some((line, 0)))
                    .collect();
                self.select_match(cx);
            }
            _ => {}
        }
    }

    fn search_async(
        &mut self,
        search: impl FnOnce(&str) -> Arc<[grid::Hit]> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let query = self.find.query.clone();
        self.find.pending = true;
        self.select_match(cx);
        let delay = cx.background_executor().timer(Duration::from_millis(150));
        self.find.task = Some(cx.spawn(async move |entity, cx| {
            delay.await;
            let result = worker(move || search(&query)).await;
            let _ = entity.update(cx, |this, cx| {
                this.find.pending = false;
                this.find.matches = result.unwrap_or_default();
                this.select_match(cx);
            });
        }));
    }

    pub(super) fn step_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.find.matches.len();
        if count == 0 {
            return;
        }
        let current = self.find.current;
        self.find.current = if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        };
        self.select_match(cx);
    }

    fn select_match(&mut self, cx: &mut Context<Self>) {
        let selected = self.find.selected();
        match &self.state {
            State::Workbook(grid) => grid.set_matches(self.find.matches.clone(), selected, cx),
            State::Text { scroll, .. } => {
                if let Some((line, _)) = selected {
                    scroll.scroll_to(ListOffset {
                        item_ix: line,
                        offset_in_item: px(0.),
                    });
                }
            }
            State::Pdf(_) => {
                if let Some((page, _)) = selected {
                    self.go_to_page(page, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn render_find(&self, cx: &Context<Self>) -> Div {
        let count = self.find.matches.len();
        let status = if self.find.pending {
            "Searching…".into()
        } else if self.find.query.is_empty() {
            String::new()
        } else if count == 0 {
            if matches!(self.state, State::Pdf(_)) {
                "No text matches".into()
            } else {
                "No matches".into()
            }
        } else {
            match (&self.state, count) {
                (State::Pdf(_), 1) => "1 matching page".into(),
                (State::Text { .. }, 1) => "1 matching line".into(),
                (State::Pdf(_), _) => format!("{} of {count} pages", self.find.current + 1),
                (State::Text { .. }, _) => format!("{} of {count} lines", self.find.current + 1),
                _ => format!("{} of {count}", self.find.current + 1),
            }
        };
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .bg(paint(cx, CANVAS))
            .border_b_1()
            .border_color(paint(cx, LINE))
            .child(
                div().w(px(265.)).min_w_0().child(
                    Input::new(&self.find_input).small().cleanable(true).prefix(
                        div()
                            .text_color(paint(cx, MUTED))
                            .child(icon("search", 14.)),
                    ),
                ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .min_w(px(66.))
                    .text_color(paint(cx, MUTED))
                    .child(status),
            )
            .child(
                icon_button("previous-find-match", "chevron-up", "Previous match")
                    .disabled(count < 2)
                    .on_click(cx.listener(|this, _, _, cx| this.step_match(false, cx))),
            )
            .child(
                icon_button("next-find-match", "chevron-down", "Next match")
                    .disabled(count < 2)
                    .on_click(cx.listener(|this, _, _, cx| this.step_match(true, cx))),
            )
    }
}

impl FindState {
    pub(super) fn selected(&self) -> Option<grid::Hit> {
        self.matches.get(self.current).copied()
    }

    pub(super) fn matches(&self) -> Arc<[grid::Hit]> {
        self.matches.clone()
    }
}

fn contains(value: &str, query: &str) -> bool {
    if query.is_ascii() && value.is_ascii() {
        value
            .as_bytes()
            .windows(query.len())
            .any(|part| part.eq_ignore_ascii_case(query.as_bytes()))
    } else {
        value.to_lowercase().contains(query)
    }
}
