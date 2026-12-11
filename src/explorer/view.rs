use gpui_component::{
    Disableable, Icon, Root, Sizable, WindowExt,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    checkbox::Checkbox,
    input::Input,
};

use gpui::prelude::FluentBuilder;

use crate::HEADER_HEIGHT;

use super::*;

pub(super) const TEXT: u32 = 0x18263b;
pub(super) const MUTED: u32 = 0x596a81;
pub(super) const LINE: u32 = 0xe0e7f0;
const SIDE: u32 = 0xf3f6fa;
pub(super) const CANVAS: u32 = 0xffffff;
pub(super) const WASH: u32 = 0xf8fafd;
pub(super) const BLUE: u32 = 0x285cce;
pub(super) const SELECTED: u32 = 0xe8f0ff;
pub(super) const ERROR: u32 = 0xa33445;
pub(super) const SIDEBAR_HOVER: u32 = 0xe9eff7;
pub(super) const SIDEBAR_PRESSED: u32 = 0xdce7f5;
const DISABLED_TEXT: u32 = 0x65758b;
const BLUE_HOVER: u32 = 0x204fb7;
const BLUE_PRESSED: u32 = 0x19439e;
const CONTROL_RADIUS: f32 = 7.;
const SIDEBAR_TOGGLE_SIZE: f32 = 28.;
const SIDEBAR_TOGGLE_MARGIN: f32 = 12.;
const MACOS_TRAFFIC_LIGHTS_WIDTH: f32 = 88.;
const SIDEBAR_TRANSITION_DURATION: Duration = Duration::from_millis(220);
const PIN_ROW_HEIGHT: f32 = 42.;
const MAX_PIN_LIST_HEIGHT: f32 = 240.;
const ACTIONS_COLUMN_WIDTH: f32 = 88.;

fn inspector_width(compact: bool) -> f32 {
    if compact { 190. } else { 232. }
}

