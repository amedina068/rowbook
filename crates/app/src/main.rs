mod actions;
mod app;
mod catalog;
mod connect;
mod dialogs;
mod form;
mod grid;
mod palette;
mod query_tab;
mod runtime;
mod table_tab;
#[cfg(test)]
mod tests;
mod theme;
mod ui;
mod welcome;
mod workspace;

use gpui_kit::component::TitleBar;
use gpui_kit::{
    AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, point, px,
    size,
};
use rowbook_core::ConnectionStore;

fn main() {
    // macOS can start an app with its own arguments, so ignore an unknown one.
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        if let Err(error) = rowbook_core::mcp::run() {
            eprintln!("rowbook mcp: {error}");
            std::process::exit(1);
        }
        return;
    }
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            actions::init(cx);
            theme::apply(None, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(780.)),
                    cx,
                ))),
                window_min_size: Some(size(px(720.), px(480.))),
                app_id: Some("dev.rowbook.app".into()),
                titlebar: Some(TitlebarOptions {
                    traffic_light_position: Some(point(px(18.), px(17.))),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                window.set_window_title("Rowbook");
                cx.new(|cx| app::AppView::new(ConnectionStore::default_location(), window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
