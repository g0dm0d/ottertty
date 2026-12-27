//! Questions with buttons, drawn like the palette. GPUI has none of its own on Linux but a plain
//! white box without keys, and the system's own look like another program.
use crate::{
    dress,
    settings::{self, Settings},
    window::WindowView,
};
use gpui::{prelude::FluentBuilder, *};
use std::time::{Duration, Instant};

/// Keys count after this long without one. A question can come while the user types, and what was
/// meant for a program must not answer it.
const QUIET: Duration = Duration::from_millis(300);
/// The most of a long text that shows at once.
const DETAIL: Pixels = px(240.);
/// How far a key scrolls it.
const STEP: Pixels = px(40.);
/// How often a question looks whether the one before it is answered.
const BUSY: Duration = Duration::from_millis(200);

/// Shows every `Window::prompt` this way.
pub fn install(cx: &mut App) {
    cx.set_prompt_builder(|_, title, detail, buttons, handle, window, cx| {
        let ask = cx.new(|cx| Ask {
            title: title.to_owned().into(),
            detail: detail.map(|d| d.to_owned().into()),
            buttons: buttons.iter().map(|b| b.label().clone()).collect(),
            selected: 0,
            quiet_since: Instant::now(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
        });
        handle.with_view(ask, window, cx)
    });
}

/// Waits until the window shows no question: another one would take its place, unanswered.
pub async fn is_free(window: AnyWindowHandle, cx: &mut AsyncApp) -> Result<()> {
    while window.update(cx, |_, window, _| window.has_active_prompt())? {
        cx.background_executor().timer(BUSY).await;
    }
    Ok(())
}

struct Ask {
    title: SharedString,
    detail: Option<SharedString>,
    /// The first one does it, the last one leaves it.
    buttons: Vec<SharedString>,
    selected: usize,
    /// When the question came, or the last key that didn't count.
    quiet_since: Instant,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for Ask {}

impl Focusable for Ask {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[derive(Debug, PartialEq)]
enum Press {
    Select(usize),
    Answer(usize),
    Scroll(f32),
}

/// What a key does. The first button is at the right.
fn press(k: &Keystroke, selected: usize, buttons: &[SharedString]) -> Option<Press> {
    let (count, m) = (buttons.len(), k.modifiers);
    if count == 0 || m.control || m.alt || m.platform {
        return None;
    }
    let left = Press::Select((selected + 1) % count);
    let right = Press::Select((selected + count - 1) % count);
    Some(match k.key.as_str() {
        "enter" => Press::Answer(selected),
        "escape" => Press::Answer(count - 1),
        "left" => left,
        "right" => right,
        "tab" if m.shift => right,
        "tab" => left,
        "up" => Press::Scroll(1.),
        "down" => Press::Scroll(-1.),
        key => {
            let mut fits = (0..count).filter(|i| {
                let first = buttons[*i].chars().next();
                first.is_some_and(|c| c.to_lowercase().to_string() == key.to_lowercase())
            });
            let at = fits.next()?;
            // "C" could be both Close and Cancel.
            fits.next().is_none().then_some(Press::Answer(at))?
        }
    })
}

impl Ask {
    fn answer(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(PromptResponse(at));
        // What had the focus before may be gone by now.
        window.defer(cx, |window, cx| {
            if let Some(Some(view)) = window.root::<WindowView>() {
                view.update(cx, |v, cx| v.sync(window, cx));
            }
        });
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.quiet_since.elapsed() < QUIET {
            self.quiet_since = Instant::now();
            return;
        }
        match press(&e.keystroke, self.selected, &self.buttons) {
            // The key may still be down from before.
            Some(Press::Answer(_)) if e.is_held => return,
            Some(Press::Answer(at)) => return self.answer(at, window, cx),
            Some(Press::Select(at)) => self.selected = at,
            Some(Press::Scroll(by)) => {
                let y = self.scroll.offset().y + STEP * by;
                self.scroll.set_offset(point(px(0.), y.min(px(0.)).max(-self.scroll.max_offset().y)));
            }
            None => return,
        }
        cx.notify();
    }
}

impl Render for Ask {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Every time anew, since the theme can change meanwhile.
        let look = settings::appearance(window, cx);
        let (fg, bg) = (crate::rows::color(look.foreground), crate::rows::color(look.background));
        let settings = cx.global::<Settings>();
        let (ui, font) = (&settings.config.ui, dress::family(settings));
        let (look, size) = (ui.palette.clone(), px(ui.font.size + 1.));
        let last = self.buttons.len().saturating_sub(1);
        let buttons = self.buttons.iter().enumerate().rev().map(|(at, label)| {
            let selected = at == self.selected;
            let key = match at {
                _ if selected => "⏎",
                _ if at == last => "esc",
                _ => "",
            };
            div()
                .id(at)
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .rounded(px(look.radius))
                .border_1()
                .border_color(fg.opacity(if selected { 0.4 } else { 0.15 }))
                .when(selected, |d| d.bg(fg.opacity(0.15)))
                .when(!selected, |d| d.hover(|d| d.bg(fg.opacity(0.08))))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.answer(at, window, cx)))
                .child(label.clone())
                .child(div().text_color(fg.opacity(0.5)).child(key))
        });
        let detail = self.detail.clone().map(|text| {
            div()
                .id("detail")
                .max_h(DETAIL)
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .text_color(fg.opacity(0.7))
                .child(text)
        });
        let card = div()
            .w(px(look.width))
            .max_w(relative(0.9))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(look.radius))
            .border_1()
            .border_color(fg.opacity(0.25))
            .bg(bg.blend(fg.opacity(0.06)))
            .shadow_lg()
            .child(div().child(self.title.clone()))
            .children(detail)
            .child(div().flex().justify_end().gap_2().pt_1().children(buttons.collect::<Vec<_>>()));
        div()
            .size_full()
            .occlude()
            .cursor_default()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .flex()
            .justify_center()
            .items_start()
            // Where the palette is.
            .pt(px(60.))
            .when_some(font, |d, font| d.font_family(font))
            .text_size(size)
            .text_color(fg)
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    // Not everything: GPUI has its own `test`.
    use super::{Press, press};
    use crate::menu::stroke;

    #[test]
    fn keys_choose_and_press_the_buttons() {
        let buttons = ["Update".into(), "Later".into()];
        for (key, selected, does) in [
            ("enter", 0, Some(Press::Answer(0))),
            ("enter", 1, Some(Press::Answer(1))),
            ("escape", 0, Some(Press::Answer(1))),
            ("left", 0, Some(Press::Select(1))),
            ("right", 1, Some(Press::Select(0))),
            ("tab", 1, Some(Press::Select(0))),
            ("shift-tab", 0, Some(Press::Select(1))),
            ("u", 1, Some(Press::Answer(0))),
            ("shift-l", 0, Some(Press::Answer(1))),
            ("x", 0, None),
            ("ctrl-u", 0, None),
            ("down", 0, Some(Press::Scroll(-1.))),
        ] {
            assert_eq!(press(&stroke(key).unwrap(), selected, &buttons), does, "{key}");
        }
    }

    #[test]
    fn of_two_buttons_with_one_letter_the_letter_presses_none() {
        let buttons = ["Close".into(), "Cancel".into()];
        assert_eq!(press(&stroke("c").unwrap(), 0, &buttons), None);
    }
}