fn sidebar_disclosure_progress(
    open: bool,
    transition: Option<&SidebarTransition>,
    now: Instant,
) -> (f32, bool) {
    let target = if open { 1. } else { 0. };
    if let Some(transition) = transition {
        let elapsed = now.duration_since(transition.started);
        if elapsed < SIDEBAR_TRANSITION_DURATION {
            let progress =
                ease_in_out(elapsed.as_secs_f32() / SIDEBAR_TRANSITION_DURATION.as_secs_f32());
            return (
                transition.from + (target - transition.from) * progress,
                true,
            );
        }
    }
    (target, false)
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = window.viewport_size().width < px(1000.);
        let blocked = self.form.as_ref().is_some_and(|form| form.saving);
        let now = Instant::now();
        let (sidebar_progress, sidebar_animating) =
            sidebar_disclosure_progress(self.sidebar_open, self.sidebar_transition.as_ref(), now);
        let (pins_progress, pins_animating) =
            sidebar_disclosure_progress(self.pins_expanded, self.pins_transition.as_ref(), now);
        if sidebar_animating || pins_animating {
            window.request_animation_frame();
        }
        if !sidebar_animating {
            self.sidebar_transition = None;
        }
        if !pins_animating {
            self.pins_transition = None;
        }
        let max_pin_height =
            MAX_PIN_LIST_HEIGHT.min(f32::from(window.viewport_size().height) * 0.35);
        let sidebar_width = if compact { 192. } else { 228. };
        let visible_sidebar_width = sidebar_width * sidebar_progress;
        let details_width = if self.inspector {
            inspector_width(compact)
        } else {
            0.
        };
        let compact_table =
            window.viewport_size().width - px(visible_sidebar_width + details_width) < px(650.);
        let collapsed_toggle_left = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            MACOS_TRAFFIC_LIGHTS_WIDTH
        } else {
            16.
        };
        let expanded_toggle_left = sidebar_width - SIDEBAR_TOGGLE_SIZE - SIDEBAR_TOGGLE_MARGIN;
        let toggle_left = collapsed_toggle_left
            + (expanded_toggle_left - collapsed_toggle_left) * sidebar_progress;
        let toolbar_inset = px((toggle_left + SIDEBAR_TOGGLE_SIZE + SIDEBAR_TOGGLE_MARGIN
            - visible_sidebar_width)
            .max(16.));
        let content = match &self.form {
            Some(form) => div()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .pt(px(HEADER_HEIGHT * (1. - sidebar_progress)))
                .child(self.connection_form(form, cx))
                .into_any_element(),
            None => self
                .workspace(compact, compact_table, toolbar_inset, cx)
                .into_any_element(),
        };
        div()
            .relative()
            .size_full()
            .flex()
            .bg(rgb(CANVAS))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .track_focus(&self.focus)
            .key_context("Explorer")
            .tab_group()
            .on_action(cx.listener(|this, _: &Search, window, cx| {
                if this.form.is_none() && !window.has_active_dialog(cx) {
                    this.search.update(cx, |input, cx| input.focus(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &Reload, window, cx| {
                if this.form.is_none() && !window.has_active_dialog(cx) {
                    this.fetch(false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Up, window, cx| {
                if this.form.is_none() && !window.has_active_dialog(cx) {
                    this.up(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Upload, window, cx| {
                if !window.has_active_dialog(cx) {
                    this.upload_prompt(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                if !window.has_active_dialog(cx) {
                    this.toggle_sidebar(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Previous, window, cx| {
                if this.focus.is_focused(window) && this.form.is_none() {
                    this.step(false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Next, window, cx| {
                if this.focus.is_focused(window) && this.form.is_none() {
                    this.step(true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Open, window, cx| {
                if this.focus.is_focused(window)
                    && this.form.is_none()
                    && let Some(entry) = this.selected_entry().cloned()
                {
                    this.select(entry, true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                if this.focus.is_focused(window) && this.form.is_none() {
                    this.select_visible_files(false, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &Deselect, window, cx| {
                if blocked || gpui_component::WindowExt::has_active_dialog(window, cx) {
                    return;
                }
                if this.form.take().is_none() {
                    this.checked_files.clear();
                    this.selected = None;
                }
                this.focus.focus(window);
                cx.notify();
            }))
            .when(visible_sidebar_width > 0., |d| {
                d.child(
                    div()
                        .w(px(visible_sidebar_width))
                        .h_full()
                        .flex_shrink_0()
                        .overflow_hidden()
                        .child(self.sidebar(
                            sidebar_width,
                            blocked,
                            pins_progress,
                            max_pin_height,
                            cx,
                        )),
                )
            })
            .child(content)
            .child(
                div()
                    .absolute()
                    .top(px((HEADER_HEIGHT - SIDEBAR_TOGGLE_SIZE) / 2.))
                    .left(px(toggle_left))
                    .child(
                        Button::new("toggle-sidebar")
                            .ghost()
                            .small()
                            .size(px(SIDEBAR_TOGGLE_SIZE))
                            .rounded(px(SIDEBAR_TOGGLE_SIZE / 2.))
                            .icon(kit_icon("panel-left"))
                            .tooltip_with_action("Toggle sidebar", &ToggleSidebar, Some("Explorer"))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                    ),
            )
            .children(self.transfers_panel(cx))
            .children(Root::render_dialog_layer(window, cx))
    }
}

impl Explorer {
    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let (from, _) =
            sidebar_disclosure_progress(self.sidebar_open, self.sidebar_transition.as_ref(), now);
        self.sidebar_open = !self.sidebar_open;
        self.sidebar_transition = Some(SidebarTransition { started: now, from });
        cx.notify();
    }

    fn toggle_pins(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let (from, _) =
            sidebar_disclosure_progress(self.pins_expanded, self.pins_transition.as_ref(), now);
        self.pins_expanded = !self.pins_expanded;
        self.pins_transition = Some(SidebarTransition { started: now, from });
        cx.notify();
    }

    fn sidebar(
        &self,
        width: f32,
        blocked: bool,
        pins_progress: f32,
        max_pin_height: f32,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(SIDE))
            .pt(px(HEADER_HEIGHT))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(45.))
                    .px_4()
                    .gap_3()
                    .child(
                        div()
                            .size(px(33.))
                            .rounded(px(9.))
                            .bg(rgb(BLUE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(CANVAS))
                            .child(icon("object-grid", 23.)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("S3UI"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .child("Object storage"),
                            ),
                    ),
            )
            .child(
                div()
                    .id("sidebar-navigation")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .px_3()
                    .pt_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pl_2()
                            .mb_1()
                            .child(side_label("Connections")),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .children(self.connections.iter().map(|connection| {
                                let id = connection.id.clone();
                                let edit_id = id.clone();
                                let active = self.active.as_ref() == Some(&id);
                                let name = connection.name.clone();
                                let foreground = if active { BLUE } else { TEXT };
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .pr_1()
                                    .mb_1()
                                    .rounded(px(CONTROL_RADIUS))
                                    .when(active, |row| row.bg(rgb(SELECTED)))
                                    .child(
                                        nav_row(
                                            SharedString::from(format!("connection-{id}")),
                                            button_label(
                                                "database",
                                                name.clone(),
                                                if blocked { DISABLED_TEXT } else { foreground },
                                                FontWeight::MEDIUM,
                                            )
                                            .max_w(px(width - 82.)),
                                            blocked,
                                            cx,
                                        )
                                        .tooltip(name)
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.activate(Some(id.clone()), window, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        explorer_button(
                                            SharedString::from(format!(
                                                "edit-connection-{edit_id}"
                                            )),
                                            gpui::transparent_black(),
                                            MUTED,
                                            SIDEBAR_PRESSED,
                                            0xcddcf0,
                                            cx,
                                        )
                                        .size(px(28.))
                                        .flex_shrink_0()
                                        .child(icon("folder-connection", 15.).text_color(rgb(
                                            if blocked { DISABLED_TEXT } else { 0x000000 },
                                        )))
                                        .tooltip("Edit connection")
                                        .disabled(blocked)
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.edit(Some(edit_id.clone()), window, cx)
                                            }),
                                        ),
                                    )
                            }))
                            .child(
                                nav_row(
                                    "add-connection",
                                    button_label(
                                        "plus",
                                        "Add connection",
                                        if blocked { DISABLED_TEXT } else { BLUE },
                                        FontWeight::MEDIUM,
                                    ),
                                    blocked,
                                    cx,
                                )
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.edit(None, window, cx)),
                                ),
                            ),
                    ),
            )
            .children(self.pinned_folders(blocked, pins_progress, max_pin_height, cx))
            .child(
                div()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .mx_3()
                    .pt_3()
                    .pb_3()
                    .child(
                        nav_row(
                            "demo",
                            button_label(
                                "flask-conical",
                                "Sample bucket",
                                if blocked {
                                    DISABLED_TEXT
                                } else if self.active.is_none() && self.form.is_none() {
                                    BLUE
                                } else {
                                    MUTED
                                },
                                FontWeight::MEDIUM,
                            ),
                            blocked,
                            cx,
                        )
                        .when(self.active.is_none() && self.form.is_none(), |button| {
                            button.bg(rgb(SELECTED))
                        })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.activate(None, window, cx)),
                        ),
                    ),
            )
    }

    fn pinned_folders(
        &self,
        blocked: bool,
        progress: f32,
        max_height: f32,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let pins: Vec<_> = self
            .pins
            .iter()
            .filter_map(|pin| {
                self.connections
                    .iter()
                    .find(|connection| connection.id == pin.connection)
                    .map(|connection| (pin, connection))
            })
            .collect();
        if pins.is_empty() {
            return None;
        }
        let list_height = (pins.len() as f32 * PIN_ROW_HEIGHT).min(max_height);
        let rows_blocked = blocked || !self.pins_expanded;
        let chevron = if self.pins_expanded {
            "chevron-down"
        } else {
            "chevron-right"
        };
        Some(
            div()
                .mx_3()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .py_1()
                .border_t_1()
                .border_color(rgb(LINE))
                .child(
                    explorer_button(
                        "toggle-pinned-folders",
                        gpui::transparent_black(),
                        MUTED,
                        SIDEBAR_HOVER,
                        SIDEBAR_PRESSED,
                        cx,
                    )
                    .w_full()
                    .justify_start()
                    .h(px(32.))
                    .px_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(icon(chevron, 13.).text_color(rgb(MUTED)))
                            .child(side_label("Pinned folders")),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pins(cx))),
                )
                .when(progress > 0., |section| {
                    section.child(
                        div()
                            .h(px(list_height * progress))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("pinned-folder-list")
                                    .h(px(list_height))
                                    .overflow_y_scroll()
                                    .children(pins.into_iter().enumerate().map(
                                        |(index, (pin, connection))| {
                                            let open = pin.clone();
                                            let remove = pin.clone();
                                            let active = self.active.as_ref()
                                                == Some(&pin.connection)
                                                && self.location.bucket.as_ref()
                                                    == Some(&pin.path.bucket)
                                                && self.location.prefix == pin.path.prefix;
                                            let prefix = pin.path.prefix.trim_end_matches('/');
                                            let (parent, folder) =
                                                prefix.rsplit_once('/').unwrap_or(("", prefix));
                                            let (label, context) = if folder.is_empty() {
                                                (pin.path.bucket.clone(), connection.name.clone())
                                            } else {
                                                let parent = if parent.is_empty() {
                                                    pin.path.bucket.clone()
                                                } else {
                                                    format!("{}/{parent}", pin.path.bucket)
                                                };
                                                (folder.to_owned(), parent)
                                            };
                                            let foreground = if blocked {
                                                DISABLED_TEXT
                                            } else if active {
                                                BLUE
                                            } else {
                                                TEXT
                                            };
                                            let address =
                                                format!("{} · {}", connection.name, pin.path);
                                            div()
                                                .flex()
                                                .items_center()
                                                .rounded(px(CONTROL_RADIUS))
                                                .when(active, |row| row.bg(rgb(SELECTED)))
                                                .child(
                                                    explorer_button(
                                                        ("open-pin", index),
                                                        gpui::transparent_black(),
                                                        foreground,
                                                        if active {
                                                            SIDEBAR_PRESSED
                                                        } else {
                                                            SIDEBAR_HOVER
                                                        },
                                                        SIDEBAR_PRESSED,
                                                        cx,
                                                    )
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(PIN_ROW_HEIGHT))
                                                    .px_2()
                                                    .disabled(rows_blocked)
                                                    .tooltip(address.clone())
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .flex()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(
                                                                div()
                                                                    .size(px(28.))
                                                                    .flex_shrink_0()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .rounded(px(6.))
                                                                    .bg(rgb(if active {
                                                                        SIDEBAR_PRESSED
                                                                    } else {
                                                                        SIDEBAR_HOVER
                                                                    }))
                                                                    .text_color(rgb(if blocked {
                                                                        DISABLED_TEXT
                                                                    } else {
                                                                        BLUE
                                                                    }))
                                                                    .child(icon("folder", 15.)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .flex_1()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .text_left()
                                                                    .child(
                                                                        div()
                                                                            .truncate()
                                                                            .text_size(px(13.))
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .child(label),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .truncate()
                                                                            .text_size(px(11.))
                                                                            .text_color(rgb(MUTED))
                                                                            .child(context),
                                                                    ),
                                                            ),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.open_pin(open.clone(), window, cx);
                                                        },
                                                    )),
                                                )
                                                .child(
                                                    explorer_button(
                                                        ("remove-pin", index),
                                                        gpui::transparent_black(),
                                                        MUTED,
                                                        SIDEBAR_PRESSED,
                                                        SIDEBAR_PRESSED,
                                                        cx,
                                                    )
                                                    .size(px(26.))
                                                    .mr_1()
                                                    .p_0()
                                                    .flex_shrink_0()
                                                    .disabled(rows_blocked)
                                                    .tooltip(format!("Unpin {address}"))
                                                    .child(icon("x", 12.).text_color(rgb(MUTED)))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_pin(&remove, cx);
                                                    })),
                                                )
                                        },
                                    )),
                            ),
                    )
                }),
        )
    }

    fn workspace(
        &self,
        compact: bool,
        compact_table: bool,
        toolbar_inset: Pixels,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.selected_entry();
        let loc = self.location.clone();
        let demo = self.active.is_none();
        let name = loc.bucket.clone().unwrap_or_else(|| "Buckets".into());
        let title = if loc.prefix.is_empty() {
            name.clone()
        } else {
            loc.prefix
                .strip_suffix('/')
                .unwrap_or(&loc.prefix)
                .rsplit('/')
                .next()
                .filter(|part| !part.is_empty())
                .unwrap_or("(empty prefix)")
                .to_string()
        };
        let title = self
            .bucket_search
            .as_ref()
            .map_or(title, |term| format!("Search: {term}"));
        let details = if self.bucket_search.is_some() {
            format!("All folders in {name}")
        } else if demo {
            "Sample data · Read-only".to_owned()
        } else if let Some(connection) = self.active_connection() {
            format!("{} · {}", connection.name, connection.region)
        } else {
            String::new()
        };
        let entries = self.visible_entries(cx);
        let count = if entries.len() == self.entries.len() {
            format!(
                "{} {}",
                entries.len(),
                if entries.len() == 1 { "item" } else { "items" }
            )
        } else {
            format!("{} of {} items", entries.len(), self.entries.len())
        };
        let supports_drop = self.upload_target().is_some() && !self.deleting();
        let checked = self.checked_files.len();
        let visible_file_count = entries
            .iter()
            .filter(|entry| entry.kind == Kind::Object)
            .count();
        div().id("workspace").flex_1().min_w_0().h_full().flex().flex_col()
            .when(supports_drop, |d| {
                d.drag_over::<ExternalPaths>(|s, _, _, _| s.bg(rgb(0xf1f6ff)))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        if let Some(target) = this.upload_target() {
                            this.upload(paths.paths().to_vec(), target, cx);
                        }
                    }))
            })
            .child(self.toolbar(toolbar_inset, compact, cx))
            .child(
                div().flex_1().min_h_0().flex()
                    .child(
                        div().flex_1().min_w_0().flex().flex_col()
                            .child(
                                div().px_6().py_5().flex().flex_wrap().items_center().justify_between().gap_3()
                                    .child(div().min_w_0().max_w_full().flex().flex_col().gap_1()
                                        .child(div().truncate().text_size(px(27.)).font_weight(FontWeight::SEMIBOLD).child(title))
                                        .child(self.selection_summary(details, checked, cx)))
                                    .child(div().flex().flex_wrap().max_w_full().items_center().justify_end().gap_2().ml_auto()
                                        .when_some(self.bucket_search.as_ref(), |d, _| d.child(
                                            Button::new("leave-search").small().outline().label("Back to folder")
                                                .on_click(cx.listener(|this, _, window, cx| this.leave_search(window, cx)))))
                                        .when(checked > 1, |d| d
                                            .child(icon_button("relocate-selection", "copy", "Copy or move selection")
                                                .disabled(self.transferring())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let entries = this.checked_entries(cx);
                                                    this.relocate_dialog(entries, window, cx);
                                                })))
                                            .child(self.delete_button(checked, cx))
                                            .child(self.download_button(checked, cx)))
                                        .when(!demo && loc.bucket.is_some(), |d| d
                                            .child(self.new_folder_button(cx))
                                            .child(self.upload_button(cx)))),
                            )
                            .when(!self.grid || loc.bucket.is_some(), |d| d.child(self.table_header(compact_table, visible_file_count, cx)))
                            .child(
                                div().id("items").flex_1().min_h_0().overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .when(self.loading && self.entries.is_empty(), |d| d.child(loading_rows()))
                                    .when_some(self.error.as_deref(), |d, error| {
                                        d.child(div().px_6().py_3().flex().items_center().gap_3().text_color(rgb(ERROR))
                                            .child(icon("circle-alert", 16.))
                                            .child(div().flex_1().child(error.to_owned()))
                                            .child(Button::new("retry").small().outline().label("Retry")
                                                .on_click(cx.listener(|this, _, _, cx| this.fetch(this.next.is_some(), cx)))))
                                    })
                                    .when(entries.is_empty() && !self.loading && self.error.is_none(), |d| {
                                        let filtered = !self.search.read(cx).value().trim().is_empty();
                                        let (title, hint) = if self.bucket_search.is_some() && self.next.is_some() {
                                            ("No matches in the scanned pages", "Continue search to scan more objects.")
                                        } else if self.bucket_search.is_some() {
                                            ("No matching objects", "Try another search term.")
                                        } else if filtered {
                                            ("No matching items", "Change the filter or load more items.")
                                        } else if loc.bucket.is_none() {
                                            ("No buckets found", "Create a bucket in your provider, or edit the connection to open a bucket by name.")
                                        } else {
                                            ("This folder is empty", "Upload files here to get started.")
                                        };
                                        d.child(empty_state(if filtered || self.bucket_search.is_some() { "search" } else { "folder" }, title, hint))
                                    })
                                    .when(!entries.is_empty(), |d| {
                                        if self.grid {
                                            d.child(div().flex().flex_wrap().gap_3().px_6().py_2()
                                                .children(entries.iter().map(|e| self.entry(e, true, compact_table, cx))))
                                        } else {
                                            d.children(entries.iter().map(|e| self.entry(e, false, compact_table, cx)))
                                        }
                                    })
                                    .when(self.next.is_some(), |d| d.child(div().py_3().flex().justify_center()
                                        .child(Button::new("load-more").small().outline().label(if self.loading { "Loading…" } else if self.bucket_search.is_some() { "Continue search" } else { "Load more" })
                                            .disabled(self.loading)
                                            .on_click(cx.listener(|this, _, _, cx| this.fetch(true, cx)))))),
                            ),
                    )
                    .when(self.inspector, |d| d.child(self.inspector(selected, compact, cx))),
            )
            .when_some(self.transfer.as_ref(), |d, transfer| d.child(self.transfer_bar(transfer, cx)))
            .child(
                div().h(px(33.)).flex_shrink_0().px_5().flex().items_center().justify_between()
                    .border_t_1().border_color(rgb(LINE)).bg(rgb(WASH)).text_size(px(11.)).text_color(rgb(MUTED))
                    .child(if self.bucket_search.is_some() {
                        let matches = entries.len();
                        let pages = self.search_pages;
                        if self.loading { format!("Searching… · {pages} pages checked") }
                        else { format!("{matches} {} · {pages} {} checked", if matches == 1 { "match" } else { "matches" }, if pages == 1 { "page" } else { "pages" }) }
                    } else if self.loading { "Loading…".to_string() } else if self.next.is_some() { format!("{count} loaded") } else { count })
                    .child(div().flex().items_center().gap_2().child(icon(if demo { "flask-conical" } else { "database" }, 12.))
                        .child(if demo { "Sample bucket" } else { "S3 connection" })),
            )
    }

    fn toolbar(&self, left_inset: Pixels, compact: bool, cx: &Context<Self>) -> Div {
        let divider = || div().w(px(1.)).h(px(23.)).bg(rgb(LINE)).flex_shrink_0();
        let mut breadcrumb = div()
            .flex()
            .items_center()
            .min_w_0()
            .overflow_hidden()
            .gap_1();
        if self.can_list_buckets() {
            breadcrumb = breadcrumb.child(crumb("crumb-buckets", "Buckets").on_click(
                cx.listener(|this, _, window, cx| this.navigate(Location::default(), window, cx)),
            ));
            if self.location.bucket.is_some() {
                breadcrumb = breadcrumb.child(chevron());
            }
        }
        if let Some(bucket) = self.location.bucket.clone() {
            let root = Location {
                bucket: Some(bucket.clone()),
                prefix: String::new(),
            };
            breadcrumb = breadcrumb.child(crumb("crumb-root", bucket).on_click(
                cx.listener(move |this, _, window, cx| this.navigate(root.clone(), window, cx)),
            ));
            let parts = self
                .location
                .prefix
                .strip_suffix('/')
                .unwrap_or(&self.location.prefix);
            if !self.location.prefix.is_empty() {
                let mut prefix = String::new();
                for (i, part) in parts.split('/').enumerate() {
                    prefix.push_str(part);
                    prefix.push('/');
                    let target = Location {
                        bucket: self.location.bucket.clone(),
                        prefix: prefix.clone(),
                    };
                    breadcrumb = breadcrumb.child(chevron()).child(
                        crumb(
                            ("crumb", i),
                            if part.is_empty() {
                                "(empty prefix)"
                            } else {
                                part
                            }
                            .to_owned(),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.navigate(target.clone(), window, cx),
                        )),
                    );
                }
            }
        }
        div()
            .flex()
            .items_center()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .pl(left_inset)
            .pr_4()
            .gap(px(if compact { 8. } else { 12. }))
            .border_b_1()
            .border_color(rgb(LINE))
            .bg(rgb(CANVAS))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        icon_button("back", "chevron-left", "Back")
                            .disabled(self.history.is_empty() && self.bucket_search.is_none())
                            .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                    )
                    .child(
                        icon_button("up", "arrow-up", "Parent folder")
                            .disabled(
                                self.location.prefix.is_empty()
                                    && (!self.can_list_buckets() || self.location.bucket.is_none()),
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.up(window, cx))),
                    )
                    .child(
                        icon_button("refresh", "rotate-cw", "Refresh")
                            .disabled(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.fetch(false, cx))),
                    ),
            )
            .child(divider())
            .when(self.active.is_some(), |toolbar| {
                toolbar
                    .child(
                        Button::new("go-path")
                            .ghost()
                            .small()
                            .compact()
                            .icon(kit_icon("go-to-search"))
                            .label("Go to path")
                            .tooltip("Go to S3 path")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.go_dialog(window, cx)),
                            ),
                    )
                    .child(divider())
            })
            .when(
                self.active.is_some() && self.location.bucket.is_some(),
                |toolbar| {
                    toolbar.child(
                        view_button(
                            "pin-folder",
                            "star",
                            if self.pinned_here() {
                                "Unpin folder"
                            } else {
                                "Pin folder"
                            },
                            self.pinned_here(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_pin(cx))),
                    )
                },
            )
            .child(div().flex_1().min_w_0().child(breadcrumb))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_shrink_0()
                    .child(
                        div()
                            .w(px(if compact { 112. } else { 160. }))
                            .child(Input::new(&self.search).small().prefix(kit_icon("search"))),
                    )
                    .when(
                        self.active.is_some() && self.location.bucket.is_some(),
                        |search| {
                            search.child(
                                Button::new("bucket-search")
                                    .outline()
                                    .small()
                                    .compact()
                                    .label("Search bucket")
                                    .tooltip("Search all folders in this bucket")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.search_dialog(window, cx)
                                    })),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .rounded(px(7.))
                    .bg(rgb(SIDE))
                    .p(px(2.))
                    .child(
                        view_button("list-view", "list", "List view", !self.grid).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.grid = false;
                                this.scroll.set_offset(Point::default());
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        view_button("grid-view", "layout-grid", "Icon view", self.grid).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.grid = true;
                                this.scroll.set_offset(Point::default());
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                view_button("details", "panel-right", "Toggle details", self.inspector).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.inspector = !this.inspector;
                        cx.notify();
                    }),
                ),
            )
    }

    fn table_header(&self, compact: bool, visible_files: usize, cx: &Context<Self>) -> Div {
        let columns = [
            (Sort::Name, "Name", 0.),
            (Sort::Kind, "Kind", 103.),
            (Sort::Size, "Size", if compact { 77. } else { 105. }),
            (Sort::Modified, "Modified", if compact { 99. } else { 132. }),
        ];
        div()
            .flex()
            .items_center()
            .h(px(35.))
            .px_6()
            .bg(rgb(WASH))
            .border_y_1()
            .border_color(rgb(LINE))
            .when(self.location.bucket.is_some(), |header| {
                let checked = self.checked_files.len();
                let mark = if checked == 0 {
                    CheckMark::Empty
                } else if checked == visible_files {
                    CheckMark::Checked
                } else {
                    CheckMark::Mixed
                };
                let tip = if mark == CheckMark::Checked {
                    "Deselect all visible files"
                } else {
                    "Select all visible files"
                };
                header
                    .child(
                        selection_control(
                            "select-visible-files",
                            mark,
                            tip,
                            visible_files == 0,
                            cx,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.select_visible_files(true, cx)),
                        ),
                    )
                    .when(self.grid, |header| {
                        header.child(side_label("Select visible files"))
                    })
            })
            .when(!self.grid, |header| {
                header
                    .children(
                        columns
                            .into_iter()
                            .filter(|(sort, _, _)| {
                                !compact
                                    || (*sort != Sort::Kind
                                        && (*sort != Sort::Modified
                                            || self.location.bucket.is_none()))
                            })
                            .map(|(sort, name, width)| {
                                let current = self.sort == sort;
                                div()
                                    .id(name)
                                    .flex()
                                    .items_center()
                                    .h_full()
                                    .gap_1()
                                    .cursor_pointer()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if current { TEXT } else { MUTED }))
                                    .when(width == 0., |d| d.flex_1().min_w_0())
                                    .when(width != 0., |d| d.w(px(width)).flex_shrink_0())
                                    .child(name)
                                    .when(current, |d| {
                                        d.child(icon(
                                            if self.ascending {
                                                "arrow-up"
                                            } else {
                                                "arrow-down"
                                            },
                                            11.,
                                        ))
                                    })
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| this.sort_by(sort, cx)),
                                    )
                            }),
                    )
                    .when(
                        self.active.is_some() && self.location.bucket.is_some(),
                        |header| {
                            header.child(
                                div()
                                    .w(px(ACTIONS_COLUMN_WIDTH))
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .child("Actions"),
                            )
                        },
                    )
            })
    }

    fn entry(&self, entry: &Entry, grid: bool, compact: bool, cx: &Context<Self>) -> Stateful<Div> {
        let target = entry.clone();
        let name = if self.bucket_search.is_some() {
            entry.key.clone()
        } else {
            entry.name().to_owned()
        };
        let marker = entry_marker(entry, if grid { 40. } else { 28. });
        let active = self
            .selected
            .as_ref()
            .is_some_and(|(kind, key)| entry.kind == *kind && entry.key == *key);
        let checked = entry.kind == Kind::Object && self.checked_files.contains(&entry.key);
        let checkbox = (entry.kind == Kind::Object).then(|| {
            let key = entry.key.clone();
            selection_control(
                SharedString::from(format!("check-{key}")),
                if checked {
                    CheckMark::Checked
                } else {
                    CheckMark::Empty
                },
                if checked {
                    "Deselect file"
                } else {
                    "Select file"
                },
                false,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_file(&key, cx);
            }))
        });
        let highlighted = active || checked;
        let actions =
            (entry.kind == Kind::Object && self.active.is_some() && self.location.bucket.is_some())
                .then(|| self.object_actions(entry, cx));
        let row = div()
            .id(SharedString::from(format!(
                "entry-{}:{}",
                entry.kind as u8, entry.key
            )))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(if highlighted { SELECTED } else { WASH })))
            .when(highlighted, |d| d.bg(rgb(SELECTED)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select(target.clone(), event.click_count() > 1, window, cx)
            }));
        if grid {
            row.relative()
                .w(px(136.))
                .h(px(
                    if self.active.is_some() && self.location.bucket.is_some() {
                        126.
                    } else {
                        108.
                    },
                ))
                .px_2()
                .gap_2()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .rounded(px(9.))
                .border_1()
                .border_color(rgb(if highlighted { 0xb9cffb } else { LINE }))
                .when_some(checkbox, |d, checkbox| {
                    d.child(div().absolute().top_1().left_1().child(checkbox))
                })
                .child(marker)
                .child(div().w_full().text_center().truncate().child(name))
                .children(actions)
        } else {
            row.flex()
                .items_center()
                .h(px(43.))
                .px_6()
                .border_b_1()
                .border_color(rgb(0xeff3f8))
                .when(self.location.bucket.is_some(), |d| {
                    d.child(div().w(px(30.)).flex_shrink_0().children(checkbox))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_3()
                        .pr_2()
                        .child(marker)
                        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name)),
                )
                .when(!compact, |d| d.child(table_value(entry_kind(entry), 103.)))
                .child(table_value(
                    if entry.kind == Kind::Object {
                        bytes(entry.size)
                    } else {
                        "—".into()
                    },
                    if compact { 77. } else { 105. },
                ))
                .when(!compact || self.location.bucket.is_none(), |row| {
                    row.child(table_value(
                        storage::format_date(&entry.modified),
                        if compact { 99. } else { 132. },
                    ))
                })
                .when(
                    self.active.is_some() && self.location.bucket.is_some(),
                    |row| {
                        row.child(
                            div()
                                .w(px(ACTIONS_COLUMN_WIDTH))
                                .flex_shrink_0()
                                .children(actions),
                        )
                    },
                )
        }
    }

    fn object_actions(&self, entry: &Entry, cx: &Context<Self>) -> Div {
        let rename = entry.clone();
        let download = entry.clone();
        let delete = entry.clone();
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                icon_button("rename-file", "file-rename", "Rename file")
                    .disabled(self.transferring() || entry.key.ends_with('/'))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.edit_object(Some(rename.clone()), window, cx);
                    })),
            )
            .child(
                icon_button("download-file", "arrow-down-to-line", "Download file")
                    .disabled(self.deleting())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.download_one(download.clone(), cx);
                    })),
            )
            .child(
                icon_button("delete-file", "trash", "Delete file")
                    .text_color(rgb(ERROR))
                    .disabled(self.transferring())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.confirm_delete(vec![delete.clone()], window, cx);
                    })),
            )
    }

    fn upload_button(&self, cx: &Context<Self>) -> Button {
        let disabled_hint = if self.deleting() {
            Some("Wait for the current operation to finish")
        } else if self.upload_target().is_none() {
            Some("Connect to the bucket to upload files")
        } else {
            None
        };
        explorer_button(
            "upload",
            rgb(BLUE).into(),
            CANVAS,
            BLUE_HOVER,
            BLUE_PRESSED,
            cx,
        )
        .h(px(36.))
        .px_3()
        .when_some(disabled_hint, |button, hint| {
            button
                .disabled(true)
                .bg(rgb(WASH))
                .border_color(rgb(LINE))
                .tooltip(hint)
        })
        .child(button_label(
            "arrow-up-from-line",
            "Upload files",
            if disabled_hint.is_some() {
                DISABLED_TEXT
            } else {
                CANVAS
            },
            FontWeight::SEMIBOLD,
        ))
        .on_click(cx.listener(|this, _, _, cx| this.upload_prompt(cx)))
    }

    fn new_folder_button(&self, cx: &Context<Self>) -> Button {
        let disabled = self.deleting() || self.upload_target().is_none();
        explorer_button(
            "new-folder",
            rgb(SELECTED).into(),
            BLUE,
            0xdbe8ff,
            0xcddfff,
            cx,
        )
        .h(px(36.))
        .px_3()
        .disabled(disabled)
        .child(button_label(
            "folder-plus",
            "New folder",
            if disabled { DISABLED_TEXT } else { BLUE },
            FontWeight::SEMIBOLD,
        ))
        .on_click(cx.listener(|this, _, window, cx| this.edit_object(None, window, cx)))
    }

    fn selection_summary(&self, details: String, checked: usize, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(24.))
            .min_w_0()
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .when(checked == 0, |d| d.child(div().truncate().child(details)))
            .when(checked > 0, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(BLUE))
                        .child(format!("{checked} selected")),
                )
                .child(
                    Button::new("clear-checked-files")
                        .ghost()
                        .small()
                        .compact()
                        .label("Clear")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.checked_files.clear();
                            cx.notify();
                        })),
                )
            })
    }

    fn delete_button(&self, checked: usize, cx: &Context<Self>) -> Button {
        let unavailable =
            self.active.is_none() || self.transferring() || self.upload_target().is_none();
        explorer_button(
            "delete-selection",
            transparent_black(),
            ERROR,
            0xffedf0,
            0xf9dbe1,
            cx,
        )
        .h(px(34.))
        .px_3()
        .disabled(unavailable)
        .child(button_label(
            "trash",
            format!("Delete ({checked})"),
            if unavailable { DISABLED_TEXT } else { ERROR },
            FontWeight::SEMIBOLD,
        ))
        .on_click(cx.listener(|this, _, window, cx| {
            let entries = this.checked_entries(cx);
            if entries.len() > 1 {
                this.confirm_delete(entries, window, cx);
            }
        }))
    }

    fn download_button(&self, checked: usize, cx: &Context<Self>) -> Button {
        let unavailable = if self.active.is_none() {
            Some("Downloads are unavailable in the sample bucket")
        } else if self.deleting() {
            Some("Wait for deletion to finish")
        } else if self.upload_target().is_none() {
            Some("Connect to the bucket to download files")
        } else {
            None
        };
        explorer_button(
            "download",
            rgb(WASH).into(),
            TEXT,
            SIDEBAR_HOVER,
            SIDEBAR_PRESSED,
            cx,
        )
        .h(px(34.))
        .px_3()
        .border_color(rgb(LINE))
        .when_some(unavailable, |button, tip| {
            button
                .disabled(true)
                .bg(rgb(WASH))
                .border_color(rgb(LINE))
                .tooltip(tip)
        })
        .child(button_label(
            "arrow-down-to-line",
            format!("Download ({checked})"),
            if unavailable.is_some() {
                DISABLED_TEXT
            } else {
                TEXT
            },
            FontWeight::SEMIBOLD,
        ))
        .on_click(cx.listener(|this, _, _, cx| this.download_selection(cx)))
    }

    fn inspector(&self, selected: Option<&Entry>, compact: bool, cx: &Context<Self>) -> Div {
        let fallback = if self.location.prefix.is_empty() {
            Entry {
                key: self
                    .location
                    .bucket
                    .clone()
                    .unwrap_or_else(|| "Buckets".into()),
                kind: Kind::Bucket,
                size: 0,
                modified: String::new(),
            }
        } else {
            Entry {
                key: self.location.prefix.clone(),
                kind: Kind::Prefix,
                size: 0,
                modified: String::new(),
            }
        };
        let entry = selected.unwrap_or(&fallback);
        let name = entry.name().to_owned();
        let address = match (entry.kind, self.location.bucket.as_deref()) {
            (Kind::Bucket, _) if selected.is_some() || self.location.bucket.is_some() => {
                format!("s3://{}", entry.key)
            }
            (_, Some(bucket)) => format!("s3://{bucket}/{}", entry.key),
            _ => String::new(),
        };
        div()
            .w(px(inspector_width(compact)))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(rgb(LINE))
            .bg(rgb(WASH))
            .child(
                div()
                    .h(px(50.))
                    .flex_shrink_0()
                    .px_4()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Details"))
                    .child(icon_button("close-details", "x", "Hide details").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.inspector = false;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .id("details-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .child(entry_marker(entry, 46.))
                    .child(
                        div()
                            .mt_3()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(entry_kind(entry)),
                    )
                    .child(div().my_4().h(px(1.)).bg(rgb(LINE)))
                    .when(!address.is_empty(), |d| {
                        d.child(self.path_details(address, cx))
                    })
                    .when(
                        self.active.is_some() && selected.is_some() && entry.kind != Kind::Bucket,
                        |d| {
                            let item = entry.clone();
                            d.child(
                                Button::new("relocate-object")
                                    .small()
                                    .outline()
                                    .w_full()
                                    .mb_2()
                                    .label("Copy / move")
                                    .disabled(self.transferring())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.relocate_dialog(vec![item.clone()], window, cx)
                                    })),
                            )
                        },
                    )
                    .when(
                        self.bucket_search.is_some() && entry.kind == Kind::Object,
                        |d| {
                            let prefix = entry
                                .key
                                .rsplit_once('/')
                                .map_or(String::new(), |(parent, _)| format!("{parent}/"));
                            d.child(
                                Button::new("search-result-folder")
                                    .small()
                                    .outline()
                                    .w_full()
                                    .mb_2()
                                    .label("Open containing folder")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.navigate(
                                            Location {
                                                bucket: this.location.bucket.clone(),
                                                prefix: prefix.clone(),
                                            },
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                        },
                    )
                    .when(self.active.is_some() && entry.kind == Kind::Object, |d| {
                        let item = entry.clone();
                        d.child(
                            Button::new("object-info")
                                .small()
                                .outline()
                                .w_full()
                                .mb_2()
                                .label("Metadata and versions")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.inspect_object(item.clone(), window, cx)
                                })),
                        )
                    })
                    .when(entry.kind == Kind::Object, |d| {
                        let file = entry.clone();
                        d.child(
                            explorer_button(
                                "preview-object",
                                rgb(SELECTED).into(),
                                BLUE,
                                SIDEBAR_PRESSED,
                                0xcdddf6,
                                cx,
                            )
                            .h(px(32.))
                            .w_full()
                            .mb_4()
                            .child(button_label(
                                "eye",
                                "Preview file",
                                BLUE,
                                FontWeight::SEMIBOLD,
                            ))
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_preview(file.clone(), window, cx);
                                },
                            )),
                        )
                        .child(detail("Size", bytes(entry.size)))
                        .child(detail("Modified", storage::format_date(&entry.modified)))
                    })
                    .when(selected.is_none(), |d| {
                        d.child(
                            div()
                                .pt_3()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child("Select an item to see its details."),
                        )
                    }),
            )
    }

    fn path_details(&self, address: String, cx: &Context<Self>) -> Div {
        let copied = self
            .copied_path
            .as_ref()
            .is_some_and(|(path, _)| path == &address);
        let clipboard = explorer_button(
            "copy-path",
            gpui::transparent_black(),
            BLUE,
            SELECTED,
            SIDEBAR_PRESSED,
            cx,
        )
        .h(px(28.))
        .min_w(px(95.))
        .px_2()
        .child(button_label(
            if copied { "circle-check" } else { "copy" },
            if copied { "Copied" } else { "Copy path" },
            BLUE,
            FontWeight::MEDIUM,
        ));
        div()
            .flex()
            .flex_col()
            .gap_1()
            .mb_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(side_label("S3 path"))
                    .child(clipboard.on_click({
                        let address = address.clone();
                        cx.listener(move |this, _, _, cx| this.copy_path(address.clone(), cx))
                    })),
            )
            .child(div().text_size(px(12.)).overflow_hidden().child(address))
    }

    fn transfer_bar(&self, transfer: &Transfer, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_2()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(if transfer.error { 0xfff3f5 } else { 0xf0f6ff }))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(if transfer.error { ERROR } else { BLUE }))
                    .child(icon(
                        if transfer.error {
                            "circle-alert"
                        } else if transfer.running {
                            "arrow-up-from-line"
                        } else {
                            "circle-check"
                        },
                        16.,
                    )),
            )
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .flex_shrink_0()
                    .child(transfer.title.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(transfer.detail.clone()),
            )
            .when(!transfer.running, |d| {
                d.child(
                    icon_button("dismiss-transfer", "x", "Dismiss").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.transfer = None;
                            cx.notify();
                        },
                    )),
                )
            })
    }

    fn connection_form(&self, form: &Form, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id("connection-editor")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .bg(rgb(CANVAS))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(px(620.))
                    .px_6()
                    .py_6()
                    .child(
                        div()
                            .text_size(px(26.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if form.editing.is_some() {
                                "Edit connection"
                            } else {
                                "Add connection"
                            }),
                    )
                    .child(
                        div()
                            .mt_1()
                            .mb_5()
                            .text_color(rgb(MUTED))
                            .child("Connect to Amazon S3 or another S3-compatible service."),
                    )
                    .child(form_field("Connection name", &form.name, form.saving))
                    .child(form_field("Endpoint URL", &form.endpoint, form.saving))
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .child(div().w(px(166.)).child(form_field(
                                "Region",
                                &form.region,
                                form.saving,
                            )))
                            .child(div().flex_1().min_w_0().child(form_field(
                                "Bucket name",
                                &form.bucket,
                                form.saving,
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .child(div().flex_1().min_w_0().child(form_field(
                                "Access key ID",
                                &form.access,
                                form.saving,
                            )))
                            .child(div().flex_1().min_w_0().child(form_field(
                                "Secret access key",
                                &form.secret,
                                form.saving,
                            ))),
                    )
                    .child(form_field("Session token", &form.token, form.saving))
                    .when(form.editing.is_some(), |d| {
                        d.child(
                            div()
                                .mb_2()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(
                                    "Leave the secret and token blank to keep saved credentials.",
                                ),
                        )
                    })
                    .child(
                        Checkbox::new("path-style")
                            .label("Use path-style URLs")
                            .text_size(px(13.))
                            .items_center()
                            .checked(form.path_style)
                            .disabled(form.saving)
                            .on_click(cx.listener(|this, checked, _, cx| {
                                if let Some(form) = &mut this.form {
                                    form.path_style = *checked;
                                }
                                cx.notify();
                            })),
                    )
                    .when_some(form.error.as_ref(), |d, error| {
                        d.child(div().mt_3().text_color(rgb(ERROR)).child(error.clone()))
                    })
                    .child(
                        div()
                            .mt_5()
                            .pt_4()
                            .border_t_1()
                            .border_color(rgb(LINE))
                            .flex()
                            .items_center()
                            .gap_3()
                            .when(form.editing.is_some(), |d| {
                                let (background, foreground, hover, pressed, label) =
                                    if form.confirm_remove {
                                        (ERROR, CANVAS, 0x8e293a, 0x792333, "Confirm removal")
                                    } else {
                                        (0xfff3f5, ERROR, 0xffe6eb, 0xf9dbe1, "Remove connection")
                                    };
                                d.child(
                                    explorer_button(
                                        "remove-connection",
                                        rgb(background).into(),
                                        foreground,
                                        hover,
                                        pressed,
                                        cx,
                                    )
                                    .h(px(36.))
                                    .px_3()
                                    .disabled(form.saving)
                                    .child(button_label(
                                        "trash",
                                        label,
                                        if form.saving {
                                            DISABLED_TEXT
                                        } else {
                                            foreground
                                        },
                                        FontWeight::MEDIUM,
                                    ))
                                    .on_click(cx.listener(
                                        |this, _, window, cx| this.remove_connection(window, cx),
                                    )),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                explorer_button(
                                    "cancel",
                                    rgb(CANVAS).into(),
                                    TEXT,
                                    SIDEBAR_HOVER,
                                    SIDEBAR_PRESSED,
                                    cx,
                                )
                                .h(px(36.))
                                .px_4()
                                .border_color(rgb(LINE))
                                .disabled(form.saving)
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(if form.saving {
                                            DISABLED_TEXT
                                        } else {
                                            TEXT
                                        }))
                                        .child("Cancel"),
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.form = None;
                                        this.focus.focus(window);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                explorer_button(
                                    "save-connection",
                                    rgb(BLUE).into(),
                                    CANVAS,
                                    BLUE_HOVER,
                                    BLUE_PRESSED,
                                    cx,
                                )
                                .h(px(36.))
                                .px_4()
                                .disabled(form.saving)
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if form.saving {
                                            DISABLED_TEXT
                                        } else {
                                            CANVAS
                                        }))
                                        .child(if form.saving {
                                            "Connecting…"
                                        } else if form.editing.is_some() {
                                            "Save connection"
                                        } else {
                                            "Connect"
                                        }),
                                )
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.save_form(window, cx)),
                                ),
                            ),
                    ),
            )
    }
}

