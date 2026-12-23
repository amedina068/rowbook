//! The filters of a table.

use super::*;

pub(super) struct FilterRow {
    /// `None` is a condition in SQL.
    column: Option<String>,
    op: FilterOp,
    value: Entity<InputState>,
    /// The value of a cell. It has a type, so the filter also finds binary values. It is valid until
    /// the user changes the text.
    exact: Option<Value>,
    _events: Subscription,
}

impl TableTab {
    pub(super) fn add_filter(
        &mut self,
        column: Option<String>,
        op: FilterOp,
        exact: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = exact.as_ref().and_then(Value::display).unwrap_or_default();
        let value = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Value")
                .default_value(value)
        });
        let events = cx.subscribe_in(&value, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.guard(window, cx, Self::apply_filters);
            }
        });
        self.show_filters = true;
        self.filters.push(FilterRow {
            column,
            op,
            value,
            exact,
            _events: events,
        });
        cx.notify();
    }

    pub(super) fn toggle_filters(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.show_filters = !self.show_filters;
        if !self.show_filters {
            self.focus(window, cx);
            return cx.notify();
        }
        if self.filters.is_empty() {
            // Most searches are for a text, so start at the first column that is not the key.
            let info = &self.grid.read(cx).delegate().info;
            let column = info.iter().find(|column| !column.is_key());
            let column = column.or(info.first()).map(|column| column.name.clone());
            self.add_filter(column, FilterOp::Contains, None, window, cx);
        }
        if let Some(filter) = self.filters.last() {
            filter.value.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    /// Replaces all filters with one value for each column.
    pub fn show_rows_with(
        &mut self,
        values: Vec<(String, Value)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.filters.clear();
        for (column, value) in values {
            self.add_filter(Some(column), FilterOp::Equal, Some(value), window, cx);
        }
        self.apply_filters(window, cx);
    }

    pub(super) fn apply_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.filters.iter().filter_map(|row| {
            let value = row.value.read(cx).value().to_string();
            let is_exact = |exact: &&Value| exact.display().unwrap_or_default() == value;
            match &row.column {
                Some(column) if row.op == FilterOp::Equal => {
                    if let Some(exact) = row.exact.as_ref().filter(is_exact) {
                        return Some(Filter::Value {
                            column: column.clone(),
                            value: exact.clone(),
                        });
                    }
                    (!value.is_empty()).then(|| Filter::Column {
                        column: column.clone(),
                        op: row.op,
                        value,
                    })
                }
                // An empty row has no effect, so the user does not have to remove it.
                _ if value.is_empty() && row.op.needs_value() => None,
                Some(column) => Some(Filter::Column {
                    column: column.clone(),
                    op: row.op,
                    value,
                }),
                None => Some(Filter::Raw(value)),
            }
        });
        self.query.filters = filters.collect();
        self.forget_count();
        self.scroll_to_top(cx);
        self.reload(window, cx);
    }

    fn remove_filter(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.guard(window, cx, move |this, window, cx| {
            if index < this.filters.len() {
                this.filters.remove(index);
            }
            this.show_filters = !this.filters.is_empty();
            this.apply_filters(window, cx);
        });
    }

    fn render_filter(&self, index: usize, row: &FilterRow, cx: &Context<Self>) -> Div {
        let this = cx.entity();
        let columns: Vec<String> = {
            let info = &self.grid.read(cx).delegate().info;
            info.iter().map(|column| column.name.clone()).collect()
        };
        let current = row.column.clone();
        let label = current.clone().unwrap_or("SQL condition".into());
        let column = Button::new(("filter-column", index))
            .outline()
            .small()
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu({
                let this = this.clone();
                move |menu, _, _| {
                    let choices = columns.iter().cloned().map(Some).chain([None]);
                    choices.fold(menu.scrollable(true).max_h(px(360.)), |menu, choice| {
                        let this = this.clone();
                        let label = choice.clone().unwrap_or("SQL condition".into());
                        let item = PopupMenuItem::new(label)
                            .checked(choice == current)
                            .on_click(move |_, _, cx| {
                                this.update(cx, |this, cx| {
                                    this.filters[index].column = choice.clone();
                                    if choice.is_none() {
                                        this.filters[index].op = FilterOp::Equal;
                                    }
                                    cx.notify();
                                });
                            });
                        menu.item(item)
                    })
                }
            });
        let current = row.op;
        let op = Button::new(("filter-op", index))
            .outline()
            .small()
            .label(current.label())
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                FilterOp::ALL.iter().fold(menu, |menu, &op| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(op.label())
                        .checked(op == current)
                        .on_click(move |_, _, cx| {
                            this.update(cx, |this, cx| {
                                this.filters[index].op = op;
                                cx.notify();
                            });
                        });
                    menu.item(item)
                })
            });
        let remove = Button::new(("filter-remove", index))
            .ghost()
            .small()
            .icon(IconName::X)
            .accessibility_label("Remove filter")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.remove_filter(index, window, cx);
            }));
        h_flex()
            .gap_2()
            .child(column)
            .when(row.column.is_some(), |this| this.child(op))
            .child(
                div()
                    .flex_1()
                    .when(row.op.needs_value() || row.column.is_none(), |this| {
                        this.child(Input::new(&row.value).small())
                    }),
            )
            .child(remove)
    }

    pub(super) fn render_filters(&self, cx: &Context<Self>) -> Div {
        let rows: Vec<_> = self
            .filters
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_filter(index, row, cx))
            .collect();
        let add = Button::new("filter-add")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .label("Add filter")
            .on_click(cx.listener(|this, _, window, cx| {
                let column = this.filters.last().and_then(|row| row.column.clone());
                this.add_filter(column, FilterOp::Contains, None, window, cx);
                if let Some(filter) = this.filters.last() {
                    filter.value.update(cx, |input, cx| input.focus(window, cx));
                }
            }));
        let apply = Button::new("filter-apply")
            .outline()
            .small()
            .label("Apply")
            .on_click(cx.listener(|this, _, window, cx| {
                this.guard(window, cx, Self::apply_filters);
            }));
        v_flex()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(rows)
            .child(h_flex().justify_between().child(add).child(apply))
    }
}
