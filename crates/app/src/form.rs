//! The form of one connection. A URL is sufficient. All other fields are for people who do not
//! have one.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tablero_core::{ConnectionColor, ConnectionConfig, Dialect, SafeMode, SshConfig, TlsMode};

pub enum FormEvent {
    Cancel,
    /// The password is `None` if the user did not change it.
    Save(ConnectionConfig, Option<String>),
    Connect(ConnectionConfig, Option<String>),
}

/// Adds Tablero to Claude Code. The other agents use the same program and the same argument.
fn setup_command() -> String {
    let program = std::env::current_exe().unwrap_or_else(|_| "tablero".into());
    let program = program.display().to_string().replace('\'', "'\\''");
    format!("claude mcp add --scope user tablero -- '{program}' mcp")
}

pub struct ConnectionForm {
    /// The fields that have no text input keep their value here.
    config: ConnectionConfig,
    is_new: bool,
    url: Entity<InputState>,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    password_changed: bool,
    database: Entity<InputState>,
    ssh_host: Entity<InputState>,
    ssh_user: Entity<InputState>,
    show_more: bool,
    use_ssh: bool,
    /// The servers from `~/.ssh/config`.
    ssh_hosts: Vec<String>,
    error: Option<SharedString>,
    connecting: bool,
    _events: Vec<Subscription>,
}

impl EventEmitter<FormEvent> for ConnectionForm {}

impl ConnectionForm {
    pub fn new(
        config: Option<ConnectionConfig>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let is_new = config.is_none();
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let url = input("postgres://user:password@host/database");
        let name = input("Optional");
        let host = input("127.0.0.1");
        let port = input("");
        let user = input("");
        let password = input(if is_new { "" } else { "Not changed" });
        let database = input("");
        let ssh_host = input("Host, or alias from ~/.ssh/config");
        let ssh_user = input("Optional");
        password.update(cx, |input, cx| input.set_masked(true, window, cx));

        let mut events = vec![
            cx.subscribe_in(&url, window, |this, url, event, window, cx| {
                let text = url.read(cx).value();
                match event {
                    InputEvent::Change => this.read_url(&text, window, cx),
                    // The other fields have the values now. The URL can show the password.
                    InputEvent::Blur if ConnectionConfig::from_url(&text).is_ok() => {
                        url.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    _ => {}
                }
            }),
            cx.subscribe(&password, |this, _, event, _| {
                this.password_changed |= matches!(event, InputEvent::Change);
            }),
        ];
        for field in [
            &url, &name, &host, &port, &user, &password, &database, &ssh_host, &ssh_user,
        ] {
            events.push(cx.subscribe(field, |this, _, event, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.connect(cx);
                }
            }));
        }