fn form_field(label: &'static str, field: &Entity<InputState>, disabled: bool) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .mb_3()
        .gap_1()
        .child(div().font_weight(FontWeight::MEDIUM).child(label))
        .child(Input::new(field).disabled(disabled))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckMark {
    Empty,
    Mixed,
    Checked,
}

fn selection_control(
    id: impl Into<ElementId>,
    mark: CheckMark,
    label: &'static str,
    disabled: bool,
    cx: &App,
) -> Button {
    let marked = mark != CheckMark::Empty;
    explorer_button(
        id,
        transparent_black(),
        TEXT,
        SIDEBAR_HOVER,
        SIDEBAR_PRESSED,
        cx,
    )
    .size(px(26.))
    .p_0()
    .disabled(disabled)
    .tooltip(label)
    .child(
        div()
            .size(px(15.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(if disabled {
                LINE
            } else if marked {
                BLUE
            } else {
                0x8798ad
            }))
            .bg(rgb(if marked { BLUE } else { CANVAS }))
            .text_color(rgb(CANVAS))
            .flex()
            .items_center()
            .justify_center()
            .when(mark == CheckMark::Checked, |square| {
                square.child(icon("check", 11.))
            })
            .when(mark == CheckMark::Mixed, |square| {
                square.child(div().w(px(7.)).h(px(2.)).rounded_full().bg(rgb(CANVAS)))
            }),
    )
}

pub(super) fn icon(name: &str, size: f32) -> Icon {
    kit_icon(name).size(px(size)).flex_shrink_0()
}

pub(super) fn kit_icon(name: &str) -> Icon {
    Icon::default().path(SharedString::from(format!("icons/{name}.svg")))
}

pub(super) fn icon_button(id: impl Into<ElementId>, name: &str, label: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(kit_icon(name))
        .tooltip(label)
}

fn view_button(id: impl Into<ElementId>, name: &str, label: &'static str, chosen: bool) -> Button {
    icon_button(id, name, label).when(chosen, |button| {
        button.bg(rgb(SELECTED)).text_color(rgb(BLUE))
    })
}

pub(super) fn explorer_button(
    id: impl Into<ElementId>,
    background: Hsla,
    foreground: u32,
    hover: u32,
    pressed: u32,
    cx: &App,
) -> Button {
    let style = ButtonCustomVariant::new(cx)
        .color(background)
        .foreground(rgb(foreground).into())
        .hover(rgb(hover).into())
        .active(rgb(pressed).into());
    Button::new(id).custom(style).rounded(px(CONTROL_RADIUS))
}

pub(super) fn button_label(
    glyph: &str,
    title: impl Into<SharedString>,
    color: u32,
    weight: FontWeight,
) -> Div {
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(13.))
        .text_color(rgb(color))
        .font_weight(weight)
        .child(icon(glyph, 15.))
        .child(div().min_w_0().truncate().child(title.into()))
}

fn nav_row(id: impl Into<ElementId>, label: Div, blocked: bool, cx: &App) -> Button {
    explorer_button(
        id,
        gpui::transparent_black(),
        TEXT,
        SIDEBAR_HOVER,
        SIDEBAR_PRESSED,
        cx,
    )
    .disabled(blocked)
    .w_full()
    .min_w_0()
    .flex_1()
    .justify_start()
    .pl_2p5()
    .pr_2()
    .h(px(34.))
    .child(label)
}

pub(super) fn side_label(text: &'static str) -> Div {
    div()
        .text_size(px(11.))
        .text_color(rgb(MUTED))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn crumb(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Button {
    Button::new(id).ghost().small().max_w(px(176.)).label(title)
}

fn chevron() -> Div {
    div()
        .text_color(rgb(MUTED))
        .child(icon("chevron-right", 12.))
}

fn table_value(label: impl Into<SharedString>, width: f32) -> Div {
    div()
        .w(px(width))
        .flex_shrink_0()
        .truncate()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(label.into())
}

fn detail(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .mb_3()
        .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(label))
        .child(div().text_size(px(12.)).overflow_hidden().child(value))
}

fn empty_state(glyph: &'static str, title: &'static str, hint: &'static str) -> Div {
    div()
        .py_12()
        .px_5()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .text_center()
        .child(
            div()
                .size(px(48.))
                .rounded(px(10.))
                .bg(rgb(SELECTED))
                .text_color(rgb(BLUE))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(glyph, 22.)),
        )
        .child(
            div()
                .mt_1()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(15.))
                .child(title),
        )
        .child(div().text_color(rgb(MUTED)).max_w(px(300.)).child(hint))
}

