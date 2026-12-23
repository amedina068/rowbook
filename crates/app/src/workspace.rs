//! One connection: the list of queries and tables, the open item, and the command palette.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    time::Duration,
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
    spinner::Spinner,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tablero_core::{DbObject, Error, LastItem, QueryStore, SafeMode, SavedQuery, TableRef};

use crate::{
    actions::*,
    catalog::{Catalog, SharedCatalog},
    dialogs::{self, Unsaved},
    palette::{Choice, Groups, Place, databases, object_icon, palette},
    query_tab::{QueryTab, SqlChanged},
    runtime,
    table_tab::{OpenRow, SAVING, TableTab},
    ui::{BAR_HEIGHT, color_mark, content_bar, short_text},
    welcome::Session,
};

/// A pause of this length in the typing writes the query to the disk.
const SAVE_DELAY: Duration = Duration::from_millis(400);

pub struct Closed;

impl EventEmitter<Closed> for Workspace {}

/// The user chose another database of the same server.
pub struct Switched(pub Session);

impl EventEmitter<Switched> for Workspace {}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Item {
    Table(TableRef),
    Query(String),
}

#[derive(Clone)]
enum SidebarRow {
    Title(SharedString),
    Query { id: String, title: SharedString },
    Object(DbObject),
    Database(SharedString),
}

pub struct Workspace {
    session: Session,
    catalog: SharedCatalog,
    store: QueryStore,
    queries: Vec<SavedQuery>,
    rows: Rc<Vec<SidebarRow>>,
    search: Entity<InputState>,
    /// The row that the arrow keys selected while the search has the focus.
    marked: Option<usize>,
    list: UniformListScrollHandle,
    /// Each item keeps its state, so the user can go to another item and come back.
    tables: HashMap<TableRef, (Entity<TableTab>, [Subscription; 2])>,
    editors: HashMap<String, (Entity<QueryTab>, [Subscription; 2])>,
    active: Option<Item>,
    previous: Option<Item>,
    load_error: Option<SharedString>,
    save_failed: bool,
    /// The queries with text that is not on the disk yet.
    unwritten: HashSet<String>,
    write: Option<Task<()>>,
    loaded: bool,
    focus: FocusHandle,
    task: Option<Task<()>>,
    /// The database that opens now.
    switching: Option<(SharedString, Task<()>)>,
    _events: Vec<Subscription>,
}

