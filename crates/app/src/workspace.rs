//! One connection: the list of queries and tables, the open item, and the command palette.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    command::{Command, CommandGroup, CommandState},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tablero_core::{DbObject, Error, QueryStore, SafeMode, SavedQuery, TableRef};

use crate::{
    actions::*,
    catalog::{Catalog, SharedCatalog},
    dialogs,
    palette::{Choice, object_icon, palette},
    query_tab::{QueryTab, SqlChanged},
    runtime,
    table_tab::TableTab,
    ui::{BAR_HEIGHT, content_bar},
    welcome::Session,
};

pub struct Closed;

impl EventEmitter<Closed> for Workspace {}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Item {
    Table(TableRef),
    Query(String),
}

enum SidebarRow {
    Title(SharedString),
    Query { id: String, title: SharedString },
    Object(DbObject),
}

pub struct Workspace {
    session: Session,
    catalog: SharedCatalog,
    store: QueryStore,
    queries: Vec<SavedQuery>,
    rows: Rc<Vec<SidebarRow>>,
    search: Entity<InputState>,
    /// Each item keeps its state, so the user can go to another item and come back.
    tables: HashMap<TableRef, (Entity<TableTab>, Subscription)>,
    editors: HashMap<String, (Entity<QueryTab>, Subscription)>,
    active: Option<Item>,
    previous: Option<Item>,
    load_error: Option<SharedString>,
    save_failed: bool,
    loaded: bool,
    focus: FocusHandle,
    task: Option<Task<()>>,
    _events: Subscription,
}

