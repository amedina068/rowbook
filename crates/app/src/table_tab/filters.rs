//! The filters of a table.

use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Target {
    /// The text can be in any column. The user does not have to know the columns.
    Any,
    Column(String),
    /// A condition in SQL.
    Sql,
}

impl Target {
    fn label(&self) -> String {
        match self {
            Self::Any => "Any column".into(),
            Self::Column(name) => name.clone(),
            Self::Sql => "SQL condition".into(),
        }
    }
}

pub(super) struct FilterRow {
    target: Target,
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
        target: Target,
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
            target,
            op,
            value,
            exact,
            _events: events,
        });
        cx.notify();
    }

    pub(super) fn toggle_filters(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        if self.structure.is_some() {
            self.show_rows(window, cx);
            // The filters that were open are visible again.
            self.show_filters = false;
        }
        self.show_filters = !self.show_filters;
        if !self.show_filters {
            self.focus(window, cx);
            return cx.notify();
        }
        if self.filters.is_empty() {
            self.add_filter(Target::Any, FilterOp::Contains, None, window, cx);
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
        self.structure = None;
        if values.is_empty() {
            return self.clear_filters(&ClearFilters, window, cx);
        }
        self.filters.clear();
        for (column, value) in values {
            let target = Target::Column(column);
            self.add_filter(target, FilterOp::Equal, Some(value), window, cx);
        }
        self.apply_filters(window, cx);
        self.from_link = true;
    }

    pub fn remove_link_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.from_link {
            self.clear_filters(&ClearFilters, window, cx);
        }
    }

    /// Removes all filters and gives the keys back to the table.
    pub(super) fn clear_filters(
        &mut self,
        _: &ClearFilters,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remove = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.filters.clear();
            this.show_filters = false;
            this.focus(window, cx);
            if !this.query.filters.is_empty() {
                this.apply_filters(window, cx);
            }
            cx.notify();
        };
        if self.query.filters.is_empty() {
            // The rows stay, so the changes also stay.
            return remove(self, window, cx);
        }
        self.guard(window, cx, remove);
    }

    pub(super) fn apply_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.from_link = false;
        let info = &self.grid.read(cx).delegate().info;
        let columns: Vec<_> = info.iter().map(|column| column.name.clone()).collect();
        let filters = self.filters.iter().filter_map(|row| {
            let value = row.value.read(cx).value().to_string();
            // An empty row has no effect, so the user does not have to remove it.
            let needs_value = !matches!(row.target, Target::Column(_)) || row.op.needs_value();
            let is_exact = |exact: &&Value| exact.display().unwrap_or_default() == value;
            let exact = row.exact.as_ref().filter(is_exact);
            Some(match &row.target {
                Target::Column(column) if row.op == FilterOp::Equal && exact.is_some() => {
                    Filter::Value {
                        column: column.clone(),
                        value: exact?.clone(),
                    }
                }
                _ if value.is_empty() && needs_value => return None,
                Target::Any => Filter::Any {
                    columns: columns.clone(),
                    value,
                },
                Target::Column(column) => Filter::Column {
                    column: column.clone(),
                    op: row.op,
                    value,
                },
                Target::Sql => Filter::Raw(value),
            })
        });
        self.query.filters = filters.collect();
        self.forget_count();
        self.scroll_to_top(cx);
        self.reload(window, cx);
    }

    fn set_target(&mut self, index: usize, target: Target, cx: &mut Context<Self>) {
        let info = &self.grid.read(cx).delegate().info;
        let is_number = info
            .iter()
            .any(|column| target == Target::Column(column.name.clone()) && column.is_numeric());
        let Some(filter) = self.filters.get_mut(index) else {
            return;
        };
        // A person who looks for customer 57 does not want customer 157.
        if matches!(filter.op, FilterOp::Contains | FilterOp::Equal) {
            filter.op = if is_number {
                FilterOp::Equal
            } else {
                FilterOp::Contains
            };
        }
        filter.target = target;
        cx.notify();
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
        let current = row.target.clone();
        let column = Button::new(("filter-column", index))
            .outline()
            .small()
            .label(current.label())
            .dropdown_caret(true)
            .dropdown_menu({
                let this = this.clone();
                move |menu, _, _| {
                    let columns = columns.iter().cloned().map(Target::Column);
                    let choices = [Target::Any].into_iter().chain(columns);
                    let choices = choices.chain([Target::Sql]);
                    choices.fold(menu.scrollable(true).max_h(px(360.)), |menu, choice| {
                        let this = this.clone();
                        let item = PopupMenuItem::new(choice.label())
                            .checked(choice == current)
                            .on_click(move |_, _, cx| {
                                this.update(cx, |this, cx| {
                                    this.set_target(index, choice.clone(), cx);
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
        let is_column = matches!(row.target, Target::Column(_));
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
            .when(is_column, |this| this.child(op))
            .child(
                div()
                    .flex_1()
                    .when(row.op.needs_value() || !is_column, |this| {
                        this.child(Input::new(&row.value).small().aria_label("Value"))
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
                this.add_filter(Target::Any, FilterOp::Contains, None, window, cx);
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
            .key_context("Filters")
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(rows)
            .child(h_flex().justify_between().child(add).child(apply))
    }
}
