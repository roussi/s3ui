mod explorer;
mod preview;
use s3ui::storage;

use std::borrow::Cow;

use gpui::{
    App, AppContext, Application, AssetSource, Bounds, KeyBinding, Menu, MenuItem, WindowBounds,
    WindowOptions, actions, point, px, size,
};
use gpui_component::{Root, Theme};
use rust_embed::RustEmbed;

const HEADER_HEIGHT: f32 = 44.;
const MACOS_TRAFFIC_LIGHT_RADIUS: f32 = 7.;

#[derive(RustEmbed)]
#[folder = "assets/"]
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::get(path).map(|file| file.data))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<gpui::SharedString>> {
        Ok(Self::iter()
            .filter(|name| name.starts_with(path))
            .map(|name| name.into_owned().into())
            .collect())
    }
}

actions!(s3ui, [Quit]);

fn main() {
    Application::new().with_assets(Assets).run(|cx: &mut App| {
        gpui_component::init(cx);
        Theme::change(gpui_component::ThemeMode::Light, None, cx);
        explorer::init(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new("secondary-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "S3UI".into(),
            items: vec![MenuItem::action("Quit S3UI", Quit)],
        }]);
        let theme = Theme::global_mut(cx);
        theme.colors.primary = gpui::rgb(0x285cce).into();
        theme.colors.primary_foreground = gpui::rgb(0xffffff).into();
        theme.colors.ring = gpui::rgb(0x5883de).into();
        let bounds = Bounds::centered(None, size(px(1200.), px(760.)), cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(820.), px(560.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("S3UI".into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: cfg!(target_os = "macos").then_some(point(
                        px(9.),
                        px(HEADER_HEIGHT / 2. - MACOS_TRAFFIC_LIGHT_RADIUS),
                    )),
                }),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| explorer::Explorer::new(window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .expect("Could not open the S3UI window");
        cx.activate(true);
    });
}
