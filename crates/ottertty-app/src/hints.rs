//! What can follow the first keys of a shortcut with several, shown while the next one is awaited.
use crate::{
    dress::Colors,
    menu::{CancelKeys, Leading, OS, title},
    settings::Settings,
    window::{WindowView, blend},
};
use gpui::*;
use std::time::Duration;

/// Whoever knows the keys is done before this and sees nothing.
const PATIENCE: Duration = Duration::from_millis(300);
const COLUMN: Pixels = px(230.);

/// The keys of `resize_mode`.
const RESIZE: [(&str, &str); 5] = [
    ("H", "Move Divider Left"),
    ("J", "Move Divider Down"),
    ("K", "Move Divider Up"),
    ("L", "Move Divider Right"),
    ("=", "Make Panes Even"),
];

/// The keys pressed so far, and what may follow.
pub(crate) struct Hints {
    pressed: String,
    next: Vec<(String, String)>,
    /// None while the wait goes on, so that a quick next key shows nothing.
    wait: Option<Task<()>>,
}

fn written(k: &Keystroke) -> String {
    k.display(OS).to_string()
}

/// What each next key does, sorted by key. One that leads to more keys has the name of its group,
/// or else says to how many.
fn next(
    pressed: usize,
    all: Vec<(Vec<Keystroke>, String)>,
    group: impl Fn(&[Keystroke]) -> Option<String>,
) -> Vec<(String, String)> {
    let mut found: Vec<(Keystroke, String, usize)> = vec![];
    for (keys, title) in all {
        let Some(k) = keys.get(pressed) else { continue };
        let more = usize::from(keys.len() > pressed + 1);
        match found.iter_mut().find(|(f, ..)| (&f.key, f.modifiers) == (&k.key, k.modifiers)) {
            Some((.., count)) => *count += more,
            None => {
                let title = if more > 0 { group(&keys[..=pressed]).unwrap_or_default() } else { title };
                found.push((k.clone(), title, more));
            }
        }
    }
    // h, H and Ctrl+H stand together, then come named keys like Tab, and groups are last.
    found.sort_by_key(|(k, _, more)| {
        let m = k.modifiers;
        (*more > 0, k.key.chars().count() > 1, k.key.clone(), m.platform, m.alt, m.control, m.shift)
    });
    let line = |(k, title, more): (Keystroke, String, usize)| {
        let what = match more {
            0 => title,
            _ if !title.is_empty() => format!("{title}…"),
            1 => "1 more key…".into(),
            n => format!("{n} more keys…"),
        };
        (written(&k), what)
    };
    found.into_iter().map(line).collect()
}

impl WindowView {
    /// Some keys of a shortcut were pressed, or the wait for the rest is over.
    pub(crate) fn keys_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(keys) = window.pending_input_keystrokes().filter(|k| !k.is_empty()).map(<[_]>::to_vec) else {
            if self.hints.take().is_some() {
                cx.notify();
            }
            return;
        };
        // After a letter GPUI would give up in a second. Reading takes longer.
        window.set_pending_input_timeout_paused(&cx.entity(), true, cx);
        let settings = cx.global::<Settings>();
        if !settings.config.key_hints {
            return;
        }
        let bindings = window.possible_bindings_for_input(&keys).into_iter();
        let bindings = bindings.filter(|b| !b.action().partial_eq(&CancelKeys));
        let all = bindings.map(|b| {
            let keys = b.keystrokes().iter().map(|k| k.inner().clone()).collect();
            (keys, title(b.action(), &settings.loaded.binds))
        });
        let group = |keys: &[Keystroke]| cx.global::<Leading>().group(keys).map(str::to_owned);
        let next = next(keys.len(), all.collect(), group);
        let pressed = keys.iter().map(written).collect::<Vec<_>>().join(" ");
        // Once they show, the next keys change them at once.
        let shown = self.hints.as_ref().is_some_and(|h| h.wait.is_none());
        let wait = (!shown).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PATIENCE).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(h) = &mut this.hints {
                        // This very task, which has nothing left to do.
                        if let Some(me) = h.wait.take() {
                            me.detach();
                        }
                        cx.notify();
                    }
                });
            })
        });
        self.hints = Some(Hints { pressed, next, wait });
        cx.notify();
    }

    pub(crate) fn key_hints(&self, around: Edges<Pixels>, colors: &Colors, cx: &App) -> Option<Div> {
        let (head, end, rows) = if self.resizing {
            let rows = RESIZE.map(|(key, what)| (key.to_owned(), what.to_owned()));
            ("Resize Panes".to_owned(), "Esc ends", rows.to_vec())
        } else {
            let h = self.hints.as_ref().filter(|h| h.wait.is_none())?;
            (format!("{} …", h.pressed), "Esc cancels", h.next.clone())
        };
        let ui = &cx.global::<Settings>().config.ui;
        let row = |(key, what): &(String, String)| {
            let key = div().w(px(52.)).flex_shrink_0().text_right().text_color(colors.accent).child(key.clone());
            let what = div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(what.clone());
            div().w(COLUMN).h(px(22.)).flex().items_center().gap_2().child(key).child(what)
        };
        let top = div().flex().justify_between().px_2().pb_1().text_color(colors.muted);
        let panel = div()
            .absolute()
            .left(around.left + px(12.))
            .right(around.right + px(12.))
            .bottom(around.bottom + px(12.))
            .max_h(relative(0.8))
            .overflow_hidden()
            .occlude()
            .rounded(px(ui.palette.radius))
            .border_1()
            .border_color(colors.fg.opacity(0.25))
            .bg(blend(colors.bg, colors.fg, 0.06))
            .shadow_lg()
            .p_2()
            .text_size(px(ui.font.size + 1.))
            .text_color(colors.fg)
            .child(top.child(head).child(end))
            .child(div().flex().flex_wrap().children(rows.iter().map(row)));
        Some(panel)
    }
}

#[cfg(test)]
mod tests {
    // Not everything: GPUI has its own `test`.
    use super::next;
    use crate::menu::stroke;

    #[test]
    fn next_keys_are_sorted_and_longer_ones_counted() {
        let keys = |s: &str| s.split(' ').map(|k| stroke(k).unwrap()).collect::<Vec<_>>();
        let all = [
            ("ctrl-a tab", "Recent Tab"),
            ("ctrl-a w l", "Right"),
            ("ctrl-a shift-h", "Move"),
            ("ctrl-a w h", "Left"),
            ("ctrl-a h", "Focus"),
            ("ctrl-a a", "Send"),
            ("ctrl-a g s", "Status"),
        ];
        let all: Vec<_> = all.map(|(k, t)| (keys(k), t.to_owned())).into();
        let group = |k: &[_]| (k == keys("ctrl-a g")).then(|| "Git".to_owned());
        let what = |n, all| next(n, all, group).into_iter().map(|(_, what)| what).collect::<Vec<_>>();
        assert_eq!(what(1, all.clone()), ["Send", "Focus", "Move", "Recent Tab", "Git…", "2 more keys…"]);
        let deeper = all.into_iter().filter(|(k, _)| k.len() > 2 && k[1].key == "w").collect();
        assert_eq!(what(2, deeper), ["Left", "Right"]);
    }
}
