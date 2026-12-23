//! The decisions that need the attention of the user.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _, button::ButtonVariant, h_flex, v_flex,
};
use gpui_kit::*;
use rowbook_core::ConnectionConfig;

use crate::ui::color_mark;

/// The SQL that the user reads before it runs.
pub struct Review {
    pub title: String,
    pub connection: ConnectionConfig,
    pub warning: Option<SharedString>,
    pub statements: String,
    pub button: &'static str,
}

/// Shows SQL and asks before it runs.
pub fn confirm_sql(
    review: Review,
    window: &mut Window,
    cx: &mut App,
    run: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let Review {
        title,
        connection,
        warning,
        statements,
        button,
    } = review;
    let (title, sql) = (SharedString::from(title), SharedString::from(statements));
    let run = Rc::new(Cell::new(Some(run)));
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let run = run.clone();
        let theme = cx.theme();
        let body = v_flex()
            .w_full()
            .pt_1()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .children(color_mark(&connection, cx))
                    .child(format!(
                        "{} · {}",
                        connection.title(),
                        connection.subtitle()
                    )),
            )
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
            .ok_text(button)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Export,
    Import,
}

/// The work that the user loses.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unsaved {
    pub changes: usize,
    pub transactions: usize,
    /// The queries that run now.
    pub running: usize,
    /// An export or an import runs now.
    pub job: Option<Work>,
}

impl Unsaved {
    pub fn is_empty(self) -> bool {
        self.changes == 0 && self.transactions == 0 && self.running == 0 && self.job.is_none()
    }

    fn question(self) -> (String, &'static str, &'static str) {
        if let Some(work) = self.job
            && self.changes == 0
            && self.running == 0
            && self.transactions == 0
        {
            return match work {
                Work::Export => (
                    "Stop the export?".into(),
                    "It is not complete, so there will be no file.",
                    "Stop",
                ),
                Work::Import => ("Stop the import?".into(), "It is not complete.", "Stop"),
            };
        }
        if self.changes == 0 && self.running > 0 {
            return (
                "Stop the query that runs?".into(),
                "Its next statements will not run. An open transaction will roll back.",
                "Stop",
            );
        }
        if self.changes == 0 {
            return (
                "Roll back the open transaction?".into(),
                "You started a transaction and did not commit it. The database removes its changes.",
                "Roll back",
            );
        }
        let text = if self.running > 0 {
            "The changes are not in the database yet. A query that runs will also stop."
        } else if self.transactions == 0 {
            "The changes are not in the database yet."
        } else {
            "The changes are not in the database yet. An open transaction will also roll back."
        };
        (
            format!("Discard {}?", changes(self.changes)),
            text,
            "Discard",
        )
    }
}

/// Asks before the user loses changes.
pub fn confirm_discard(
    unsaved: Unsaved,
    window: &mut Window,
    cx: &mut App,
    discard: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let discard = Rc::new(Cell::new(Some(discard)));
    let (title, text, button) = unsaved.question();
    window.open_alert_dialog(cx, move |alert, _, _| {
        let discard = discard.clone();
        alert
            .title(title.clone())
            .description(text)
            .show_cancel(true)
            .cancel_text("Keep editing")
            .ok_text(button)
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

pub fn statements(count: u64) -> String {
    match count {
        1 => "1 statement".into(),
        count => format!("{} statements", thousands(count)),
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
