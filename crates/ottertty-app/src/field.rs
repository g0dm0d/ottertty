//! One line of text to type into, with input methods. It is edited at its end.
use crate::{composing, menu::Paste};
use gpui::*;
use std::ops::Range;

pub struct Field {
    /// Shown while there is no text.
    prompt: SharedString,
    pub text: String,
    marked: Option<String>,
    pub focus: FocusHandle,
    color: Hsla,
    /// Shows dots instead of the text.
    pub secret: bool,
}

/// The text has changed.
pub struct Edited;

impl EventEmitter<Edited> for Field {}

impl Field {
    pub fn new(prompt: impl Into<SharedString>, text: String, color: Hsla, cx: &mut Context<Self>) -> Self {
        Field { prompt: prompt.into(), text, marked: None, focus: cx.focus_handle(), color, secret: false }
    }

    /// Shows another color, while a theme is previewed.
    pub fn set_color(&mut self, color: Hsla, cx: &mut Context<Self>) {
        self.color = color;
        cx.notify();
    }

    /// While an input method is composing, keys belong to it.
    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    fn edit(&mut self, change: impl FnOnce(&mut String), cx: &mut Context<Self>) {
        change(&mut self.text);
        cx.emit(Edited);
        cx.notify();
    }

    fn key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_composing() {
            return;
        }
        let m = e.keystroke.modifiers;
        match e.keystroke.key.as_str() {
            "backspace" if m.platform => self.edit(String::clear, cx),
            "u" if m.control => self.edit(String::clear, cx),
            "backspace" if m.alt => self.edit(cut_word, cx),
            "w" if m.control => self.edit(cut_word, cx),
            "backspace" => self.edit(|t| t.truncate(t.char_indices().next_back().map_or(0, |(i, _)| i)), cx),
            // Text arrives through the input method, and the rest is up to whoever has the field.
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn cut_word(text: &mut String) {
    let rest = text.trim_end();
    text.truncate(rest.rfind(char::is_whitespace).map_or(0, |i| i + 1));
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (view, focus) = (cx.entity(), self.focus.clone());
        // Listens for text; draws nothing.
        let input = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
            },
        );
        let typed = format!("{}{}", self.text, self.marked.as_deref().unwrap_or_default());
        let typed = if self.secret { "•".repeat(typed.chars().count()) } else { typed };
        let line = if typed.is_empty() {
            div().text_color(self.color.opacity(0.4)).child(self.prompt.clone())
        } else {
            // The end is what matters while typing.
            div().overflow_hidden().whitespace_nowrap().text_ellipsis_start().child(typed)
        };
        let cursor = div().w(px(1.5)).h(px(16.)).flex_shrink_0().bg(self.color);
        div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                this.edit(|t| t.push_str(text.lines().next().unwrap_or_default()), cx);
            }))
            .child(input.absolute().size_full())
            .child(line)
            .child(cursor)
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (text, range) = composing::slice(self.marked.as_ref()?, range);
        *adjusted = Some(range);
        Some(text.to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.marked.as_deref().map_or(0, composing::len);
        Some(UTF16Selection { range: end..end, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|t| 0..composing::len(t))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.marked.take() {
            self.edit(|t| t.push_str(&text), cx);
        }
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.edit(|t| t.extend(text.chars().filter(|c| !c.is_control())), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::cut_word;

    #[test]
    fn words_are_cut_from_the_end() {
        let mut text = "split  вниз ".to_owned();
        cut_word(&mut text);
        assert_eq!(text, "split  ");
        cut_word(&mut text);
        assert_eq!(text, "");
    }
}
