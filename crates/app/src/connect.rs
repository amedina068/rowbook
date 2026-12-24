//! Connects the agents on this computer, and chooses the databases that they can read.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _, button::Button, h_flex,
    switch::Switch, v_flex,
};
use gpui_kit::*;
use rowbook_core::{
    ConnectionConfig, ConnectionStore, Uuid,
    agents::{Agent, Agents, Status},
};

use crate::ui::{color_mark, short_text};

pub const TITLE: &str = "Connect Claude or ChatGPT";

pub struct Connect {
    store: ConnectionStore,
    connections: Vec<ConnectionConfig>,
    /// Agents can add, change, and remove connections.
    can_manage: bool,
    agents: Agents,
    /// An agent reads its settings only when it starts.
    changed: Option<Agent>,
    error: Option<SharedString>,
}

/// Opens the dialog.
pub fn open(store: ConnectionStore, agents: Agents, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let view = cx.new(|_| Connect::new(store, agents));
    window.open_dialog(cx, move |dialog, _, _| {
        let view = view.clone();
        dialog
            .title(TITLE)
            .w(px(480.))
            .content(move |content, _, _| content.child(view.clone()))
    });
}

impl Connect {
    fn new(store: ConnectionStore, agents: Agents) -> Self {
        let (connections, error) = match store.load() {
            Ok(connections) => (connections, None),
            Err(error) => (Vec::new(), Some(error.to_string().into())),
        };
        Self {
            can_manage: store.agents_can_manage(),
            store,
            connections,
            agents,
            changed: None,
            error,
        }
    }

    fn set_agent(&mut self, agent: Agent, on: bool, cx: &mut Context<Self>) {
        let result = if on {
            self.agents.connect(agent)
        } else {
            self.agents.disconnect(agent)
        };
        self.changed = result.is_ok().then_some(agent);
        self.error = result.err().map(Into::into);
        cx.notify();
    }

    fn share(&mut self, id: Uuid, on: bool, cx: &mut Context<Self>) {
        match self.store.set_agent_access(id, on) {
            Ok(connections) => {
                self.connections = connections;
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string().into()),
        }
        cx.notify();
    }

    fn set_can_manage(&mut self, on: bool, cx: &mut Context<Self>) {
        let result = self.store.set_agents_can_manage(on);
        self.can_manage = self.store.agents_can_manage();
        self.error = result.err().map(|error| error.to_string().into());
        cx.notify();
    }

    fn manage(&self, cx: &Context<Self>) -> Div {
        const LABEL: &str = "Let agents manage connections";
        let details = "They can add connections, and change or remove the shared ones. They never \
                       see a password, and you choose if a new connection is shared.";
        Self::row(LABEL, details.into(), None, cx).child(
            Switch::new("manage-connections")
                .small()
                .accessibility_label(LABEL)
                .checked(self.can_manage)
                .on_change(cx.listener(|this, on, _, cx| this.set_can_manage(*on, cx))),
        )
    }

    fn row(title: &'static str, details: SharedString, action: Option<Button>, cx: &App) -> Div {
        h_flex()
            .gap_3()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().font_medium().child(title))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(details),
                    ),
            )
            .children(action)
    }

    fn agent(&self, agent: Agent, cx: &Context<Self>) -> Option<Div> {
        let status = self.agents.status(agent);
        let details = match &status {
            Status::Absent => return None,
            _ if self.changed == Some(agent) => {
                format!("Changed. Quit {} and open it again.", agent.label()).into()
            }
            Status::Connected => "Rowbook is in its settings".into(),
            Status::Disconnected => "Not connected".into(),
            Status::Blocked(message) => message.clone().into(),
        };
        let is_on = status == Status::Connected;
        let action = (!matches!(status, Status::Blocked(_))).then(|| {
            let label = if is_on { "Disconnect" } else { "Connect" };
            Button::new(agent.label())
                .outline()
                .small()
                .label(label)
                .accessibility_label(format!("{label} {}", agent.label()))
                .on_click(cx.listener(move |this, _, _, cx| this.set_agent(agent, !is_on, cx)))
        });
        Some(Self::row(agent.label(), details, action, cx))
    }

    fn claude_code(&self, cx: &Context<Self>) -> Div {
        let action = Button::new("copy-setup")
            .outline()
            .small()
            .icon(IconName::Copy)
            .label("Copy command")
            .on_click(cx.listener(|this, _, window, cx| {
                match this.agents.claude_code_command() {
                    Ok(command) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(command));
                        window.push_notification("Copied", cx);
                    }
                    Err(message) => this.error = Some(message.into()),
                }
                cx.notify();
            }));
        let details = "Paste the command in the Terminal app.".into();
        Self::row("Claude Code", details, Some(action), cx)
    }

    fn database(&self, config: &ConnectionConfig, cx: &Context<Self>) -> Div {
        let id = config.id;
        h_flex()
            .gap_2()
            .children(color_mark(config, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(short_text(config.title()).text_sm())
                    .child(
                        short_text(config.subtitle())
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
            .child(
                Switch::new(SharedString::from(format!("share-{id}")))
                    .small()
                    .accessibility_label(format!("Share {}", config.title()))
                    .checked(config.agent_access)
                    .on_change(cx.listener(move |this, on, _, cx| this.share(id, *on, cx))),
            )
    }
}

impl Render for Connect {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let note = |text: &'static str| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let databases = if self.connections.is_empty() {
            note("You have no saved connections.").into_any_element()
        } else {
            v_flex()
                .id("shared")
                .max_h_64()
                .overflow_y_scroll()
                .gap_3()
                .children(self.connections.iter().map(|c| self.database(c, cx)))
                .into_any_element()
        };
        v_flex()
            .gap_4()
            .pt_1()
            .children(
                Agent::ALL
                    .map(|agent| self.agent(agent, cx))
                    .into_iter()
                    .flatten(),
            )
            .child(self.claude_code(cx))
            .child(div().h_px().bg(theme.border))
            .child(div().text_sm().font_semibold().child("Databases to share"))
            .child(databases)
            .child(note(
                "An agent can read every database that the user of the connection can read, and it \
                 sends the rows to its own service. For important data, use a database user that \
                 can only read. To change data, the agent leaves a query in your list, and you \
                 decide if it runs.",
            ))
            .child(div().h_px().bg(theme.border))
            .child(self.manage(cx))
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_sm().text_color(theme.danger).child(error)),
            )
    }
}
