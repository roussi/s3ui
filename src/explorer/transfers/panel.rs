use gpui::prelude::FluentBuilder;
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    tooltip::Tooltip,
};

use super::*;
use crate::explorer::view::{
    BLUE, CANVAS, ERROR, LINE, MUTED, SELECTED, SIDEBAR_PRESSED, WASH, button_label, bytes,
    explorer_button, icon, kit_icon,
};

const SUCCESS: u32 = 0x177454;

impl Explorer {
    pub(in crate::explorer) fn transfers_panel(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let queue = &self.file_transfers;
        if queue.rows.is_empty() {
            return None;
        }
        let rows: Vec<_> = queue.rows.iter().map(|row| (row, row.status())).collect();
        let queued = rows
            .iter()
            .filter(|(_, status)| matches!(status, FileStatus::Queued))
            .count();
        let finished = rows.iter().filter(|(_, status)| status.finished()).count();
        let active = rows.len() - queued - finished;
        let failed = rows
            .iter()
            .filter(|(_, status)| matches!(status, FileStatus::Failed(_)))
            .count();
        let summary = match (active, queued, failed) {
            (0, 0, 0) => format!("{finished} finished"),
            (0, 0, _) => format!("{failed} failed"),
            (_, 0, _) => format!("{active} active"),
            (0, _, _) => format!("{queued} queued"),
            _ => format!("{active} active · {queued} queued"),
        };

        let bottom = if self.form.is_some() {
            16.
        } else if self.transfer.is_some() {
            86.
        } else {
            46.
        };
        Some(
            div()
                .id("transfers-panel")
                .absolute()
                .right(px(16.))
                .bottom(px(bottom))
                .w(px(372.))
                .flex()
                .flex_col()
                .occlude()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(CANVAS))
                .shadow_md()
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_3()
                        .h(px(45.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("Transfers"))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(
                                            if failed > 0 && active == 0 && queued == 0 {
                                                ERROR
                                            } else {
                                                MUTED
                                            },
                                        ))
                                        .child(summary),
                                ),
                        )
                        .child(
                            Button::new("toggle-transfers")
                                .ghost()
                                .small()
                                .icon(kit_icon(if queue.expanded {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                }))
                                .tooltip(if queue.expanded {
                                    "Collapse transfers"
                                } else {
                                    "Expand transfers"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.file_transfers.expanded = !this.file_transfers.expanded;
                                    cx.notify();
                                })),
                        ),
                )
                .when(queue.expanded, |panel| {
                    panel
                        .child(
                            div()
                                .id("transfer-items")
                                .max_h(px(284.))
                                .overflow_y_scroll()
                                .track_scroll(&queue.scroll)
                                .children(
                                    rows.into_iter()
                                        .map(|(row, status)| self.transfer_row(row, status, cx)),
                                ),
                        )
                        .child(
                            div()
                                .bg(rgb(WASH))
                                .border_t_1()
                                .border_color(rgb(LINE))
                                .px_3()
                                .h(px(46.))
                                .flex()
                                .items_center()
                                .justify_end()
                                .when(active + queued + failed > 0, |footer| {
                                    footer.justify_between().child(
                                        div().text_size(px(11.)).text_color(rgb(MUTED)).child(
                                            if finished == 0 {
                                                "No finished transfers".to_owned()
                                            } else {
                                                format!("{finished} finished")
                                            },
                                        ),
                                    )
                                })
                                .child(
                                    explorer_button(
                                        "clear-finished-transfers",
                                        rgb(if finished == 0 { WASH } else { SELECTED }).into(),
                                        BLUE,
                                        SIDEBAR_PRESSED,
                                        0xcdddf6,
                                        cx,
                                    )
                                    .h(px(30.))
                                    .px_3()
                                    .child(button_label(
                                        "list-x",
                                        "Clear finished",
                                        if finished == 0 { MUTED } else { BLUE },
                                        FontWeight::SEMIBOLD,
                                    ))
                                    .tooltip("Remove finished entries from transfer history")
                                    .disabled(finished == 0)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.file_transfers
                                                .rows
                                                .retain(|row| !row.status().finished());
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                }),
        )
    }

    fn transfer_row(
        &self,
        row: &TransferRow,
        status: FileStatus,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = row.id.clone();
        let remote = row.remote.clone();
        let done = status.finished();
        let direction_icon = match row.direction {
            Direction::Upload => "arrow-up-from-line",
            Direction::Download => "arrow-down-to-line",
        };
        div()
            .id(id.clone())
            .flex()
            .items_start()
            .gap_3()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .size(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .bg(rgb(WASH))
                    .text_color(rgb(BLUE))
                    .child(icon(direction_icon, 15.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(20.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(row.name.clone()),
                            )
                            .when(done, |title| {
                                title.child(
                                    Button::new("remove-transfer")
                                        .ghost()
                                        .xsmall()
                                        .icon(kit_icon("x"))
                                        .tooltip("Remove from transfer history")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.file_transfers.rows.retain(|row| {
                                                row.id != id || !row.status().finished()
                                            });
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("transfer-path")
                            .text_size(px(11.))
                            .truncate()
                            .text_color(rgb(MUTED))
                            .child(row.remote.clone())
                            .tooltip(move |window, cx| {
                                Tooltip::new(remote.clone()).build(window, cx)
                            }),
                    )
                    .child(status_detail(row.direction, status)),
            )
    }
}

fn status_detail(direction: Direction, status: FileStatus) -> AnyElement {
    let (label, color, glyph) = match status {
        FileStatus::Queued => ("Queued".to_owned(), MUTED, None),
        FileStatus::Connecting => ("Connecting…".to_owned(), MUTED, None),
        FileStatus::Moving(TransferUpdate::Preparing { bytes, total }) => {
            return progress_bar("Preparing upload".into(), bytes, total).into_any_element();
        }
        FileStatus::Moving(TransferUpdate::Streaming {
            bytes: moved,
            total: Some(total),
        }) => {
            let label = if moved >= total {
                match direction {
                    Direction::Upload => "Waiting for S3".into(),
                    Direction::Download => "Saving file".into(),
                }
            } else {
                format!("{} / {}", bytes(moved), bytes(total))
            };
            return progress_bar(label, moved, total).into_any_element();
        }
        FileStatus::Moving(TransferUpdate::Streaming {
            bytes: moved,
            total: None,
        }) => (format!("{} transferred", bytes(moved)), BLUE, None),
        FileStatus::Finished(size) => (
            format!(
                "{} · {}",
                if direction == Direction::Upload {
                    "Uploaded"
                } else {
                    "Downloaded"
                },
                bytes(size)
            ),
            SUCCESS,
            Some("circle-check"),
        ),
        FileStatus::Failed(error) => {
            return div()
                .id("transfer-error")
                .flex()
                .items_center()
                .gap_1()
                .text_size(px(11.))
                .text_color(rgb(ERROR))
                .child(icon("circle-alert", 12.))
                .child(div().min_w_0().truncate().child(error.clone()))
                .tooltip(move |window, cx| Tooltip::new(error.clone()).build(window, cx))
                .into_any_element();
        }
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(11.))
        .text_color(rgb(color))
        .when_some(glyph, |d, glyph| d.child(icon(glyph, 12.)))
        .child(label)
        .into_any_element()
}

fn progress_bar(label: String, moved: u64, total: u64) -> Div {
    let fraction = if total == 0 {
        1.
    } else {
        (moved as f32 / total as f32).min(1.)
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .justify_between()
                .gap_2()
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .child(label)
                .child(format!("{:.0}%", fraction * 100.)),
        )
        .child(
            div()
                .w_full()
                .h(px(4.))
                .rounded_full()
                .bg(rgb(LINE))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(rgb(BLUE)),
                ),
        )
}