impl Workspace {
    pub fn new(
        session: Session,
        store: QueryStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let events = cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
            InputEvent::Change => this.update_rows(cx),
            InputEvent::PressEnter { .. } => this.open_first(window, cx),
            _ => {}
        });
        window.set_window_title(&session.config.title());
        let (queries, problem) = store.load();
        if let Some(error) = problem {
            window.push_notification(error.to_string(), cx);
        }
        let mut workspace = Self {
            session,
            catalog: Rc::new(Catalog::default().into()),
            store,
            queries,
            rows: Rc::default(),
            search,
            tables: HashMap::new(),
            editors: HashMap::new(),
            active: None,
            previous: None,
            load_error: None,
            save_failed: false,
            loaded: false,
            focus: cx.focus_handle(),
            task: None,
            _events: events,
        };
        workspace.focus.focus(window, cx);
        workspace.load_objects(cx);
        workspace
    }

    fn load_objects(&mut self, cx: &mut Context<Self>) {
        let driver = self.session.browse.clone();
        let work = runtime::run(async move { driver.objects().await });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            _ = this.update(cx, |this, cx| {
                this.loaded = true;
                match result {
                    Ok(objects) => {
                        *this.catalog.borrow_mut() = Catalog {
                            objects,
                            ..Default::default()
                        };
                        this.load_error = None;
                    }
                    Err(error) => this.load_error = Some(error.to_string().into()),
                }
                this.update_rows(cx);
            });
        }));
    }

    fn update_rows(&mut self, cx: &mut Context<Self>) {
        let search = self.search.read(cx).value().trim().to_lowercase();
        let found = |text: &str| text.to_lowercase().contains(&search);
        let mut rows = Vec::new();
        for query in self.queries.iter().filter(|query| found(&query.sql)) {
            if rows.is_empty() {
                rows.push(SidebarRow::Title("Queries".into()));
            }
            rows.push(SidebarRow::Query {
                id: query.id.clone(),
                title: query.title().to_string().into(),
            });
        }
        let has_queries = !rows.is_empty();
        let catalog = self.catalog.borrow();
        let schemas: HashSet<_> = catalog.objects.iter().map(|o| &o.table.schema).collect();
        let mut title: Option<&str> = None;
        for object in &catalog.objects {
            if !found(&object.table.name) {
                continue;
            }
            // One schema needs no name.
            let next = match object.table.schema.as_deref() {
                Some(schema) if schemas.len() > 1 => Some(schema),
                _ if has_queries => Some("Tables"),
                _ => None,
            };
            if next != title {
                title = next;
                rows.extend(next.map(|text| SidebarRow::Title(text.to_string().into())));
            }
            rows.push(SidebarRow::Object(object.clone()));
        }
        self.rows = Rc::new(rows);
        cx.notify();
    }

    // The open item

    fn show(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.as_ref() != Some(&item) {
            self.previous = self.active.replace(item);
            self.forget_empty_queries(cx);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(table) = self.active_table() {
            table.update(cx, |table, cx| table.focus(window, cx));
        } else if let Some(query) = self.active_query() {
            query.update(cx, |query, cx| query.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
    }

    pub fn open_table(&mut self, object: DbObject, window: &mut Window, cx: &mut Context<Self>) {
        let table = object.table.clone();
        let item = Item::Table(table.clone());
        if let Some((tab, _)) = self.tables.get(&table) {
            if self.active.as_ref() != Some(&item) {
                tab.update(cx, |tab, cx| tab.revisit(window, cx));
            }
        } else {
            let (session, catalog) = (self.session.clone(), self.catalog.clone());
            let tab = cx.new(|cx| TableTab::new(session, catalog, object, window, cx));
            // The sidebar shows a mark for changes, so draw it again with the table.
            let events = cx.observe(&tab, |_, _, cx| cx.notify());
            self.tables.insert(table, (tab, events));
        }
        self.show(item, window, cx);
    }

    fn open_query(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.queries.iter().find(|query| query.id == id) else {
            return;
        };
        if !self.editors.contains_key(&id) {
            let (session, catalog) = (self.session.clone(), self.catalog.clone());
            let sql = query.sql.clone();
            let tab = cx.new(|cx| QueryTab::new(session, catalog, sql, window, cx));
            let changed = id.clone();
            let events = cx.subscribe_in(&tab, window, move |this, _, event, window, cx| {
                let SqlChanged(sql) = event;
                this.save_query(&changed, sql, window, cx);
            });
            self.editors.insert(id.clone(), (tab, events));
        }
        self.show(Item::Query(id), window, cx);
    }

    fn new_query(&mut self, _: &NewQuery, window: &mut Window, cx: &mut Context<Self>) {
        // An empty query that is open is already a new query.
        if let Some(Item::Query(id)) = &self.active
            && self.queries.iter().any(|q| &q.id == id && q.is_empty())
        {
            return self.focus_active(window, cx);
        }
        let query = SavedQuery::new();
        let id = query.id.clone();
        self.queries.insert(0, query);
        self.open_query(id, window, cx);
        self.update_rows(cx);
    }

    /// Each change goes to the disk, so there is no command to save a query.
    fn save_query(&mut self, id: &str, sql: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.queries.iter_mut().find(|query| query.id == id) else {
            return;
        };
        query.sql = sql.to_string();
        let result = self.store.save(query);
        self.report(result, window, cx);
        self.update_rows(cx);
    }

    /// Shows a problem with the files one time, not for each key.
    fn report(&mut self, result: Result<(), Error>, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = &result
            && !self.save_failed
        {
            let message = format!("The query is not saved on this computer. {error}");
            window.push_notification(message, cx);
        }
        self.save_failed = result.is_err();
    }

    fn forget_empty_queries(&mut self, cx: &mut Context<Self>) {
        let active = self.active.clone();
        let keep = |id: &str| active == Some(Item::Query(id.to_string()));
        self.queries
            .retain(|query| !query.is_empty() || keep(&query.id));
        let queries = &self.queries;
        self.editors
            .retain(|id, _| queries.iter().any(|query| &query.id == id));
        self.update_rows(cx);
    }

    fn delete_query(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.store.remove(id);
        if result.is_err() {
            return self.report(result, window, cx);
        }
        self.queries.retain(|query| query.id != id);
        self.editors.remove(id);
        let deleted = Some(Item::Query(id.to_string()));
        if self.previous == deleted {
            self.previous = None;
        }
        if self.active == deleted {
            self.active = self.previous.take();
        }
        self.focus_active(window, cx);
        self.update_rows(cx);
    }

    fn confirm_delete_query(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.queries.iter().find(|query| query.id == id) else {
            return;
        };
        if query.is_empty() {
            return self.delete_query(&id, window, cx);
        }
        let title = format!("Delete “{}”?", dialogs::short(query.title()));
        let this = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (this, id) = (this.clone(), id.clone());
            alert
                .title(title.clone())
                .description("This removes the text of the query. The database does not change.")
                .show_cancel(true)
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    this.update(cx, |this, cx| this.delete_query(&id, window, cx));
                    true
                })
        });
    }

    fn open_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows.clone();
        for row in rows.iter() {
            match row {
                SidebarRow::Title(_) => {}
                SidebarRow::Query { id, .. } => return self.open_query(id.clone(), window, cx),
                SidebarRow::Object(object) => return self.open_table(object.clone(), window, cx),
            }
        }
    }

    fn go_back(&mut self, _: &GoBack, window: &mut Window, cx: &mut Context<Self>) {
        match self.previous.clone() {
            Some(Item::Table(table)) => {
                let object = self.tables.get(&table);
                if let Some(object) = object.map(|(tab, _)| tab.read(cx).object.clone()) {
                    self.open_table(object, window, cx);
                }
            }
            Some(Item::Query(id)) => self.open_query(id, window, cx),
            None => {}
        }
    }

    /// The changes of all tables that are not in the database.
    pub fn change_count(&self, cx: &App) -> usize {
        let tabs = self.tables.values();
        tabs.map(|(tab, _)| tab.read(cx).change_count(cx)).sum()
    }

    fn disconnect(&mut self, _: &SwitchConnection, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.change_count(cx);
        if count == 0 {
            return cx.emit(Closed);
        }
        let this = cx.entity();
        dialogs::confirm_discard(count, window, cx, move |_, cx| {
            this.update(cx, |_, cx| cx.emit(Closed));
        });
    }

    // Palette

    fn open_palette(&mut self, _: &OpenPalette, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let objects = Rc::new(self.catalog.borrow().objects.clone());
        let queries = Rc::new(self.queries.clone());
        let state = cx.new(|cx| CommandState::new(window, cx));
        let this = cx.entity();
        let first = Rc::new(Cell::new(true));
        window.open_dialog(cx, move |dialog, _, _| {
            let (objects, queries) = (objects.clone(), queries.clone());
            let (this, first, state) = (this.clone(), first.clone(), state.clone());
            dialog
                .close_button(false)
                .p_0()
                .w(px(560.))
                .content(move |content, window, cx| {
                    if first.replace(false) {
                        let state = state.clone();
                        window.defer(cx, move |window, cx| {
                            state.update(cx, |state, cx| state.focus(window, cx))
                        });
                    }
                    let this = this.clone();
                    let groups = palette(&objects, &queries, &state.read(cx).query(cx));
                    let items = groups.iter().map(|(label, choices)| {
                        let items = choices.iter().map(Choice::item);
                        CommandGroup::new().label(*label).items(items)
                    });
                    let command = items
                        .fold(Command::new(&state), Command::group)
                        .bordered(false)
                        // `palette` finds and sorts the items.
                        .filterable(false)
                        .on_query(|_, window, _| window.refresh())
                        .placeholder("Open a table, or run a command")
                        .on_confirm(move |index, window, cx| {
                            window.close_dialog(cx);
                            let choice = groups.get(index.section);
                            let choice = choice.and_then(|(_, choices)| choices.get(index.row));
                            let Some(choice) = choice.cloned() else {
                                return;
                            };
                            let this = this.clone();
                            // The dialog returns the focus first. Then the table can take it.
                            window.defer(cx, move |window, cx| {
                                this.update(cx, |this, cx| this.choose(choice, window, cx));
                            });
                        });
                    content.child(command)
                })
        });
    }

    fn choose(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            Choice::Table(object) => self.open_table(object, window, cx),
            Choice::Query(query) => self.open_query(query.id, window, cx),
            Choice::NewQuery => self.new_query(&NewQuery, window, cx),
            Choice::Reload => self.load_objects(cx),
            Choice::Switch => self.disconnect(&SwitchConnection, window, cx),
            Choice::Theme => crate::theme::toggle(cx),
        }
    }

    // Views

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
                Item::Query(id.clone()),
                IconName::SquareTerminal,
                title.clone(),
            ),
            SidebarRow::Object(object) => (
                Item::Table(object.table.clone()),
                object_icon(object),
                object.table.name.clone().into(),
            ),
        };
        let is_active = self.active.as_ref() == Some(&item);
        let changed = match &item {
            Item::Table(table) => self
                .tables
                .get(table)
                .is_some_and(|(tab, _)| tab.read(cx).change_count(cx) > 0),
            Item::Query(_) => false,
        };
        let object = match row {
            SidebarRow::Object(object) => Some(object.clone()),
            _ => None,
        };
        let opened = item.clone();
        let line = line
            .id(("item", index))
            .role(Role::Button)
            .aria_label(name.clone())
            .rounded(theme.radius)
            .cursor_pointer()
            .when(is_active, |this| {
                this.bg(theme.sidebar_accent).font_medium()
            })
            .when(!is_active, |this| {
                this.hover(|this| this.bg(theme.foreground.opacity(0.05)))
            })
            .on_click(
                cx.listener(move |this, _, window, cx| match (&opened, &object) {
                    (Item::Query(id), _) => this.open_query(id.clone(), window, cx),
                    (_, Some(object)) => this.open_table(object.clone(), window, cx),
                    _ => {}
                }),
            )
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
            .when(changed, |this| {
                this.child(
                    div()
                        .size_2()
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(theme.warning),
                )
            });
        let Item::Query(id) = item else {
            return line.into_any_element();
        };
        let this = cx.entity();
        line.context_menu(move |menu, _, _| {
            let (this, id) = (this.clone(), id.clone());
            menu.item(
                PopupMenuItem::new("Delete query…").on_click(move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        this.confirm_delete_query(id.clone(), window, cx);
                    });
                }),
            )
        })
        .into_any_element()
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
            .label(self.session.config.title())
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                let (reload, disconnect) = (this.clone(), this.clone());
                menu.label(version.clone())
                    .when(read_only, |menu| menu.label("Read-only"))
                    .item(
                        PopupMenuItem::new("Reload tables").on_click(move |_, _, cx| {
                            reload.update(cx, |this, cx| this.load_objects(cx));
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

    fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let message = match (&self.load_error, self.loaded) {
            (Some(error), _) => Some(error.clone()),
            (None, true) if self.catalog.borrow().objects.is_empty() => {
                Some("This database has no tables.".into())
            }
            (None, true) if self.rows.is_empty() => Some("No matches".into()),
            _ => None,
        };
        let is_error = self.load_error.is_some();
        let new_query = Button::new("new-query")
            .ghost()
            .small()
            .icon(IconName::SquarePen)
            .accessibility_label("New query")
            .tooltip_with_action("New query", &NewQuery, Some("Workspace"))
            .on_click(cx.listener(|this, _, window, cx| this.new_query(&NewQuery, window, cx)));
        v_flex()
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
                .flex_1()
                .px_2()
                .pb_2(),
            )
            .child(h_flex().p_2().child(self.render_connection(cx)))
    }

    fn render_content(&self, cx: &Context<Self>) -> Div {
        let content = div().size_full();
        if let Some(table) = self.active_table() {
            return content.child(table);
        }
        if let Some(query) = self.active_query() {
            return content.child(query);
        }
        content.child(
            v_flex()
                .size_full()
                .child(content_bar("", div(), div(), cx))
                .child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("Choose a table to see its rows."),
                ),
        )
    }

    pub fn active_table(&self) -> Option<Entity<TableTab>> {
        match self.active.as_ref()? {
            Item::Table(table) => Some(self.tables.get(table)?.0.clone()),
            Item::Query(_) => None,
        }
    }

    pub fn active_query(&self) -> Option<Entity<QueryTab>> {
        match self.active.as_ref()? {
            Item::Query(id) => Some(self.editors.get(id)?.0.clone()),
            Item::Table(_) => None,
        }
    }

    #[cfg(test)]
    pub fn queries(&self) -> &[SavedQuery] {
        &self.queries
    }

    #[cfg(test)]
    pub fn delete_active_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Item::Query(id)) = self.active.clone() {
            self.confirm_delete_query(id, window, cx);
        }
    }

    #[cfg(test)]
    pub fn objects(&self) -> Vec<DbObject> {
        self.catalog.borrow().objects.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(Self::open_palette))
            .on_action(cx.listener(Self::new_query))
            .on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::disconnect))
            .child(
                h_resizable("workspace")
                    .child(
                        resizable_panel()
                            .size(px(232.))
                            .size_range(px(180.)..px(480.))
                            .child(self.render_sidebar(cx)),
                    )
                    .child(resizable_panel().child(self.render_content(cx))),
            )
    }
}
