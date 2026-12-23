//! The structure of the table: its columns, its foreign keys, and its indexes. It is only for
//! reading.

use rowbook_core::IndexInfo;

use super::*;

pub(super) enum Structure {
    Loading,
    Ready {
        columns: Vec<ColumnInfo>,
        foreign_keys: Vec<ForeignKey>,
        indexes: Vec<IndexInfo>,
    },
    Error(SharedString),
}

impl TableTab {
    pub(super) fn toggle_structure(
        &mut self,
        _: &ShowStructure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.structure.is_some() {
            return self.show_rows(window, cx);
        }
        self.finish_edit(true, window, cx);
        self.load_structure(window, cx);
        self.structure_focus.focus(window, cx);
    }

    /// Goes from the structure to the rows.
    pub(super) fn show_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.structure.take().is_some() {
            self.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn load_structure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.structure = Some(Structure::Loading);
        cx.notify();
        let driver = self.session.browse.clone();
        let table = self.object.table.clone();
        let turn = self.session.turn.clone();
        let work = runtime::run(async move {
            let _turn = turn.lock().await;
            Ok::<_, Error>(Structure::Ready {
                columns: driver.columns(&table).await?,
                foreign_keys: driver.foreign_keys(&table).await?,
                indexes: driver.indexes(&table).await?,
            })
        });
        self.structure_load = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update(cx, |this, cx| {
                // The user can go back to the rows before the answer.
                if this.structure.is_some() {
                    let error = |error: Error| Structure::Error(error.to_string().into());
                    this.structure = Some(result.unwrap_or_else(error));
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn render_structure(
        &self,
        structure: &Structure,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let content = match structure {
            Structure::Loading => div().child(Spinner::new()),
            Structure::Error(error) => div().text_color(theme.danger).child(error.clone()),
            Structure::Ready {
                columns,
                foreign_keys,
                indexes,
            } => v_flex()
                .gap_8()
                .child(self.render_columns(columns, foreign_keys, cx))
                .when(!indexes.is_empty(), |this| {
                    this.child(render_indexes(indexes, cx))
                }),
        };
        div()
            .id("structure")
            .key_context("Structure")
            .track_focus(&self.structure_focus)
            .on_action(cx.listener(|this, _: &CancelEdit, window, cx| this.show_rows(window, cx)))
            .size_full()
            .overflow_y_scroll()
            // The text aligns with the title of the bar.
            .px(px(27.))
            .py_4()
            .text_sm()
            .child(content)
    }

    fn render_columns(
        &self,
        columns: &[ColumnInfo],
        foreign_keys: &[ForeignKey],
        cx: &Context<Self>,
    ) -> Div {
        let muted = cx.theme().muted_foreground;
        let rows = columns.iter().enumerate().map(|(index, column)| {
            // A key with one column says more about this column than a key with many.
            let keys = foreign_keys.iter();
            let key = keys
                .filter(|key| key.columns.contains(&column.name))
                .min_by_key(|key| key.columns.len());
            let link = key.map(|key| {
                let position = key.columns.iter().position(|name| *name == column.name);
                let other = position.and_then(|position| key.references.get(position));
                let label = format!("{}.{}", key.table.name, other.map_or("", |name| name));
                let table = key.table.clone();
                Button::new(("reference", index))
                    .link()
                    .small()
                    .p_0()
                    .icon(IconName::ArrowUpRight)
                    .label(label)
                    .tooltip("Open this table")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(OpenRow {
                            table: table.clone(),
                            values: Vec::new(),
                        });
                    }))
            });
            let default = match &column.default {
                Some(default) if column.generated => format!("generated: {default}"),
                _ if column.generated => "generated".into(),
                Some(default) => default.clone(),
                None => String::new(),
            };
            line(cx)
                .child(
                    cell(3.)
                        .child(short_text(column.name.clone()).font_medium())
                        .when(column.is_key(), |this| {
                            this.child(
                                Icon::new(IconName::KeyRound)
                                    .size_3()
                                    .flex_shrink_0()
                                    .text_color(muted),
                            )
                        }),
                )
                .child(cell(3.).child(short_text(column.data_type.clone())))
                .child(
                    cell(1.5)
                        .text_color(muted) // SQLite says that a key can be NULL, but it gives a number to it.
                        .child(if column.nullable && !column.is_key() {
                            "Yes"
                        } else {
                            "No"
                        }),
                )
                .child(cell(3.).text_color(muted).child(short_text(default)))
                .child(cell(3.).children(link))
        });
        v_flex()
            .child(header(
                &[
                    ("Column", 3.),
                    ("Type", 3.),
                    ("Allows NULL", 1.5),
                    ("Default", 3.),
                    ("Refers to", 3.),
                ],
                cx,
            ))
            .children(rows)
    }
}

fn render_indexes(indexes: &[IndexInfo], cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let has_condition = indexes.iter().any(|index| index.condition.is_some());
    let rows = indexes.iter().map(|index| {
        let kind = match (index.primary, index.unique) {
            (true, _) => "Primary key",
            (_, true) => "Unique",
            _ => "",
        };
        let condition = index.condition.clone().unwrap_or_default();
        line(cx)
            .child(cell(3.).child(short_text(index.name.clone()).font_medium()))
            .child(cell(4.5).child(short_text(index.columns.join(", "))))
            .child(cell(3.).text_color(muted).child(kind))
            .child(cell(3.).text_color(muted).child(short_text(condition)))
    });
    v_flex()
        .child(header(
            &[
                ("Index", 3.),
                ("Columns", 4.5),
                ("Kind", 3.),
                (if has_condition { "Condition" } else { "" }, 3.),
            ],
            cx,
        ))
        .children(rows)
}

/// The widths are parts of the line, so the columns of all lines align.
fn cell(width: f32) -> Div {
    h_flex()
        .flex_basis(px(0.))
        .flex_grow(width)
        .min_w_0()
        .gap_1()
        .pr_3()
}

fn line(cx: &App) -> Div {
    h_flex()
        .w_full()
        .h(px(30.))
        .border_b_1()
        .border_color(cx.theme().border.opacity(0.6))
}

fn header(titles: &[(&'static str, f32)], cx: &App) -> Div {
    let titles = titles
        .iter()
        .map(|(title, width)| cell(*width).child(*title));
    line(cx)
        .text_xs()
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .children(titles)
}
