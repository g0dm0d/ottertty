//! The search bar of a pane.
use crate::{
    field::{Edited, Field},
    rows::color,
    view::TerminalView,
};
use gpui::*;
use ottertty_client::Screen;
use std::time::Duration;

/// The longest a part of the search may take before the window gets to draw.
const BUDGET: Duration = Duration::from_millis(4);

pub struct Finder {
    field: Entity<Field>,
    _edited: Subscription,
    /// Goes on until everything has been searched.
    task: Option<Task<()>>,
    /// Go to the first match once there is one.
    jump: bool,
    /// The match is known to be there, but the terminal's text may still be on its way.
    wait: bool,
}

impl TerminalView {
    /// Opens the search bar, or goes back to it.
    pub fn open_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finder.is_none() {
            let look = &self.look.appearance;
            let field = cx.new(|cx| Field::new("Find", String::new(), color(look.foreground), cx));
            let edited = cx.subscribe(&field, |this, field, _: &Edited, cx| {
                let text = field.read(cx).text.clone();
                this.act(cx, |s| s.find(&text));
                if let Some(f) = &mut this.finder {
                    f.jump = true;
                    f.wait = false;
                }
                this.keep_finding(cx);
            });
            self.finder = Some(Finder { field, _edited: edited, task: None, jump: false, wait: false });
        }
        if let Some(f) = &self.finder {
            window.focus(&f.field.read(cx).focus.clone(), cx);
        }
        cx.notify();
    }

    /// Opens the search bar with a text in it.
    pub fn find_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_finder(window, cx);
        if let Some(f) = &self.finder {
            f.field.update(cx, |field, cx| {
                field.text = text.into();
                cx.emit(Edited);
                cx.notify();
            });
        }
        // After the search bar has heard of the text.
        let this = cx.entity();
        cx.defer(move |cx| {
            this.update(cx, |this, _| {
                if let Some(f) = &mut this.finder {
                    (f.jump, f.wait) = (true, true);
                }
            })
        });
    }

    /// Searches again after the terminal was replaced.
    pub(crate) fn find_again(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &mut self.finder else { return };
        f.jump = true;
        let text = f.field.read(cx).text.clone();
        self.act(cx, |s| s.find(&text));
        self.keep_finding(cx);
    }

    /// The last match stays selected, so that it can be copied.
    fn close_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        self.act(cx, |s| s.find(""));
        window.focus(&self.focus.clone(), cx);
    }

    /// Searches what is new, a bit at a time.
    pub(crate) fn keep_finding(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.finder.as_mut().filter(|f| f.task.is_none()) else { return };
        f.task = Some(cx.spawn(async move |this, cx| {
            while let Ok(true) = this.update(cx, Self::find_a_bit) {
                cx.background_executor().timer(Duration::from_millis(1)).await;
            }
        }));
    }

    fn find_a_bit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(f) = &mut self.finder else { return false };
        let Some(s) = &mut self.screen else {
            f.task = None;
            return false;
        };
        let more = s.find_step(BUDGET).unwrap_or(false);
        if f.jump && s.found().is_ok_and(|f| f.total > 0) {
            (f.jump, f.wait) = (false, false);
            let _ = s.find_next(true);
        }
        if !more {
            f.jump = f.wait;
            f.task = None;
        }
        cx.notify();
        more
    }

    fn finder_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.finder.as_ref().filter(|f| !f.field.read(cx).is_composing()) else { return };
        // The text may just have changed.
        let jumping = f.jump;
        let k = &e.keystroke;
        match k.key.as_str() {
            "escape" => self.close_finder(window, cx),
            "enter" if jumping && f.task.is_some() => {}
            "enter" => self.act(cx, |s| s.find_next(!k.modifiers.shift)),
            "up" => self.act(cx, |s| s.find_next(true)),
            "down" => self.act(cx, |s| s.find_next(false)),
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(crate) fn finder_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let f = self.finder.as_ref()?;
        let look = &self.look.appearance;
        let (fg, bg) = (color(look.foreground), color(look.background));
        let found = self.screen.as_ref().map(Screen::found).and_then(Result::ok).unwrap_or_default();
        let count = match (found.current, found.total) {
            _ if f.field.read(cx).text.is_empty() => String::new(),
            (_, 0) if f.task.is_some() => "Searching…".into(),
            (_, 0) => "No matches".into(),
            (Some(i), n) => format!("{} of {n}", i + 1),
            (None, n) => n.to_string(),
        };
        let bar = div()
            .absolute()
            .top_2()
            .right_2()
            .w(px(300.))
            .max_w(relative(0.95))
            .h(px(30.))
            .px_3()
            .gap_3()
            .flex()
            .items_center()
            .occlude()
            .rounded_md()
            .border_1()
            .border_color(fg.opacity(0.25))
            .bg(bg.blend(fg.opacity(0.06)))
            .shadow_md()
            .text_size(px(13.))
            .text_color(fg)
            .on_key_down(cx.listener(Self::finder_key))
            .child(f.field.clone())
            .child(div().flex_shrink_0().text_color(fg.opacity(0.5)).child(count));
        Some(bar)
    }
}
