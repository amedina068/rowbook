//! The decisions that need the attention of the user.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{ActiveTheme as _, WindowExt as _, button::ButtonVariant, v_flex};
use gpui_kit::*;

/// Shows SQL and asks before it runs.
pub fn confirm_sql(
    title: impl Into<SharedString>,
    warning: Option<SharedString>,
    sql: impl Into<SharedString>,
    button: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
    run: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let (title, sql, button) = (title.into(), sql.into(), button.into());
    let run = Rc::new(Cell::new(Some(run)));
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let run = run.clone();
        let theme = cx.theme();
        let body = v_flex()
            .w_full()
            .pt_1()
            .gap_3()
            .children(
                warning
                    .clone()
                    .map(|text| div().text_sm().text_color(theme.danger).child(text)),
            )
            .child(
                div()
                    .id("sql")
                    .w_full()
                    .max_h_64()
                    .overflow_y_scroll()
                    .p_3()
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.foreground)
                    .child(sql.clone()),
            );
        alert
            .width(px(560.))
            .title(title.clone())
            .description(body)
            .show_cancel(true)
            .ok_text(button.clone())
            .ok_variant(if warning.is_some() {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Primary
            })
            .on_ok(move |_, window, cx| {
                if let Some(run) = run.take() {
                    run(window, cx);
                }
                true
            })
    });
}

/// Asks before the user loses changes.
pub fn confirm_discard(
    count: usize,
    window: &mut Window,
    cx: &mut App,
    discard: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let discard = Rc::new(Cell::new(Some(discard)));
    window.open_alert_dialog(cx, move |alert, _, _| {
        let discard = discard.clone();
        alert
            .title(format!("Discard {}?", changes(count)))
            .description("The changes are not in the database yet.")
            .show_cancel(true)
            .cancel_text("Keep editing")
            .ok_text("Discard")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, window, cx| {
                if let Some(discard) = discard.take() {
                    discard(window, cx);
                }
                true
            })
    });
}

/// The start of a long title.
pub fn short(text: &str) -> String {
    match text.char_indices().nth(40) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.into(),
    }
}

pub fn changes(count: usize) -> String {
    match count {
        1 => "1 change".into(),
        count => format!("{count} changes"),
    }
}

pub fn rows(count: u64) -> String {
    match count {
        1 => "1 row".into(),
        count => format!("{} rows", thousands(count)),
    }
}

pub fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}