        let config = config.unwrap_or_else(|| ConnectionConfig::new(Dialect::Postgres));
        let mut form = Self {
            show_more: !is_new,
            use_ssh: config.ssh.is_some(),
            ssh_hosts: tablero_core::config::ssh_hosts(),
            config: config.clone(),
            is_new,
            url,
            name,
            host,
            port,
            user,
            password,
            password_changed: false,
            database,
            ssh_host,
            ssh_user,
            error: None,
            connecting: false,
            _events: events,
        };
        form.fill(&config, window, cx);
        let first = if is_new { &form.url } else { &form.host };
        first.update(cx, |input, cx| input.focus(window, cx));
        form
    }

    fn fill(&mut self, config: &ConnectionConfig, window: &mut Window, cx: &mut Context<Self>) {
        let ssh = config.ssh.clone().unwrap_or_default();
        let ssh_host = match ssh.port {
            Some(port) => format!("{}:{port}", ssh.host),
            None => ssh.host,
        };
        let port = match config.port {
            0 => String::new(),
            port => port.to_string(),
        };
        for (field, value) in [
            (&self.name, config.name.clone()),
            (&self.host, config.host.clone()),
            (&self.port, port),
            (&self.user, config.user.clone()),
            (&self.database, config.database.clone()),
            (&self.ssh_host, ssh_host),
            (&self.ssh_user, ssh.user),
        ] {
            field.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    fn read_url(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        self.error = None;
        match ConnectionConfig::from_url(text) {
            Ok((config, password)) => {
                let config = ConnectionConfig {
                    id: self.config.id,
                    safe_mode: self.config.safe_mode,
                    color: self.config.color,
                    agent_access: self.config.agent_access,
                    ..config
                };
                self.use_ssh = config.ssh.is_some();
                self.show_more |= self.use_ssh;
                self.fill(&config, window, cx);
                self.config = config;
                self.password.update(cx, |input, cx| {
                    input.set_value(password.unwrap_or_default(), window, cx);
                });
                self.password_changed = true;
            }
            // The URL is not complete while the user types it.
            Err(error) if text.contains("://") => self.error = Some(error.to_string().into()),
            Err(_) => {}
        }
        cx.notify();
    }

    fn set_dialect(&mut self, dialect: Dialect, window: &mut Window, cx: &mut Context<Self>) {
        self.config.dialect = dialect;
        let port = match dialect.default_port() {
            0 => String::new(),
            port => port.to_string(),
        };
        self.port
            .update(cx, |input, cx| input.set_value(port, window, cx));
        self.error = None;
        cx.notify();
    }

    fn read(&self, cx: &App) -> Result<ConnectionConfig, &'static str> {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let mut config = self.config.clone();
        config.name = text(&self.name);
        config.database = text(&self.database);
        if config.dialect == Dialect::Sqlite {
            if config.database.is_empty() {
                return Err("Choose a database file.");
            }
            (config.host, config.user, config.ssh) = (String::new(), String::new(), None);
            config.port = 0;
            return Ok(config);
        }
        config.host = text(&self.host);
        if config.host.is_empty() {
            return Err("Enter a host.");
        }
        config.port = match text(&self.port).as_str() {
            "" => config.dialect.default_port(),
            port => port.parse().map_err(|_| "The port must be a number.")?,
        };
        config.user = text(&self.user);
        config.ssh = None;
        if self.use_ssh {
            let target = text(&self.ssh_host);
            let (host, port) = match target.rsplit_once(':') {
                Some((host, port)) => {
                    let port = port.parse().map_err(|_| "The SSH port must be a number.")?;
                    (host.to_string(), Some(port))
                }
                None => (target, None),
            };
            if host.is_empty() {
                return Err("Enter an SSH host.");
            }
            let user = text(&self.ssh_user);
            config.ssh = Some(SshConfig { host, user, port });
        }
        Ok(config)
    }

    fn submit(
        &mut self,
        event: fn(ConnectionConfig, Option<String>) -> FormEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        // The fields do not have the values of a URL with an error. They can have old values.
        let url = self.url.read(cx).value().trim().to_string();
        if !url.is_empty()
            && let Err(error) = ConnectionConfig::from_url(&url)
        {
            self.error = Some(error.to_string().into());
            cx.notify();
            return false;
        }
        let config = self.read(cx);
        self.error = config.as_ref().err().map(|message| (*message).into());
        cx.notify();
        let Ok(config) = config else {
            return false;
        };
        let password = self.password.read(cx).value().to_string();
        // A file, or a new connection without a password, has nothing to put in the keychain.
        let is_file = config.dialect == Dialect::Sqlite;
        let nothing_to_store = is_file || (self.is_new && password.is_empty());
        let changed = self.password_changed && !nothing_to_store;
        cx.emit(event(config, changed.then_some(password)));
        true
    }

    pub fn connect(&mut self, cx: &mut Context<Self>) {
        if !self.connecting {
            self.connecting = self.submit(FormEvent::Connect, cx);
        }
    }

    pub fn show_error(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        self.connecting = false;
        cx.notify();
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.first().map(|path| path.display().to_string()) else {
                return;
            };
            _ = this.update_in(cx, |this, window, cx| {
                this.database
                    .update(cx, |input, cx| input.set_value(path, window, cx));
            });
        })
        .detach();
    }

    fn text_field(label: &'static str, input: &Entity<InputState>, cx: &App) -> Div {
        Self::field(label, Input::new(input).aria_label(label), cx)
    }

    fn field(label: &'static str, control: impl IntoElement, cx: &App) -> Div {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            )
            .child(control)
    }

    /// A button that shows the current choice and opens a menu with all choices.
    fn choice<T: Copy + PartialEq + 'static>(
        id: &'static str,
        all: &'static [T],
        current: T,
        label: fn(T) -> &'static str,
        set: fn(&mut Self, T),
        cx: &Context<Self>,
    ) -> impl IntoElement + use<T> {
        let form = cx.entity();
        Button::new(id)
            .outline()
            .w_full()
            .label(label(current))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                all.iter().fold(menu, |menu, &value| {
                    let form = form.clone();
                    let item = PopupMenuItem::new(label(value))
                        .checked(value == current)
                        .on_click(move |_, _, cx| {
                            form.update(cx, |form, cx| {
                                set(form, value);
                                cx.notify();
                            });
                        });
                    menu.item(item)
                })
            })
    }

    fn server_fields(&self, cx: &App) -> Div {
        let port = Self::text_field("Port", &self.port, cx);
        let password = Input::new(&self.password)
            .aria_label("Password")
            .mask_toggle();
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .child(Self::text_field("Host", &self.host, cx))
                    .child(port.flex_none().w_24()),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(Self::text_field("User", &self.user, cx))
                    .child(Self::field("Password", password, cx)),
            )
            .child(Self::text_field("Database", &self.database, cx))
    }

    fn more_fields(&self, cx: &mut Context<Self>) -> Div {
        let is_server = self.config.dialect != Dialect::Sqlite;
        let safety = Self::choice(
            "safety",
            &SafeMode::ALL,
            self.config.safe_mode,
            SafeMode::label,
            |form, mode| form.config.safe_mode = mode,
            cx,
        );
        let tls = Self::choice(
            "tls",
            &TlsMode::ALL,
            self.config.tls,
            TlsMode::label,
            |form, mode| form.config.tls = mode,
            cx,
        );
        let colors: &'static [Option<ConnectionColor>] = &[
            None,
            Some(ConnectionColor::Red),
            Some(ConnectionColor::Orange),
            Some(ConnectionColor::Green),
            Some(ConnectionColor::Blue),
            Some(ConnectionColor::Purple),
        ];
        let color = Self::choice(
            "color",
            colors,
            self.config.color,
            |color| color.map_or("None", ConnectionColor::label),
            |form, color| form.config.color = color,
            cx,
        );
        let agent = Switch::new("agent-access")
            .small()
            .label("Let an AI agent read this database (MCP)")
            .checked(self.config.agent_access)
            .on_change(cx.listener(|this, value, _, cx| {
                this.config.agent_access = *value;
                cx.notify();
            }));
        let setup = v_flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "The agent only reads. It can suggest a query, and you decide if it runs. \
                         Your agent sends the rows that it reads to its own service.",
                    ),
            )
            .child(
                div()
                    .w_full()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "For Claude Code: copy this command, paste it in the Terminal app, and \
                         press Enter. Then ask Claude: “List my databases in Tablero.”",
                    ),
            )
            .child(
                Button::new("copy-setup")
                    .outline()
                    .xsmall()
                    .icon(IconName::Copy)
                    .label("Copy setup command")
                    .on_click(|_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(setup_command()));
                        window.push_notification("Copied", cx);
                    }),
            );
        let form = cx.entity();
        let hosts = self.ssh_hosts.clone();
        let choose_host = Button::new("ssh-hosts")
            .outline()
            .icon(IconName::ChevronDown)
            .accessibility_label("Choose a server from ~/.ssh/config")
            .dropdown_menu(move |menu, _, _| {
                hosts
                    .iter()
                    .fold(menu.scrollable(true).max_h(px(320.)), |menu, host| {
                        let (form, host) = (form.clone(), host.clone());
                        let item = PopupMenuItem::new(host.clone());
                        menu.item(item.on_click(move |_, window, cx| {
                            form.update(cx, |form, cx| {
                                form.ssh_host.update(cx, |input, cx| {
                                    input.set_value(host.clone(), window, cx);
                                });
                            });
                        }))
                    })
            });
        let ssh_host = h_flex()
            .gap_2()
            .child(Input::new(&self.ssh_host).aria_label("SSH host"))
            .when(!self.ssh_hosts.is_empty(), |this| this.child(choose_host));
        let ssh_user = Self::text_field("SSH user", &self.ssh_user, cx);
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .child(Self::text_field("Name", &self.name, cx))
                    .child(Self::field("Color", color, cx).flex_none().w_32()),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(Self::field("When SQL changes data", safety, cx))
                    .when(is_server, |this| {
                        this.child(Self::field("Encryption", tls, cx))
                    }),
            )
            .when(is_server, |this| {
                this.child(
                    Switch::new("use-ssh")
                        .small()
                        .label("Connect through SSH")
                        .checked(self.use_ssh)
                        .on_change(cx.listener(|this, value, _, cx| {
                            this.use_ssh = *value;
                            cx.notify();
                        })),
                )
            })
            .when(is_server && self.use_ssh, |this| {
                this.child(
                    h_flex()
                        .gap_3()
                        .child(Self::field("SSH host", ssh_host, cx))
                        .child(ssh_user.flex_none().w_32()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            "Host and Port above are the address of the database from that server.",
                        ),
                )
            })
            .child(agent)
            .when(self.config.agent_access, |this| this.child(setup))
    }

    fn file_field(&self, cx: &mut Context<Self>) -> Div {
        let choose = Button::new("choose-file")
            .outline()
            .label("Choose…")
            .on_click(cx.listener(|this, _, window, cx| this.choose_file(window, cx)));
        let control = h_flex()
            .gap_2()
            .child(Input::new(&self.database).aria_label("File"))
            .child(choose);
        Self::field("File", control, cx)
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        // The negative margin aligns the text with the fields.
        let cancel = Button::new("cancel")
            .ghost()
            .ml(px(-9.))
            .label("Cancel")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Cancel)));
        let save = Button::new("save")
            .outline()
            .label("Save")
            .disabled(self.connecting)
            .on_click(cx.listener(|this, _, _, cx| {
                this.submit(FormEvent::Save, cx);
            }));
        let connect = Button::new("connect")
            .primary()
            .label("Connect")
            .loading(self.connecting)
            .on_click(cx.listener(|this, _, _, cx| this.connect(cx)));
        h_flex()
            .justify_between()
            .pt_2()
            .child(cancel)
            .child(h_flex().gap_2().child(save).child(connect))
    }
}

impl Render for ConnectionForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dialect = self.config.dialect;
        let title = if self.is_new {
            "New connection".into()
        } else {
            self.config.title()
        };
        let dialects = Dialect::ALL.iter().map(|&item| {
            Button::new(item.label())
                .flex_1()
                .label(item.label())
                .selected(item == dialect)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_dialect(item, window, cx);
                }))
        });
        let dialects = ButtonGroup::new("dialect")
            .outline()
            .w_full()
            .children(dialects);
        let more = Button::new("more")
            .ghost()
            .ml(px(-9.))
            .small()
            .icon(if self.show_more {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .label("More options")
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_more = !this.show_more;
                cx.notify();
            }));

        v_flex()
            .w_full()
            .gap_4()
            .child(div().text_lg().font_semibold().child(title))
            .when(self.is_new, |this| {
                this.child(Self::text_field("Paste a URL", &self.url, cx))
            })
            .child(dialects)
            .child(match dialect {
                Dialect::Sqlite => self.file_field(cx),
                _ => self.server_fields(cx),
            })
            .child(h_flex().child(more))
            .when(self.show_more, |this| this.child(self.more_fields(cx)))
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_sm().text_color(cx.theme().danger).child(error)),
            )
            .child(self.footer(cx))
    }
}
