//! Live Secondary Split-View Chat Pane (`SplitChatPaneView`).

use gpui::{Context, Entity, IntoElement, Render, Styled, Window, div};

use crate::app::AppStore;
use crate::ui::theme;

pub struct SplitChatPaneView {
    store: Entity<AppStore>,
}

impl SplitChatPaneView {
    pub fn new(store: Entity<AppStore>, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { store }
    }
}

impl Render for SplitChatPaneView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(&self.store.read(cx).shell_settings.theme);
        div().size_full().bg(pal.surface)
    }
}
