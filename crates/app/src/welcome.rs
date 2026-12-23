use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    spinner::Spinner,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowbook_core::{
    Connection, ConnectionConfig, ConnectionStore, Databases, Dialect, Result, SafeMode, Uuid,
    connect, secrets,
};

use crate::{
    actions::ConnectAgents,
    form::{ConnectionForm, FormEvent},
    runtime,
    ui::{color_mark, short_text},
};

/// One database. The tables share the session `browse`. Each query has its own session, so a slow
/// query blocks nothing, and its transaction does not mix with the changes in the grid.
#[derive(Clone)]
pub struct Session {
    pub config: ConnectionConfig,
    pub browse: Arc<Connection>,
    /// The load of one table holds this. A table can then stop its own load, and not the load of
    /// another table.
    pub turn: Arc<tokio::sync::Mutex<()>>,
    pub version: String,
    /// The databases of the server. Empty for a file.
    pub databases: Vec<String>,
    /// The saved connection names no database, so the user chooses one here.
    pub chooses_database: bool,
    password: Option<String>,
}

/// The database that opens first, if the connection names none.
fn first_database(list: &Databases, last: Option<String>) -> Option<String> {
    let last = last.filter(|last| list.names.contains(last));
    let only = match list.names.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    };
    last.or(list.current.clone()).or(only)
}

impl Session {
    /// `last` is the database of the last time.
    pub async fn open(
        config: ConnectionConfig,
        password: Option<String>,
        last: Option<String>,
    ) -> Result<Self> {
        let browse = connect(&config, password.as_deref()).await?;
        let version = browse.version().await?;
        let list = browse.databases().await?;
        let is_server = config.dialect != Dialect::Sqlite;
        let mut session = Self {
            chooses_database: is_server && config.database.is_empty(),
            config,
            browse,
            turn: Arc::default(),
            version,
            databases: list.names.clone(),
            password,
        };
        if is_server && session.config.name.trim().is_empty() {
            // The name of the database is not a good title, because the user can change to another.
            session.config.name = format!(
                "{} on {}",
                session.config.dialect.label(),
                session.config.host
            );
        }
        if !session.chooses_database {
            return Ok(session);
        }
        let first = first_database(&list, last);
        if first != list.current
            && let Some(first) = &first
            && let Ok(session) = session.with_database(first.clone()).await
        {
            return Ok(session);
        }
        session.config.database = list.current.unwrap_or_default();
        Ok(session)
    }

    /// The same server with another database.
    pub async fn with_database(&self, name: String) -> Result<Self> {
        let mut config = self.config.clone();
        config.database = name;
        Ok(Self {
            browse: connect(&config, self.password.as_deref()).await?,
            turn: Arc::default(),
            config,
            ..self.clone()
        })
    }

    /// `true` if the user must choose a database before the tables can appear.
    pub fn needs_database(&self) -> bool {
        self.chooses_database && self.config.database.is_empty()
    }

    /// Another session on the same database. It opens with its first statement.
    pub fn separate(&self) -> Arc<Connection> {
        Connection::closed(&self.config, self.password.as_deref())
    }
}

pub struct Connected(pub Session);

impl EventEmitter<Connected> for Welcome {}

pub struct Welcome {
    store: ConnectionStore,
    connections: Vec<ConnectionConfig>,
    form: Option<(Entity<ConnectionForm>, Subscription)>,
    connecting: Option<Uuid>,
    /// An error without an id is about the list, not about one connection.
    error: Option<(Option<Uuid>, SharedString)>,
    task: Option<Task<()>>,
    /// Without a focus in the window, the Tab key has no start.
    focus: FocusHandle,
}

/// `true` if the saved password must get a new place, because the user changed the server.
fn moves_password(old: &ConnectionConfig, new: &ConnectionConfig) -> bool {
    old.dialect != Dialect::Sqlite && new.dialect != Dialect::Sqlite && !secrets::is_same(old, new)
}

