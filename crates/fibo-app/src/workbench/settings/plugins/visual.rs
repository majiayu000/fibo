//! What the performance probe drives: the animation cards, as a person pointing at them would.
use super::*;
use crate::workbench::complete::stage_probe;
use fibo_core::plugin_category::Category;
use std::sync::atomic::Ordering;

impl Workbench {
    pub(crate) fn visual_remote_plugins(&mut self, cx: &mut Context<Self>) {
        self.settings.as_ref().unwrap().update(cx, |v, cx| {
            v.plugin_owner = Some(Owner {
                name: "studio".into(),
                socket: "/unused/workbench.sock".into(),
                instance: "studio".into(),
            });
            v.market = Market::read(false, cx);
            v.market.tab = Tab::Installed;
            v.market.there = Some(Ok(vec![fibo_core::protocol::InstalledPlugin {
                id: "studio-build".into(),
                revision: Some("shown".into()),
                name: "Studio Build".into(),
                version: "2.1.0".into(),
                enabled: false,
                provides: vec![Kind::Actions],
                description: None,
                touches: vec![],
                network: None,
            }]));
            cx.notify();
        });
    }
    /// 发现 narrowed to the animations, with `hover` pointed at.
    pub(crate) fn visual_plugins_grid(&mut self, hover: Option<&str>, cx: &mut Context<Self>) {
        let view = self.settings.clone().expect("settings open");
        view.update(cx, |v, cx| {
            v.market.tab = Tab::Discover;
            v.market.category = Some(Category::Effects);
            v.market.open = None;
            v.market.hover = hover.map(|id| (id.to_owned(), std::time::Instant::now()));
            v.sync_player(cx);
        });
    }
    /// What a change on the page does: settings draws again.
    pub(crate) fn visual_plugins_change(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.settings.clone() {
            view.update(cx, |_, cx| cx.notify());
        }
    }
    /// What a playing stage's request for the next frame does: only the player is notified.
    pub(crate) fn visual_plugins_frame(&mut self, cx: &mut Context<Self>) {
        let player = self
            .settings
            .as_ref()
            .and_then(|view| view.read(cx).market.player.clone());
        if let Some(player) = player {
            player.update(cx, |_, cx| cx.notify());
        }
    }
    pub(crate) fn visual_stage_hold(t: Option<f32>) {
        stage_probe::hold(t);
    }
    /// How many frames stages have asked for, reset by reading.
    pub(crate) fn visual_stage_asked() -> usize {
        stage_probe::ASKED.swap(0, Ordering::Relaxed)
    }
}
