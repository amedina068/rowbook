//! The full value of the selected cell. A long text, a text with line breaks, and JSON do not fit in
//! the grid.

use gpui_kit::component::input::{Textarea, TextareaState};
use rowbook_core::export::indent_json;

use super::*;

/// The text area is slow with a longer text.
const MAX_CHARS: usize = 200_000;

pub(super) struct ValuePanel {
    row: usize,
    column: usize,
    pub(super) input: Entity<TextareaState>,
    /// The text before the user changes it.
    shown: String,
    is_json: bool,
    /// A reason that the user cannot change the value here.
    note: Option<&'static str>,
    _events: Subscription,
}

impl ValuePanel {
    pub(super) fn is_changed(&self, cx: &App) -> bool {
        self.note.is_none() && *self.input.read(cx).value() != self.shown
    }
}

impl TableTab {
    pub(super) fn toggle_panel(
        &mut self,
        _: &ShowValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_edit(true, window, cx);
        self.show_panel = !self.show_panel;
        if !self.show_panel {
            self.focus(window, cx);
        }
        self.update_panel(window, cx);
        self.show_selected_column(window, cx);
    }

    /// The panel makes the grid narrower, so the selected cell can go out of view.
    fn show_selected_column(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, |this, _, cx| {
            this.grid.update(cx, |grid, cx| {
                if let TableSelection::Cell(_, column) = grid.selection() {
                    grid.scroll_to_col(column, cx);
                }
            });
        });
    }

    /// Opens the panel and puts the cursor in it.
    pub(super) fn edit_in_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_panel = true;
        self.update_panel(window, cx);
        self.show_selected_column(window, cx);
        if let Some(panel) = &self.panel {
            panel.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Shows the value of the selected cell.
    pub(super) fn update_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = None;
        cx.notify();
        if !self.show_panel {
            return;
        }
        let TableSelection::Cell(row, column) = self.grid.read(cx).selection() else {
            return;
        };
        let grid = self.grid.read(cx).delegate();
        if row >= grid.row_total() || column >= grid.info.len() {
            return;
        }
        let text = grid.text(row, column).unwrap_or_default();
        let is_long = text.chars().nth(MAX_CHARS).is_some();
        let note = if is_long {
            Some("This value is too long to change here.")
        } else if grid.can_edit(row, column) {
            None
        } else if matches!(grid.value(row, column), Some(Value::Blob(_))) {
            Some("Binary value. Rowbook does not change it.")
        } else if grid.info[column].generated {
            Some("The database generates this value.")
        } else if grid.changes.is_deleted(row) {
            Some("The save deletes this row.")
        } else {
            Some("Read-only")
        };
        let json = if is_long { None } else { indent_json(&text) };
        let is_json = json.is_some();
        let shown = json.unwrap_or_else(|| text.chars().take(MAX_CHARS).collect());
        let input = cx.new(|cx|
            // Enter ends the edit, as in a cell. Shift-Enter adds a line.
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .default_value(shown.clone()));
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            // The number of changes is in the bar.
            InputEvent::Change => cx.notify(),
            InputEvent::Blur => this.keep_panel(window, cx),
            InputEvent::PressEnter { .. } => {
                this.keep_panel(window, cx);
                this.focus(window, cx);
            }
            _ => {}
        });
        self.panel = Some(ValuePanel {
            row,
            column,
            input,
            shown,
            is_json,
            note,
            _events: events,
        });
    }

    /// Stages the text of the panel.
    pub(super) fn keep_panel(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        // A load replaces the rows, so the text has no safe place.
        if !self.is_idle() {
            return;
        }
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.is_changed(cx)) else {
            return;
        };
        let text = panel.input.read(cx).value().to_string();
        panel.shown.clone_from(&text);
        let (row, column) = (panel.row, panel.column);
        self.set(row, column, NewValue::Text(text), cx);
    }

    /// Returns to the value from before the edit.
    pub(super) fn revert_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_panel(window, cx);
        self.focus(window, cx);
    }

    pub(super) fn render_panel(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let close = Button::new("close-panel")
            .ghost()
            .xsmall()
            .icon(IconName::X)
            .accessibility_label("Close the value panel")
            .tooltip_with_action("Close", &ShowValue, Some("Grid"))
            .on_click(cx.listener(|this, _, window, cx| {
                this.keep_panel(window, cx);
                this.toggle_panel(&ShowValue, window, cx);
            }));
        let grid = self.grid.read(cx).delegate();
        let info = self.panel.as_ref().and_then(|p| grid.info.get(p.column));
        let name = info.map_or("Value".into(), |info| info.name.clone());
        let title = v_flex()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_sm()
                    .font_medium()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(name),
            )
            .children(info.map(|info| {
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(info.data_type.clone())
            }));
        let body = match &self.panel {
            None => div()
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Select a cell to see its value."),
            Some(panel) => {
                let mark = grid.mark(panel.row, panel.column);
                let can_type = panel.note.is_none();
                let hint = can_type.then_some("↵ keeps the text, ⇧↵ adds a line");
                let note = panel.note.or(mark).or(hint);
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .children(note.map(|note| {
                        div()
                            .px_3()
                            .pb_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(note)
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .px_1()
                            .when(panel.is_json, |this| {
                                this.font_family(theme.mono_font_family.clone())
                            })
                            .child(
                                Textarea::new(&panel.input)
                                    .h(relative(1.))
                                    .appearance(false)
                                    .readonly(panel.note.is_some() || !self.is_idle())
                                    .aria_label("Value"),
                            ),
                    )
            }
        };
        v_flex()
            .key_context("ValuePanel")
            .size_full()
            .border_l_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(title)
                    .child(close),
            )
            .child(body)
    }
}