fn loading_rows() -> Div {
    div().children((0..6).map(|i| {
        div()
            .h(px(43.))
            .px_6()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(rgb(0xeff3f8))
            .child(div().size(px(27.)).rounded(px(6.)).bg(rgb(SIDE)))
            .child(
                div()
                    .w(px(92. + (i % 3) as f32 * 24.))
                    .h(px(9.))
                    .rounded_full()
                    .bg(rgb(SIDE)),
            )
    }))
}

fn entry_marker(entry: &Entry, size: f32) -> Div {
    let (glyph, fg, bg) = match entry_kind(entry) {
        "Bucket" => ("database", BLUE, SELECTED),
        "Folder" => ("folder", BLUE, SELECTED),
        "Image" => ("image", 0x127268, 0xe2f3ed),
        "JSON" => ("braces", 0x6046a9, 0xeee9fa),
        "Archive" => ("archive", 0x8c5a17, 0xfff1de),
        "PDF" => ("file-text", 0xa33b51, 0xfce9ef),
        "Document" => ("file-text", 0x4a617f, 0xeaf0f7),
        _ => ("file", 0x4a617f, 0xeaf0f7),
    };
    div()
        .size(px(size))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(if size > 35. { 9. } else { 6. }))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .child(icon(glyph, size * 0.55))
}

pub(super) fn entry_kind(entry: &Entry) -> &'static str {
    match entry.kind {
        Kind::Bucket => "Bucket",
        Kind::Prefix => "Folder",
        Kind::Object => match entry
            .key
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref()
        {
            Some("png" | "jpg" | "jpeg" | "svg" | "gif" | "webp" | "avif") => "Image",
            Some("zip" | "tar" | "gz" | "7z" | "rar" | "xz") => "Archive",
            Some("pdf") => "PDF",
            Some("json") => "JSON",
            Some("md" | "txt" | "doc" | "docx" | "csv" | "xls" | "xlsx") => "Document",
            _ => "File",
        },
    }
}

pub(super) fn bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.;
    for unit in UNITS {
        if value < 1024. || unit == "TiB" {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    unreachable!()
}
