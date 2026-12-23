//! The sidebar: the database, the search field, the queries, the tables, and the connection.

use super::*;

impl Workspace {
    fn render_sidebar_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let rows = self.rows.clone();
        range
            .filter_map(|index| Some(self.render_sidebar_row(index, rows.get(index)?, cx)))
            .collect()
    }

    fn render_sidebar_row(&self, index: usize, row: &SidebarRow, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let line = h_flex().h_7().w_full().px_2().gap_2().text_sm();
        let (item, icon, name) = match row {
            SidebarRow::Title(name) => {
                return line
                    .items_end()
                    .pb_1()
                    .text_xs()
                    .font_medium()
                    .text_color(theme.muted_foreground)
                    .child(name.clone())
                    .into_any_element();
            }
            SidebarRow::Query { id, title } => (
                Some(Item::Query(id.clone())),
                IconName::SquareTerminal,
                title.clone(),
            ),
            SidebarRow::Object(object) => (
                Some(Item::Table(object.table.clone())),
                object_icon(object),
                object.table.name.clone().into(),
            ),
            SidebarRow::Database(name) => (None, IconName::Database, name.clone()),
        };
        let is_active = item.is_some() && self.active == item;
        let changed = match &item {
            Some(Item::Table(table)) => self
                .tables
                .get(table)
                .is_some_and(|(tab, _)| tab.read(cx).change_count(cx) > 0),
            Some(Item::Query(id)) => self
                .editors
                .get(id)
                .is_some_and(|(tab, _)| tab.read(cx).in_transaction()),
            None => false,
        };
        let runs = match &item {
            Some(Item::Query(id)) => self
                .editors
                .get(id)
                .is_some_and(|(tab, _)| !tab.read(cx).is_idle()),
            Some(Item::Table(_)) => false,
            None => self.opens(&name),
        };
        let opened = row.clone();
        let renamed = item.clone();
        let line = line
            .id(("item", index))
            .role(Role::Button)
            .aria_label(name.clone())
            .rounded(theme.radius)
            .cursor_pointer()
            .border_1()
            .border_color(if self.marked == Some(index) {
                theme.primary
            } else {
                transparent_black()
            })
            .when(is_active, |this| {
                this.bg(theme.sidebar_accent).font_medium()
            })
            .when(!is_active, |this| {
                this.hover(|this| this.bg(theme.foreground.opacity(0.05)))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2
                    && let Some(Item::Query(id)) = renamed.clone()
                {
                    return this.rename_query(id, window, cx);
                }
                this.open_sidebar_row(opened.clone(), window, cx);
            }))
            .child(
                Icon::new(icon)
                    .size_3p5()
                    .flex_shrink_0()
                    .text_color(if is_active {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(name),
            )
            .when(runs, |this| this.child(Spinner::new().xsmall()))
            .when(changed && !runs, |this| {
                this.child(
                    div()
                        .size_2()
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(theme.warning),
                )
            });
        let Some(Item::Query(id)) = item else {
            return line.into_any_element();
        };
        let this = cx.entity();
        line.context_menu(move |menu, _, _| {
            let (this, id) = (this.clone(), id.clone());
            let (renamed, name) = (this.clone(), id.clone());
            menu.item(
                PopupMenuItem::new("Rename query").on_click(move |_, window, cx| {
                    renamed.update(cx, |this, cx| {
                        this.rename_query(name.clone(), window, cx);
                    });
                }),
            )
            .item(
                PopupMenuItem::new("Delete query…").on_click(move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        this.confirm_delete_query(id.clone(), window, cx);
                    });
                }),
            )
        })
        .into_any_element()
    }

    pub(super) fn opens(&self, database: &str) -> bool {
        matches!(&self.switching, Some((name, _)) if name == database)
    }

    /// The database that is open. It looks like a field, so the user sees that it can change.
    fn render_database(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let name = &self.session.config.database;
        let (label, color) = match &self.switching {
            Some((name, _)) => (name.clone(), theme.muted_foreground),
            None if name.is_empty() => ("Choose a database".into(), theme.muted_foreground),
            None => (name.clone().into(), theme.sidebar_foreground),
        };
        let icon = if self.switching.is_some() {
            Spinner::new().xsmall().into_any_element()
        } else {
            Icon::new(IconName::Database)
                .size_3p5()
                .flex_shrink_0()
                .text_color(theme.muted_foreground)
                .into_any_element()
        };
        Button::new("database")
            .outline()
            .small()
            .w_full()
            .accessibility_label(format!("Database: {label}"))
            .tooltip_with_action("Switch database", &SwitchDatabase, Some("Workspace"))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(icon)
                    .child(short_text(label).flex_1().text_color(color).text_left())
                    .child(
                        Icon::new(IconName::ChevronsUpDown)
                            .size_3()
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground),
                    ),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_databases(&SwitchDatabase, window, cx);
            }))
    }

    pub(super) fn new_query_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .small()
            .icon(IconName::SquareTerminal)
            .label(label)
            .tooltip_with_action("New query", &NewQuery, Some("Workspace"))
            .on_click(cx.listener(|this, _, window, cx| this.new_query(&NewQuery, window, cx)))
    }

    /// The connection is at the bottom, because the user seldom changes it.
    fn render_connection(&self, cx: &Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let version = self.session.version.clone();
        let read_only = self.session.config.safe_mode == SafeMode::ReadOnly;
        let icon = if read_only {
            IconName::Lock
        } else {
            IconName::Database
        };
        Button::new("connection")
            .ghost()
            .small()
            .icon(icon)
            .accessibility_label(self.session.config.title())
            .tooltip(self.session.config.title())
            .min_w_0()
            .child(short_text(self.session.config.title()))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                let (reload, disconnect) = (this.clone(), this.clone());
                let commands = this.clone();
                menu.label(version.clone())
                    .when(read_only, |menu| menu.label("Read-only"))
                    .item(
                        PopupMenuItem::new("All commands…").on_click(move |_, window, cx| {
                            commands.update(cx, |this, cx| {
                                this.open_palette(&OpenPalette, window, cx);
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new("Switch light and dark")
                            .on_click(|_, _, cx| crate::theme::toggle(cx)),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("Reload tables").on_click(move |_, window, cx| {
                            reload.update(cx, |this, cx| this.load_objects(window, cx));
                        }),
                    )
                    .item(
                        PopupMenuItem::new("Switch connection").on_click(move |_, window, cx| {
                            disconnect.update(cx, |this, cx| {
                                this.disconnect(&SwitchConnection, window, cx);
                            });
                        }),
                    )
            })
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let message = match (&self.load_error, self.loaded) {
            (Some(error), _) => Some(error.clone()),
            (None, true) if self.session.needs_database() => {
                let is_empty = self.session.databases.is_empty();
                is_empty.then(|| "This server has no databases.".into())
            }
            (None, true) if self.catalog.borrow().objects.is_empty() => {
                Some("This database has no tables.".into())
            }
            (None, true) if self.rows.is_empty() => Some("No matches".into()),
            _ => None,
        };
        let is_error = self.load_error.is_some();
        let new_query = self.new_query_button("new-query", "SQL", cx).ghost();
        // Without an open database, the list below already shows the databases.
        let has_databases = !self.session.databases.is_empty() && !self.session.needs_database();
        v_flex()
            .key_context("Sidebar")
            .on_action(cx.listener(|this, _: &SidebarUp, _, cx| this.move_mark(false, cx)))
            .on_action(cx.listener(|this, _: &SidebarDown, _, cx| this.move_mark(true, cx)))
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(
                div().id("sidebar-bar").child(
                    TitleBar::new()
                        .window_controls(false)
                        .h(BAR_HEIGHT)
                        .bg(theme.sidebar)
                        .border_b_0()
                        .child(h_flex().w_full().justify_end().pr_2().child(new_query)),
                ),
            )
            .when(has_databases, |this| {
                this.child(div().px_2().pb_2().child(self.render_database(cx)))
            })
            .child(
                div().px_2().pb_2().child(
                    Input::new(&self.search)
                        .small()
                        .appearance(false)
                        .rounded(theme.radius)
                        .bg(theme.foreground.opacity(0.05))
                        .cleanable(true)
                        .prefix(
                            Icon::new(IconName::Search)
                                .size_3p5()
                                .text_color(theme.muted_foreground),
                        ),
                ),
            )
            .children(message.map(|text| {
                div()
                    .px_4()
                    .py_2()
                    .text_sm()
                    .text_color(if is_error {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .child(text)
            }))
            .child(
                uniform_list(
                    "items",
                    self.rows.len(),
                    cx.processor(Self::render_sidebar_rows),
                )
                .track_scroll(&self.list)
                .flex_1()
                .px_2()
                .pb_2(),
            )
            .children(self.render_job(cx))
            .child(
                h_flex()
                    .p_2()
                    .children(color_mark(&self.session.config, cx).map(|mark| mark.ml_2()))
                    .child(self.render_connection(cx)),
            )
    }
}
