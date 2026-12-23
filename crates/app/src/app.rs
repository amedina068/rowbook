use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tablero_core::ConnectionStore;

use crate::{
    actions::{CloseWindow, Quit},
    dialogs, theme,
    welcome::{Connected, Welcome},
    workspace::{Closed, Workspace},
};

enum Screen {
    Welcome(Entity<Welcome>),
    Workspace(Entity<Workspace>),
}

pub struct AppView {
    store: ConnectionStore,
    screen: Screen,
    _screen_events: Subscription,
    _appearance: Subscription,
}

impl AppView {
    pub fn new(store: ConnectionStore, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (screen, events) = Self::welcome(store.clone(), window, cx);
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| {
                let count = this.change_count(cx);
                if count > 0 {
                    dialogs::confirm_discard(count, window, cx, |window, _| window.remove_window());
                }
                count == 0
            })
            .unwrap_or(true)
        });
        Self {
            store,
            screen,
            _screen_events: events,
            _appearance: cx.observe_window_appearance(window, |_, window, cx| {
                theme::apply(Some(window), cx);
            }),
        }
    }

    fn change_count(&self, cx: &App) -> usize {
        match &self.screen {
            Screen::Workspace(workspace) => workspace.read(cx).change_count(cx),
            Screen::Welcome(_) => 0,
        }
    }

    fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        match self.change_count(cx) {
            0 => cx.quit(),
            count => dialogs::confirm_discard(count, window, cx, |_, cx| cx.quit()),
        }
    }

    fn close(&mut self, _: &CloseWindow, window: &mut Window, cx: &mut Context<Self>) {
        match self.change_count(cx) {
            0 => window.remove_window(),
            count => {
                dialogs::confirm_discard(count, window, cx, |window, _| window.remove_window())
            }
        }
    }

    fn welcome(
        store: ConnectionStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Subscription) {
        let welcome = cx.new(|cx| Welcome::new(store, window, cx));
        let events = cx.subscribe_in(
            &welcome,
            window,
            |this, _, event: &Connected, window, cx| {
                let session = event.0.clone();
                let queries = this.store.queries(session.config.id);
                let workspace = cx.new(|cx| Workspace::new(session, queries, window, cx));
                this._screen_events =
                    cx.subscribe_in(&workspace, window, |this, _, _: &Closed, window, cx| {
                        let (screen, events) = Self::welcome(this.store.clone(), window, cx);
                        this.screen = screen;
                        this._screen_events = events;
                        cx.notify();
                    });
                this.screen = Screen::Workspace(workspace);
                cx.notify();
            },
        );
        (Screen::Welcome(welcome), events)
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
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::close))
            .map(|this| match &self.screen {
                Screen::Welcome(welcome) => this.child(welcome.clone()),
                Screen::Workspace(workspace) => this.child(workspace.clone()),
            })
    }
}