/// Saves the password for the new server, and removes the one of the old server.
fn save_password(
    old: Option<&ConnectionConfig>,
    new: &ConnectionConfig,
    password: Option<String>,
) -> Result<()> {
    if let Some(password) = password {
        secrets::save(new, &password)?;
    }
    match old {
        Some(old) if moves_password(old, new) => secrets::remove(old),
        _ => Ok(()),
    }
}

impl Welcome {
    pub fn new(store: ConnectionStore, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (connections, error) = match store.load() {
            Ok(connections) => (connections, None),
            Err(error) => (Vec::new(), Some((None, error.to_string().into()))),
        };
        let is_empty = connections.is_empty() && error.is_none();
        let mut welcome = Self {
            store,
            connections,
            form: None,
            connecting: None,
            error,
            task: None,
            focus: cx.focus_handle(),
        };
        welcome.focus.focus(window, cx);
        // The first thing a new user needs is the form.
        if is_empty {
            welcome.open_form(None, window, cx);
        }
        welcome
    }

    fn open_form(
        &mut self,
        config: Option<ConnectionConfig>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = cx.new(|cx| ConnectionForm::new(config, window, cx));
        let events = cx.subscribe_in(&form, window, |this, _, event, window, cx| match event {
            FormEvent::Cancel => {
                this.task = None;
                this.connecting = None;
                this.close_form(window, cx);
            }
            FormEvent::Save(config, password) => {
                this.save(config.clone(), password.clone(), window, cx);
            }
            FormEvent::Connect(config, password) => {
                this.connect(config.clone(), password.clone(), window, cx);
            }
        });
        self.error = None;
        self.form = Some((form, events));
        cx.notify();
    }

    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn show_error(&mut self, id: Uuid, message: String, cx: &mut Context<Self>) {
        self.connecting = None;
        match &self.form {
            Some((form, _)) => form.update(cx, |form, cx| form.show_error(message, cx)),
            None => self.error = Some((Some(id), message.into())),
        }
        cx.notify();
    }

    fn store_config(&mut self, config: &ConnectionConfig) -> Result<()> {
        // Read the file again, because a second window can change it.
        let mut connections = self.store.load()?;
        match connections.iter_mut().find(|item| item.id == config.id) {
            // Only the dialog for the agents changes this access. The form can have an old value.
            Some(item) => {
                // The user shared one database. A different one needs a new decision.
                let agent_access = item.agent_access
                    && secrets::is_same(item, config)
                    && item.database == config.database;
                *item = ConnectionConfig {
                    agent_access,
                    ..config.clone()
                };
            }
            None => connections.push(config.clone()),
        }
        self.store.save(&connections)?;
        self.connections = connections;
        Ok(())
    }