impl Workspace {
    pub fn new(
        session: Session,
        store: QueryStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search tables and queries"));
        let events = cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
            InputEvent::Change => this.update_rows(cx),
            InputEvent::PressEnter { .. } => this.open_marked(window, cx),
            InputEvent::Blur => {
                this.marked = None;
                cx.notify();
            }
            _ => {}
        });
        let quit = cx.on_app_quit(|this, _| {
            _ = this.write_queries();
            async {}
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.load_new_queries(cx);
            }
        });
        let title = session.config.title();
        window.set_window_title(&match session.config.database.as_str() {
            name if !session.databases.is_empty() && !name.is_empty() => {
                format!("{name} · {title}")
            }
            _ => title,
        });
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
            marked: None,
            list: UniformListScrollHandle::new(),
            tables: HashMap::new(),
            editors: HashMap::new(),
            active: None,
            previous: None,
            load_error: None,
            save_failed: false,
            unwritten: HashSet::new(),
            write: None,
            loaded: false,
            focus: cx.focus_handle(),
            task: None,
            switching: None,
            _events: vec![events, quit, activation],
        };
        workspace.focus.focus(window, cx);
        workspace.load_objects(window, cx);
        if workspace.session.config.agent_access {
            workspace.watch_queries(cx);
        }
        workspace
    }

    /// Opens the item from the last time. It shows a query, but it does not run the query.
    fn open_last_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An item that the user opened during the load has priority.
        if self.active.is_some() {
            return;
        }
        match self.store.last_item() {
            Some(LastItem::Query(id)) => self.open_query(id, window, cx),
            Some(LastItem::Table { schema, name }) => {
                let object = {
                    let catalog = self.catalog.borrow();
                    let mut objects = catalog.objects.iter();
                    let is_last = |o: &&DbObject| o.table.schema == schema && o.table.name == name;
                    objects.find(is_last).cloned()
                };
                if let Some(object) = object {
                    self.open_table(object, window, cx);
                }
            }
            None => {}
        }
    }

    fn load_objects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_new_queries(cx);
        let driver = self.session.browse.clone();
        let needs_database = self.session.needs_database();
        let work = runtime::run(async move {
            let databases = driver.databases().await?.names;
            // Without a database, MySQL gives the tables of all databases in one list.
            let objects = match needs_database {
                true => Vec::new(),
                false => driver.objects().await?,
            };
            Ok::<_, Error>((databases, objects))
        });
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                let is_first = !this.loaded;
                this.loaded = true;
                match result {
                    Ok((databases, objects)) => {
                        this.session.databases = databases;
                        *this.catalog.borrow_mut() = Catalog {
                            objects,
                            ..Default::default()
                        };
                        this.load_error = None;
                    }
                    Err(error) => this.load_error = Some(error.to_string().into()),
                }
                this.update_rows(cx);
                if is_first {
                    this.open_last_item(window, cx);
                }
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
        drop(catalog);
        if self.session.needs_database() {
            let names = self.session.databases.iter().filter(|name| found(name));
            let names: Vec<_> = names
                .map(|name| SidebarRow::Database(name.clone().into()))
                .collect();
            if !names.is_empty() {
                rows.push(SidebarRow::Title("Databases".into()));
                rows.extend(names);
            }
        }
        self.rows = Rc::new(rows);
        self.marked = None;
        cx.notify();
    }

    // The open item

    fn show(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.as_ref() != Some(&item) {
            let last = match &item {
                Item::Table(table) => LastItem::Table {
                    schema: table.schema.clone(),
                    name: table.name.clone(),
                },
                Item::Query(id) => LastItem::Query(id.clone()),
            };
            // Without this file, the user opens the item again. That is not an error.
            _ = self.store.save_last_item(&last);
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
            let changes = cx.observe(&tab, |_, _, cx| cx.notify());
            let links = cx.subscribe_in(&tab, window, |this, _, event, window, cx| {
                this.open_row(event, window, cx);
            });
            self.tables.insert(table, (tab, [changes, links]));
        }
        self.show(item, window, cx);
    }

    /// Opens another table with a filter for one row.
    fn open_row(&mut self, row: &OpenRow, window: &mut Window, cx: &mut Context<Self>) {
        let object = {
            let catalog = self.catalog.borrow();
            let is_same = |table: &TableRef| {
                table.name == row.table.name
                    && (table.schema == row.table.schema || row.table.schema.is_none())
            };
            let mut objects = catalog.objects.iter();
            objects.find(|object| is_same(&object.table)).cloned()
        };
        let Some(object) = object else {
            let message = format!("You cannot read the table {}.", row.table.name);
            return window.push_notification(message, cx);
        };
        let table = object.table.clone();
        let open = self.tables.get(&table);
        if open.is_some_and(|(tab, _)| tab.read(cx).change_count(cx) > 0) {
            let message = format!(
                "The table {} has changes. Save or discard them first.",
                table.name
            );
            return window.push_notification(message, cx);
        }
        self.open_table(object, window, cx);
        if let Some((tab, _)) = self.tables.get(&table) {
            let values = row.values.clone();
            // The current table can be the target, and it is not free yet.
            cx.defer_in(window, {
                let tab = tab.clone();
                move |_, window, cx| {
                    tab.update(cx, |tab, cx| {
                        tab.show_rows_with(values, window, cx);
                        tab.focus(window, cx);
                    });
                }
            });
        }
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
            // The sidebar shows if the query runs or has an open transaction.
            let status = cx.observe(&tab, |_, _, cx| cx.notify());
            self.editors.insert(id.clone(), (tab, [events, status]));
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

    /// The text goes to the disk after a short pause, so there is no command to save a query.
    fn save_query(&mut self, id: &str, sql: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.queries.iter_mut().find(|query| query.id == id) else {
            return;
        };
        let old_title = query.title().to_string();
        query.sql = sql.to_string();
        let is_same = query.title() == old_title;
        self.unwritten.insert(id.to_string());
        self.write = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            _ = this.update_in(cx, |this, window, cx| {
                let result = this.write_queries();
                this.report(result, window, cx);
            });
        }));
        // The list shows only the title.
        if !is_same || !self.search.read(cx).value().is_empty() {
            self.update_rows(cx);
        }
    }

    /// The agent can be in a window next to this one, so do not wait for an activation.
    fn watch_queries(&self, cx: &mut Context<Self>) {
        const INTERVAL: Duration = Duration::from_secs(3);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(INTERVAL).await;
                if this
                    .update(cx, |this, cx| this.load_new_queries(cx))
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    }

    /// An agent can add a query while the user works in a different program.
    pub fn load_new_queries(&mut self, cx: &mut Context<Self>) {
        let (saved, _) = self.store.load();
        let is_new = |query: &SavedQuery| self.queries.iter().all(|known| known.id != query.id);
        let new: Vec<_> = saved.into_iter().filter(is_new).collect();
        if !new.is_empty() {
            self.queries.splice(0..0, new);
            self.update_rows(cx);
        }
    }

    fn write_queries(&mut self) -> Result<(), Error> {
        let ids = std::mem::take(&mut self.unwritten);
        let mut result = Ok(());
        for query in self.queries.iter().filter(|query| ids.contains(&query.id)) {
            if let Err(error) = self.store.save(query) {
                self.unwritten.insert(query.id.clone());
                result = Err(error);
            }
        }
        result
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
        // An empty query has no file, so remove the file before the query goes away.
        _ = self.write_queries();
        let works: HashSet<_> = self
            .editors
            .keys()
            .filter(|id| self.has_work(id, cx))
            .cloned()
            .collect();
        let active = self.active.clone();
        let keep = |id: &str| active == Some(Item::Query(id.to_string())) || works.contains(id);
        self.queries
            .retain(|query| !query.is_empty() || keep(&query.id));
        let queries = &self.queries;
        self.editors
            .retain(|id, _| queries.iter().any(|query| &query.id == id));
        self.update_rows(cx);
    }

    #[cfg(test)]
    pub fn has_open_transaction(&self, cx: &App) -> bool {
        let mut tabs = self.editors.values();
        tabs.any(|(tab, _)| tab.read(cx).in_transaction())
    }

    /// `true` if the query runs or has an open transaction. The end of its tab stops both.
    fn has_work(&self, id: &str, cx: &App) -> bool {
        self.editors.get(id).is_some_and(|(tab, _)| {
            let tab = tab.read(cx);
            tab.in_transaction() || !tab.is_idle()
        })
    }

    fn delete_query(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.store.remove(id);
        if result.is_err() {
            return self.report(result, window, cx);
        }
        self.queries.retain(|query| query.id != id);
        self.unwritten.remove(id);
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
        let has_work = self.has_work(&id, cx);
        if query.is_empty() && !has_work {
            return self.delete_query(&id, window, cx);
        }
        let text = if has_work {
            "This also stops the query and rolls back its open transaction."
        } else {
            "This removes the text of the query. The database does not change."
        };
        let title = format!("Delete “{}”?", dialogs::short(query.title()));
        let this = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (this, id) = (this.clone(), id.clone());
            alert
                .title(title.clone())
                .description(text)
                .show_cancel(true)
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    this.update(cx, |this, cx| this.delete_query(&id, window, cx));
                    true
                })
        });
    }

    /// Opens the row of the arrow keys, or the first row.
    fn open_marked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.marked.or_else(|| self.next_row(None, true));
        if let Some(row) = index.and_then(|index| self.rows.get(index)).cloned() {
            self.open_sidebar_row(row, window, cx);
        }
    }

    fn open_sidebar_row(&mut self, row: SidebarRow, window: &mut Window, cx: &mut Context<Self>) {
        match row {
            SidebarRow::Query { id, .. } => self.open_query(id, window, cx),
            SidebarRow::Object(object) => self.open_table(object, window, cx),
            SidebarRow::Database(name) => self.switch_database(name.to_string(), window, cx),
            SidebarRow::Title(_) => {}
        }
    }

    /// Opens another database of this server. The work here stays until the new one is open.
    pub fn switch_database(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.config.database == name {
            return;
        }
        let session = self.session.clone();
        let target = name.clone();
        let work = runtime::run(async move { session.with_database(target).await });
        let task = cx.spawn_in(window, {
            let name = name.clone();
            async move |this, cx| {
                let result = work.await;
                _ = this.update_in(cx, |this, window, cx| {
                    this.switching = None;
                    cx.notify();
                    match result {
                        Ok(session) => this.leave_for(session, window, cx),
                        Err(error) => {
                            let message = format!("Tablero cannot open {name}. {error}");
                            window.push_notification(message, cx);
                        }
                    }
                });
            }
        });
        self.switching = Some((name.into(), task));
        cx.notify();
    }

    fn leave_for(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        let (this, store) = (cx.entity(), self.store.clone());
        self.leave(window, cx, move |_, cx| {
            if session.chooses_database {
                // Without this file, the user chooses the database again. That is not an error.
                _ = store.save_last_database(&session.config.database);
            }
            // `leave` can call this function immediately. Then the view is not free yet.
            cx.defer(move |cx| this.update(cx, |_, cx| cx.emit(Switched(session))));
        });
    }

    /// The next row that is not a title.
    fn next_row(&self, from: Option<usize>, down: bool) -> Option<usize> {
        let is_item = |index: &usize| !matches!(self.rows[*index], SidebarRow::Title(_));
        match (from, down) {
            (None, _) => (0..self.rows.len()).find(is_item),
            (Some(from), true) => (from + 1..self.rows.len()).find(is_item),
            (Some(from), false) => (0..from).rev().find(is_item),
        }
    }

    fn move_mark(&mut self, down: bool, cx: &mut Context<Self>) {
        self.marked = self.next_row(self.marked, down).or(self.marked);
        if let Some(index) = self.marked {
            self.list.scroll_to_item(index, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| input.focus(window, cx));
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

    /// Runs `then`, but asks first if the user loses work.
    pub fn leave(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        let result = self.write_queries();
        self.report(result, window, cx);
        if self
            .tables
            .values()
            .any(|(tab, _)| tab.read(cx).is_saving())
        {
            return window.push_notification(SAVING, cx);
        }
        let tabs = || self.editors.values().map(|(tab, _)| tab.read(cx));
        let unsaved = Unsaved {
            changes: self.change_count(cx),
            transactions: tabs().filter(|tab| tab.in_transaction()).count(),
            running: tabs().filter(|tab| !tab.is_idle()).count(),
        };
        if unsaved.is_empty() {
            return then(window, cx);
        }
        dialogs::confirm_discard(unsaved, window, cx, then);
    }

    fn disconnect(&mut self, _: &SwitchConnection, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        self.leave(window, cx, move |_, cx| {
            // `leave` can call this function immediately. Then the view is not free yet.
            cx.defer(move |cx| this.update(cx, |_, cx| cx.emit(Closed)));
        });
    }

    // Palette

    fn open_databases(&mut self, _: &SwitchDatabase, window: &mut Window, cx: &mut Context<Self>) {
        let names = self.session.databases.clone();
        if names.is_empty() {
            return;
        }
        let open = self.session.config.database.clone();
        self.open_choices("Choose a database", window, cx, move |query| {
            databases(&names, &open, query)
        });
    }

    fn open_palette(&mut self, _: &OpenPalette, window: &mut Window, cx: &mut Context<Self>) {
        let objects = self.catalog.borrow().objects.clone();
        let queries = self.queries.clone();
        let has_databases = !self.session.databases.is_empty();
        let place = match &self.active {
            None => Place::Nothing,
            Some(Item::Table(_)) => Place::Table,
            Some(Item::Query(_)) => Place::Query,
        };
        self.open_choices("Open a table, or run a command", window, cx, move |query| {
            palette(&objects, &queries, place, has_databases, query)
        });
    }

    /// Shows a list with a search. `find` gives the choices for the text of the user.
    fn open_choices(
        &mut self,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        find: impl Fn(&str) -> Groups + 'static,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let find = Rc::new(find);
        let state = cx.new(|cx| CommandState::new(window, cx));
        let this = cx.entity();
        let first = Rc::new(Cell::new(true));
        window.open_dialog(cx, move |dialog, _, _| {
            let find = find.clone();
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
                    let groups = find(&state.read(cx).query(cx));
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
                        .placeholder(placeholder)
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
            Choice::Database { name, .. } => self.switch_database(name, window, cx),
            Choice::Reload => self.load_objects(window, cx),
            Choice::Command(_, _, action) => {
                // A command for the open item needs the focus in this item.
                self.focus_active(window, cx);
                window.defer(cx, move |window, cx| window.dispatch_action(action(), cx));
            }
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
            .on_click(cx.listener(move |this, _, window, cx| {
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

    fn opens(&self, database: &str) -> bool {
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

    fn new_query_button(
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

    fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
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
        let has_databases = !self.session.databases.is_empty();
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
            .child(
                h_flex()
                    .p_2()
                    .children(color_mark(&self.session.config, cx).map(|mark| mark.ml_2()))
                    .child(self.render_connection(cx)),
            )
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
                        .gap_4()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(if self.session.needs_database() {
                            "Choose a database to see its tables."
                        } else {
                            "Choose a table to see its rows, or write SQL."
                        })
                        .child(
                            self.new_query_button("first-query", "New query", cx)
                                .outline(),
                        ),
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
    pub fn is_ready(&self) -> bool {
        self.switching.is_none()
    }

    #[cfg(test)]
    pub fn session(&self) -> &Session {
        &self.session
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
            .on_action(cx.listener(Self::open_databases))
            .on_action(cx.listener(Self::new_query))
            .on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::disconnect))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(|this, _: &DeleteQuery, window, cx| {
                if let Some(Item::Query(id)) = this.active.clone() {
                    this.confirm_delete_query(id, window, cx);
                }
            }))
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
