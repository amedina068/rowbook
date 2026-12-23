use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowbook_core::{ConnectionStore, agents::Agents};

use crate::{
    actions::{About, CloseWindow, ConnectAgents, Minimize},
    connect, theme,
    welcome::{Connected, Session, Welcome},
    workspace::{Closed, Switched, Workspace},
};

enum Screen {
    Welcome(Entity<Welcome>),
    Workspace(Entity<Workspace>),
}

pub struct AppView {
    store: ConnectionStore,
    agents: Agents,
    screen: Screen,
    _screen_events: Vec<Subscription>,
    _appearance: Subscription,
}

/// The global command to quit uses this value, because an open dialog has the focus and is not a
/// part of the view.
struct MainView(WeakEntity<AppView>, AnyWindowHandle);

impl Global for MainView {}

pub fn quit(cx: &mut App) {
    // The command can come from a key press in the window. Then the window is not free yet.
    cx.defer(|cx| {
        let Some(MainView(view, window)) = cx.try_global::<MainView>() else {
            return cx.quit();
        };
        let (view, window) = (view.clone(), *window);
        let result = window.update(cx, |_, window, cx| {
            view.update(cx, |view, cx| view.leave(window, cx, |_, cx| cx.quit()))
        });
        if !matches!(result, Ok(Ok(()))) {
            cx.quit();
        }
    });
}

impl AppView {
    pub fn new(store: ConnectionStore, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (screen, events) = Self::welcome(store.clone(), window, cx);
        let this = cx.weak_entity();
        cx.set_global(MainView(this.clone(), window.window_handle()));
        window.on_window_should_close(cx, move |window, cx| {
            _ = this.update(cx, |this, cx| {
                this.leave(window, cx, |window, _| window.remove_window());
            });
            false
        });
        Self {
            store,
            agents: Agents::of_this_computer(),
            screen,
            _screen_events: events,
            _appearance: cx.observe_window_appearance(window, |_, window, cx| {
                theme::apply(Some(window), cx);
            }),
        }
    }

    /// Runs `then`, but asks first if the user loses work.
    fn leave(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        match &self.screen {
            Screen::Welcome(_) => then(window, cx),
            Screen::Workspace(workspace) => {
                // The question about the changes replaces the question that is open.
                window.close_all_dialogs(cx);
                let workspace = workspace.clone();
                workspace.update(cx, |workspace, cx| workspace.leave(window, cx, then));
            }
        }
    }

    fn close(&mut self, _: &CloseWindow, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(window, cx, |window, _| window.remove_window());
    }

    fn welcome(
        store: ConnectionStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Vec<Subscription>) {
        let welcome = cx.new(|cx| Welcome::new(store, window, cx));
        let events = cx.subscribe_in(
            &welcome,
            window,
            |this, _, event: &Connected, window, cx| {
                this.open_workspace(event.0.clone(), window, cx);
            },
        );
        (Screen::Welcome(welcome), vec![events])
    }

    pub fn open_workspace(
        &mut self,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let queries = self.store.queries(session.config.id);
        let workspace = cx.new(|cx| Workspace::new(session, queries, window, cx));
        let closed = cx.subscribe_in(&workspace, window, |this, _, _: &Closed, window, cx| {
            let (screen, events) = Self::welcome(this.store.clone(), window, cx);
            this.screen = screen;
            this._screen_events = events;
            cx.notify();
        });
        let switched = cx.subscribe_in(
            &workspace,
            window,
            |this, _, event: &Switched, window, cx| {
                this.open_workspace(event.0.clone(), window, cx);
            },
        );
        self._screen_events = vec![closed, switched];
        self.screen = Screen::Workspace(workspace);
        cx.notify();
    }

    #[cfg(test)]
    pub fn workspace(&self) -> Option<Entity<Workspace>> {
        match &self.screen {
            Screen::Workspace(workspace) => Some(workspace.clone()),
            Screen::Welcome(_) => None,
        }
    }
}

impl Render for AppView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .on_action(cx.listener(Self::close))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(cx.listener(|this, _: &ConnectAgents, window, cx| {
                connect::open(this.store.clone(), this.agents.clone(), window, cx);
            }))
            .on_action(|_: &About, window, cx| {
                window.open_alert_dialog(cx, |alert, _, _| {
                    alert.title("Rowbook").description(concat!(
                        "Version ",
                        env!("CARGO_PKG_VERSION"),
                        ". A simple database client. Open source, Apache-2.0."
                    ))
                });
            })
            .map(|this| match &self.screen {
                Screen::Welcome(welcome) => this.child(welcome.clone()),
                Screen::Workspace(workspace) => this.child(workspace.clone()),
            })
    }
}
