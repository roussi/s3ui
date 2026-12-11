use gpui::{App, Rgba, Window, rgb};
use gpui_component::{Theme, ThemeMode};

use s3ui::storage;

pub(crate) const TEXT: u32 = 0x18263b;
pub(crate) const MUTED: u32 = 0x596a81;
pub(crate) const LINE: u32 = 0xe0e7f0;
pub(crate) const SIDE: u32 = 0xf3f6fa;
pub(crate) const CANVAS: u32 = 0xffffff;
pub(crate) const WASH: u32 = 0xf8fafd;
pub(crate) const BLUE: u32 = 0x285cce;
pub(crate) const SELECTED: u32 = 0xe8f0ff;
pub(crate) const ERROR: u32 = 0xa33445;
pub(crate) const SIDEBAR_HOVER: u32 = 0xe9eff7;
pub(crate) const SIDEBAR_PRESSED: u32 = 0xdce7f5;
pub(crate) const DISABLED_TEXT: u32 = 0x65758b;
pub(crate) const BLUE_HOVER: u32 = 0x204fb7;
pub(crate) const BLUE_PRESSED: u32 = 0x19439e;

pub(crate) fn init(cx: &mut App) {
    let dark = storage::load_dark_mode()
        .ok()
        .flatten()
        .unwrap_or_else(|| ThemeMode::from(cx.window_appearance()).is_dark());
    apply(dark, None, cx);
}

pub(crate) fn is_dark(cx: &App) -> bool {
    Theme::global(cx).mode.is_dark()
}

pub(crate) fn toggle(window: &mut Window, cx: &mut App) -> anyhow::Result<()> {
    let dark = !is_dark(cx);
    apply(dark, Some(window), cx);
    storage::save_dark_mode(dark)
}

fn apply(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, window, cx);
    let primary = primary_surface(cx);
    let background = paint(cx, CANVAS);
    let foreground = paint(cx, TEXT);
    let border = paint(cx, LINE);
    let muted = paint(cx, MUTED);
    let wash = paint(cx, WASH);
    let hover = paint(cx, SIDEBAR_HOVER);
    let selected = paint(cx, SELECTED);
    let pressed = paint(cx, SIDEBAR_PRESSED);
    let theme = Theme::global_mut(cx);
    theme.colors.primary = primary.into();
    theme.colors.primary_foreground = rgb(CANVAS).into();
    theme.colors.ring = rgb(if dark { 0x8cadf3 } else { 0x5883de }).into();
    if dark {
        theme.colors.background = background.into();
        theme.colors.popover = background.into();
        theme.colors.foreground = foreground.into();
        theme.colors.popover_foreground = foreground.into();
        theme.colors.border = border.into();
        theme.colors.muted_foreground = muted.into();
        theme.colors.accent = hover.into();
        theme.colors.secondary = selected.into();
        theme.colors.secondary_hover = pressed.into();
        theme.colors.table = background.into();
        theme.colors.table_head = wash.into();
        theme.colors.table_even = wash.into();
        theme.colors.table_hover = hover.into();
        theme.colors.table_active = selected.into();
    }
}

pub(crate) fn primary_surface(cx: &App) -> Rgba {
    rgb(if is_dark(cx) { 0x3566c5 } else { BLUE })
}

pub(crate) fn danger_surface(cx: &App) -> Rgba {
    rgb(if is_dark(cx) { 0xa12e45 } else { ERROR })
}

pub(crate) fn paint(cx: &App, light: u32) -> Rgba {
    if !is_dark(cx) {
        return rgb(light);
    }
    rgb(match light {
        // Canvas, chrome, text and borders.
        CANVAS => 0x111111,
        WASH => 0x171717,
        SIDE => 0x181818,
        SIDEBAR_HOVER | 0xeaf0f7 => 0x232323,
        SIDEBAR_PRESSED => 0x343434,
        LINE => 0x303030,
        0xeff3f8 => 0x282828,
        TEXT | 0x000000 => 0xededed,
        MUTED | 0x4a617f => 0xababab,
        DISABLED_TEXT => 0x909090,
        0x8798ad => 0x737373,
        // Brand accents and neutral interaction surfaces.
        BLUE => 0xa7c2ff,
        BLUE_HOVER => 0x305cb3,
        BLUE_PRESSED => 0x294e9b,
        SELECTED | 0xf0f6ff => 0x2a2a2a,
        0xf1f6ff => 0x232323,
        0xcddcf0 | 0xcdddf6 | 0xcddfff => 0x393939,
        0xdbe8ff => 0x343434,
        0xb9cffb => 0x515151,
        // Statuses, file types and search highlights.
        ERROR | 0xa33b51 => 0xff9daf,
        0x8e2638 | 0x8e293a => 0x89263b,
        0x791b2b | 0x792333 => 0x742135,
        0xfff3f5 | 0xfcecef | 0xfce9ef => 0x38252e,
        0xffe6eb | 0xffedf0 => 0x482b37,
        0xf9dbe1 => 0x55303f,
        0x177454 | 0x127268 => 0x8ddcc1,
        0xe2f3ed => 0x213a39,
        0x6046a9 => 0xc8b4ff,
        0xeee9fa => 0x342c49,
        0x8c5a17 => 0xf1c47f,
        0xfff1de => 0x3e3228,
        0xf8df9b => 0x6a4d26,
        0xffefbf => 0x443623,
        _ => light,
    })
}