    fn save(
        &mut self,
        config: ConnectionConfig,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = config.id;
        let old = self.saved(id);
        if let Err(error) = self.store_config(&config) {
            return self.show_error(id, error.to_string(), cx);
        }
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = runtime::run_blocking(move || {
                let password = match (password, &old) {
                    (None, Some(old)) if moves_password(old, &config) => secrets::load(old)?,
                    (password, _) => password,
                };
                save_password(old.as_ref(), &config, password)
            })
            .await;
            _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => this.close_form(window, cx),
                Err(error) => this.show_error(id, error.to_string(), cx),
            });
        }));
    }

    /// The connection before the user changed it in the form.
    fn saved(&self, id: Uuid) -> Option<ConnectionConfig> {
        self.connections.iter().find(|item| item.id == id).cloned()
    }

    /// Opens the connection. Saves it only if the server accepts it.
    pub fn connect(
        &mut self,
        config: ConnectionConfig,
        new_password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = config.id;
        let last = self.store.queries(id).last_database();
        let old = self.saved(id);
        self.connecting = Some(id);
        self.error = None;
        cx.notify();
        // A new task replaces the old one, so only the last click has an effect.
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let changed = new_password.is_some()
                || old.as_ref().is_some_and(|old| moves_password(old, &config));
            let is_file = config.dialect == Dialect::Sqlite;
            let stored = match new_password {
                Some(password) => Ok(Some(password)),
                // A file has no password, so do not ask for access to the keychain.
                None if is_file => Ok(None),
                None => {
                    let source = old.clone().unwrap_or_else(|| config.clone());
                    runtime::run_blocking(move || secrets::load(&source)).await
                }
            };
            // Without a keychain, a connection that has no password can still work.
            let (password, keychain_error) = match stored {
                Ok(password) => (password, None),
                Err(error) => (None, Some(error)),
            };
            let used = password.clone().filter(|text| !text.is_empty());
            let saved_config = config.clone();
            let session = match runtime::run(Session::open(config, used, last)).await {
                Ok(session) => session,
                Err(error) => {
                    let mut message = error.to_string();
                    if let Some(keychain) = keychain_error {
                        message.push_str(&format!("\n{keychain}"));
                    }
                    _ = this.update(cx, |this, cx| this.show_error(id, message, cx));
                    return;
                }
            };
            let saved = match password.filter(|_| changed) {
                Some(password) => {
                    let config = saved_config.clone();
                    runtime::run_blocking(move || {
                        save_password(old.as_ref(), &config, Some(password))
                    })
                    .await
                }
                None => Ok(()),
            };
            _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = this.store_config(&saved_config) {
                    let message = format!("Rowbook did not save the connection. {error}");
                    window.push_notification(message, cx);
                }
                if let Err(error) = saved {
                    let message = format!("Rowbook did not save the password. {error}");
                    window.push_notification(message, cx);
                }
                cx.emit(Connected(session));
            });
        }));
    }

    fn remove(&mut self, config: ConnectionConfig, cx: &mut Context<Self>) {
        let id = config.id;
        let result = self.store.load().and_then(|mut connections| {
            connections.retain(|item| item.id != id);
            self.store.save(&connections)?;
            self.store.queries(id).remove_all()?;
            Ok(connections)
        });
        match result {
            Ok(connections) => self.connections = connections,
            Err(error) => return self.show_error(id, error.to_string(), cx),
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = runtime::run_blocking(move || secrets::remove(&config)).await;
            if let Err(error) = result {
                _ = this.update(cx, |this, cx| {
                    this.error = Some((None, error.to_string().into()));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn confirm_remove(
        &mut self,
        config: ConnectionConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (this, config) = (this.clone(), config.clone());
            alert
                .title(format!("Remove “{}”?", config.title()))
                .description(
                    "This removes the connection, its password, and its queries from this computer. \
                    The database does not change.",
                )
                .show_cancel(true)
                .ok_text("Remove")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    this.update(cx, |this, cx| this.remove(config.clone(), cx));
                    true
                })
        });
    }

    fn row_menu(config: &ConnectionConfig, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (this, config) = (cx.entity(), config.clone());
        Button::new(SharedString::from(format!("menu-{}", config.id)))
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .accessibility_label("Options")
            .dropdown_menu(move |menu, _, _| {
                let edit = {
                    let (this, config) = (this.clone(), config.clone());
                    PopupMenuItem::new("Edit…").on_click(move |_, window, cx| {
                        let config = Some(config.clone());
                        this.update(cx, |this, cx| this.open_form(config, window, cx));
                    })
                };
                let remove = {
                    let (this, config) = (this.clone(), config.clone());
                    PopupMenuItem::new("Remove…")
                        .danger()
                        .on_click(move |_, window, cx| {
                            let config = config.clone();
                            this.update(cx, |this, cx| this.confirm_remove(config, window, cx));
                        })
                };
                menu.item(edit).item(remove)
            })
    }

    fn row(&self, config: &ConnectionConfig, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let id = config.id;
        let group = SharedString::from(format!("connection-{id}"));
        let error = match &self.error {
            Some((Some(owner), text)) if *owner == id => Some(text.clone()),
            _ => None,
        };
        let icon = if self.connecting == Some(id) {
            Spinner::new().small().into_any_element()
        } else {
            Icon::new(IconName::Database)
                .size_4()
                .text_color(theme.muted_foreground)
                .into_any_element()
        };
        let title = h_flex()
            .gap_2()
            .children(color_mark(config, cx))
            .child(short_text(config.title()).text_sm().font_medium())
            .when(config.safe_mode == SafeMode::ReadOnly, |this| {
                this.child(
                    Icon::new(IconName::Lock)
                        .size_3()
                        .text_color(theme.muted_foreground),
                )
            });
        let subtitle = div()
            .text_xs()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(theme.muted_foreground)
            .child(format!(
                "{} · {}",
                config.dialect.label(),
                config.subtitle()
            ));
        let menu = div()
            // A click on the menu must not open the connection.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Self::row_menu(config, cx));

        v_flex()
            .id(group.clone())
            .test_support()
            .role(Role::Button)
            .aria_label(config.title())
            // The Tab key selects a connection, and Enter opens it.
            .focusable()
            .tab_index(0)
            .focus_visible(|this| this.bg(theme.accent).border_color(theme.ring))
            .border_1()
            .border_color(transparent_black())
            .group(group)
            .w_full()
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|this| this.bg(theme.accent))
            .on_click(cx.listener({
                let config = config.clone();
                move |this, _, window, cx| this.connect(config.clone(), None, window, cx)
            }))
            .child(
                h_flex()
                    .gap_3()
                    .child(div().size_4().flex_shrink_0().child(icon))
                    .child(v_flex().flex_1().min_w_0().child(title).child(subtitle))
                    .child(menu),
            )
            .children(error.map(|text| {
                div()
                    .pl_7()
                    .pt_1()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(text)
            }))
    }

    fn list(&self, cx: &mut Context<Self>) -> Div {
        let new = Button::new("new-connection")
            .outline()
            .small()
            .icon(IconName::Plus)
            .label("New")
            .on_click(cx.listener(|this, _, window, cx| this.open_form(None, window, cx)));
        let error = match &self.error {
            Some((None, text)) => Some(text.clone()),
            _ => None,
        };
        let rows: Vec<_> = self.connections.iter().map(|c| self.row(c, cx)).collect();
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .px_3()
                    .justify_between()
                    .child(div().text_lg().font_semibold().child("Connections"))
                    .child(new),
            )
            .children(error.map(|text| {
                div()
                    .px_3()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(text)
            }))
            .when(rows.is_empty(), |this| {
                this.child(
                    div()
                        .px_3()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("You have no saved connections."),
                )
            })
            .child(v_flex().gap_0p5().children(rows))
            .child(
                // The icon aligns with the icons of the connections.
                h_flex().pl(px(6.)).child(
                    Button::new("connect-agents")
                        .ghost()
                        .small()
                        .icon(IconName::Sparkles)
                        .label(crate::connect::TITLE)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(ConnectAgents), cx);
                        }),
                ),
            )
    }
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.form {
            Some((form, _)) => div().px_3().child(form.clone()),
            None => self.list(cx),
        };
        let page = v_flex()
            .items_center()
            .py_12()
            .px_6()
            .child(content.w_full().max_w(rems(30.)));
        v_flex()
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                TitleBar::new()
                    .h(crate::ui::BAR_HEIGHT)
                    .bg(cx.theme().background)
                    .border_b_0(),
            )
            .child(
                div()
                    .id("welcome")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(page),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Databases, first_database};

    fn first(current: Option<&str>, names: &[&str], last: Option<&str>) -> Option<String> {
        let list = Databases {
            current: current.map(String::from),
            names: names.iter().map(|name| name.to_string()).collect(),
        };
        first_database(&list, last.map(String::from))
    }

    #[test]
    fn the_last_database_opens_first() {
        let names = ["blog", "shop"];
        assert_eq!(first(None, &names, Some("shop")).as_deref(), Some("shop"));
        assert_eq!(first(Some("blog"), &names, None).as_deref(), Some("blog"));
        // The server does not have the last database now, so the user chooses.
        assert_eq!(first(None, &names, Some("old")), None);
        assert_eq!(first(None, &["shop"], None).as_deref(), Some("shop"));
    }
}
