use crate::theme::paint;

use gpui_component::{
    Sizable,
    table::{Column, Table, TableDelegate, TableState},
    tooltip::Tooltip,
};

use super::*;

pub(super) type Hit = (usize, usize);

pub(super) struct Grid {
    sheets: Vec<Arc<preview::Sheet>>,
    active: usize,
    excel: bool,
    more_sheets: bool,
    table: Entity<TableState<Cells>>,
}

impl Grid {
    pub(super) fn new(workbook: preview::Workbook, window: &mut Window, cx: &mut App) -> Self {
        let sheets: Vec<_> = workbook.sheets.into_iter().map(Arc::new).collect();
        let data = sheets[0].clone();
        Self {
            sheets,
            active: 0,
            excel: workbook.excel,
            more_sheets: workbook.more_sheets,
            table: cx.new(|cx| TableState::new(Cells::new(data), window, cx)),
        }
    }

    pub(super) fn sheet(&self) -> &preview::Sheet {
        &self.sheets[self.active]
    }

    pub(super) fn searchable_sheet(&self) -> (Arc<preview::Sheet>, bool) {
        (self.sheets[self.active].clone(), !self.excel)
    }

    pub(super) fn select(&mut self, index: usize, window: &mut Window, cx: &mut App) -> bool {
        if self.active == index {
            return false;
        }
        self.active = index;
        self.table =
            cx.new(|cx| TableState::new(Cells::new(self.sheets[index].clone()), window, cx));
        true
    }

    pub(super) fn set_matches(&self, results: Arc<[Hit]>, selected: Option<Hit>, cx: &mut App) {
        self.table.update(cx, |table, cx| {
            let cells = table.delegate_mut();
            cells.results = results;
            cells.selected = selected;
            if let Some((row, column)) = selected {
                table.scroll_to_row(row.saturating_sub(1), cx);
                table.scroll_to_col(column + 1, cx);
            }
            cx.notify();
        });
    }

    pub(super) fn render(&self, cx: &Context<Preview>) -> impl IntoElement {
        let sheet = self.sheet();
        let summary = format!(
            "{}{} rows · {} columns",
            if sheet.truncated { "Preview of " } else { "" },
            sheet.rows.len(),
            sheet.headers.len()
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(paint(cx, CANVAS))
                    .child(Table::new(&self.table).small().bordered(false).stripe(true)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .h(px(36.))
                    .px_3()
                    .bg(paint(cx, CANVAS))
                    .border_t_1()
                    .border_color(paint(cx, LINE))
                    .child(
                        div()
                            .id("preview-sheets")
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .overflow_x_scroll()
                            .when(self.excel, |tabs| {
                                tabs.children(self.sheets.iter().enumerate().map(
                                    |(index, sheet)| {
                                        let active = index == self.active;
                                        let name = sheet.name.clone();
                                        let text = if active { BLUE } else { MUTED };
                                        explorer_button(
                                            ("preview-sheet", index),
                                            paint(cx, if active { SELECTED } else { CANVAS })
                                                .into(),
                                            text,
                                            SELECTED,
                                            SIDEBAR_PRESSED,
                                            cx,
                                        )
                                        .flex_shrink_0()
                                        .h(px(26.))
                                        .px_2()
                                        .child(
                                            div()
                                                .truncate()
                                                .max_w(px(155.))
                                                .text_size(px(12.))
                                                .font_weight(if active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .child(name.clone()),
                                        )
                                        .tooltip(name)
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                if let State::Workbook(grid) = &mut this.state
                                                    && grid.select(index, window, cx)
                                                {
                                                    this.update_find(cx);
                                                }
                                            }),
                                        )
                                    },
                                ))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .flex_shrink_0()
                            .text_color(paint(cx, MUTED))
                            .child(if self.more_sheets {
                                format!("{summary} · Limited worksheets")
                            } else {
                                summary
                            }),
                    ),
            )
    }
}

struct Cells {
    data: Arc<preview::Sheet>,
    columns: Vec<Column>,
    results: Arc<[Hit]>,
    selected: Option<Hit>,
}

impl Cells {
    fn new(data: Arc<preview::Sheet>) -> Self {
        let mut columns = vec![
            Column::new("row-number", "#")
                .width(px(62.))
                .fixed_left()
                .text_right(),
        ];
        columns.extend(data.headers.iter().enumerate().map(|(index, name)| {
            let sample = data
                .rows
                .iter()
                .take(40)
                .filter_map(|row| row.get(index))
                .map(|cell| cell.chars().take(28).count())
                .max()
                .unwrap_or(0);
            let width =
                (sample.max(name.chars().take(32).count()) as f32 * 7. + 24.).clamp(105., 245.);
            Column::new(format!("cell-{index}"), name.clone()).width(px(width))
        }));
        Self {
            data,
            columns,
            results: Arc::default(),
            selected: None,
        }
    }

    fn highlight(&self, cell: Div, position: Hit, cx: &App) -> Div {
        if self.selected == Some(position) {
            cell.bg(paint(cx, 0xf8df9b))
                .text_color(paint(cx, TEXT))
                .font_weight(FontWeight::SEMIBOLD)
        } else if self.results.binary_search(&position).is_ok() {
            cell.bg(paint(cx, 0xffefbf)).text_color(paint(cx, TEXT))
        } else {
            cell
        }
    }
}

impl TableDelegate for Cells {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.data.rows.len()
    }

    fn column(&self, index: usize, _: &App) -> &Column {
        &self.columns[index]
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(paint(cx, MUTED))
            .child("No rows to display")
    }

    fn render_th(
        &mut self,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let name = self.columns[column].name.clone();
        let label = div()
            .truncate()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(paint(cx, MUTED));
        label
            .when_some(column.checked_sub(1), |label, index| {
                self.highlight(label, (0, index), cx)
            })
            .id(("preview-column-name", column))
            .child(name.clone())
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let cell = div().text_size(px(12.)).truncate();
        if column == 0 {
            return cell
                .text_color(paint(cx, MUTED))
                .child((row + 1).to_string())
                .into_any_element();
        }
        let position = (row + 1, column - 1);
        let value = self.data.rows[row]
            .get(column - 1)
            .cloned()
            .map(SharedString::new)
            .unwrap_or_default();
        self.highlight(cell, position, cx)
            .id(("preview-cell", column))
            .child(value.clone())
            .when(!value.is_empty(), |cell| {
                cell.tooltip(move |window, cx| Tooltip::new(value.clone()).build(window, cx))
            })
            .into_any_element()
    }
}
