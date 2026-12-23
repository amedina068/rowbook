//! The parts that all screens use.

use gpui_kit::component::{ActiveTheme as _, StyledExt as _, TitleBar, h_flex};
use gpui_kit::*;
use rowbook_core::{ConnectionColor, ConnectionConfig};

/// The height of the bars at the top. The window buttons of macOS are in the center of this height.
pub const BAR_HEIGHT: Pixels = px(48.);

/// The colored mark of a connection. A connection without a color has no mark.
pub fn color_mark(config: &ConnectionConfig, cx: &App) -> Option<Div> {
    config.color.map(|color| color_dot(color, cx))
}

pub fn color_dot(color: ConnectionColor, cx: &App) -> Div {
    let color = crate::theme::mark(color, cx);
    div().size_2().flex_shrink_0().rounded_full().bg(color)
}

/// One line of text that ends with "…" if the space is too small.
pub fn short_text(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text.into())
}

/// The bar at the top of the content: what is open on the left, and what the user can do on the
/// right. It also moves the window.
pub fn content_bar(
    title: impl Into<SharedString>,
    details: impl IntoElement,
    actions: impl IntoElement,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let title: SharedString = title.into();
    // Two title bars are in one window, so each one needs a different parent.
    div().id("content-bar").flex_shrink_0().child(
        TitleBar::new()
            .h(BAR_HEIGHT)
            .pl_4()
            .bg(theme.background)
            .border_color(theme.border.opacity(0.6))
            .child(
                div().relative().flex_1().h_full().child(
                    h_flex()
                        // An absolute element has no width of its own for the layout. Without this, a
                        // long title pushes the window buttons out.
                        .absolute()
                        .inset_0()
                        .overflow_hidden()
                        .gap_3()
                        .pr_3()
                        .child({
                            // The title becomes shorter before the details, because the details can
                            // say that some rows are missing.
                            let mut title = short_text(title).font_semibold();
                            title.style().flex_shrink = Some(1000.);
                            title
                        })
                        .child(
                            h_flex()
                                .flex_grow(1.)
                                // In a small window, the buttons stay visible and this text ends.
                                .min_w_0()
                                .overflow_hidden()
                                .gap_2()
                                .whitespace_nowrap()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(details),
                        )
                        .child(h_flex().flex_shrink_0().gap_1().child(actions)),
                ),
            ),
    )
}
