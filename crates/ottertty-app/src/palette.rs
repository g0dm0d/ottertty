//! The palette: a line of text and a list to choose from. Without a list it asks for a name.
use crate::{
    field::{Edited, Field},
    settings::Settings,
};
use gpui::*;
use ottertty_client::fuzzy;

/// As many as fit into a small window.
const SHOWN: usize = 10;
const ROW: Pixels = px(26.);

#[derive(Clone)]
pub struct Item<T> {
    pub title: String,
    /// A shortcut, or what kind of thing it is.
    pub note: String,
    pub value: T,
}

/// Makes an item out of a text, if it fits.
pub type Make<T> = fn(&str) -> Option<Item<T>>;

pub enum Outcome<T> {
    Chosen(T),
    /// Another item became the selected one.
    Moved(T),
    /// The text that was asked for.
    Named(String),
    Dismissed,
}

pub struct Palette<T: 'static> {
    /// None when only a text is wanted.
    items: Option<Vec<Item<T>>>,
    /// Makes an item out of the text itself, shown after the others.
    typed: Option<Make<T>>,
    extra: Option<Item<T>>,
    /// The items that fit the text, best first. The extra one has the index after the last.
    found: Vec<usize>,
    selected: usize,
    /// The index in the items of the item last said to be selected, so it is not said twice.
    last: Option<usize>,
    /// The text stays as it was typed.
    exact: bool,
    field: Entity<Field>,
    /// The field's.
    pub focus: FocusHandle,
    colors: (Hsla, Hsla),
    _edited: Subscription,
}

impl<T> EventEmitter<Outcome<T>> for Palette<T> {}

impl<T: Clone + 'static> Palette<T> {
    pub fn new(
        prompt: impl Into<SharedString>,
        text: String,
        items: Option<Vec<Item<T>>>,
        colors: (Hsla, Hsla),
        selected: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| Field::new(prompt, text, colors.0, cx));
        let edited = cx.subscribe(&field, |this, _, _: &Edited, cx| {
            this.search(cx);
            this.moved(cx);
            cx.notify();
        });
        let focus = field.read(cx).focus.clone();
        let mut this = Palette {
            items,
            typed: None,
            extra: None,
            found: vec![],
            selected: 0,
            last: None,
            exact: false,
            field,
            focus,
            colors,
            _edited: edited,
        };
        this.search(cx);
        // The palette can open with one item selected, and that is not a move.
        this.selected = selected.min(this.found.len().saturating_sub(1));
        this.last = this.selected_item();
        this
    }

    /// Asks for a password.
    pub fn secret(prompt: impl Into<SharedString>, colors: (Hsla, Hsla), cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(prompt, String::new(), None, colors, 0, cx);
        this.exact = true;
        this.field.update(cx, |f, _| f.secret = true);
        this
    }

    /// Lets the text itself be chosen, as what `item` makes of it.
    pub fn or_typed(mut self, item: Make<T>) -> Self {
        self.typed = Some(item);
        self
    }

    fn item(&self, at: usize) -> Option<&Item<T>> {
        let items = self.items.as_ref()?;
        items.get(at).or(self.extra.as_ref().filter(|_| at == items.len()))
    }

    /// Adds items that took a moment to find.
    pub fn add(&mut self, more: Vec<Item<T>>, cx: &mut Context<Self>) {
        if let Some(items) = &mut self.items {
            items.extend(more);
            let selected = self.selected;
            self.search(cx);
            self.selected = selected.min(self.found.len().saturating_sub(1));
            // Adding items is not a move, so the selection is only remembered.
            self.last = self.selected_item();
            cx.notify();
        }
    }

    /// Shows the colors of another theme, while its preview is shown.
    pub fn set_colors(&mut self, colors: (Hsla, Hsla), cx: &mut Context<Self>) {
        self.colors = colors;
        self.field.update(cx, |field, cx| field.set_color(colors.0, cx));
        cx.notify();
    }

    fn search(&mut self, cx: &App) {
        let text = &self.field.read(cx).text;
        let items = self.items.iter().flatten().enumerate();
        let mut found: Vec<_> = items.filter_map(|(i, item)| Some((fuzzy::score(text, &item.title)?, i))).collect();
        // Equals stay in their order.
        found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        self.found = found.into_iter().map(|(_, i)| i).collect();
        self.extra = self.typed.and_then(|make| make(text));
        let same = self.items.iter().flatten().any(|i| i.title == text.trim());
        if self.extra.is_some() && !same {
            self.found.push(self.items.as_ref().map_or(0, Vec::len));
        }
        self.selected = 0;
    }

    /// The index in the items of the selected item, when the list is not empty.
    fn selected_item(&self) -> Option<usize> {
        self.found.get(self.selected).copied()
    }

    /// Says that another item became the selected one; never says the same item twice.
    fn moved(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.selected_item() else { return };
        if self.last == Some(at) {
            return;
        }
        self.last = Some(at);
        if let Some(item) = self.item(at) {
            cx.emit(Outcome::Moved(item.value.clone()));
        }
    }

    fn accept(&mut self, cx: &mut Context<Self>) {
        let outcome = match &self.items {
            None if self.exact => Outcome::Named(self.field.read(cx).text.clone()),
            None => Outcome::Named(self.field.read(cx).text.trim().to_owned()),
            Some(_) => match self.selected_item().and_then(|i| self.item(i)) {
                Some(item) => Outcome::Chosen(item.value.clone()),
                None => return,
            },
        };
        cx.emit(outcome);
    }

    fn key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.field.read(cx).is_composing() {
            return;
        }
        let k = &e.keystroke;
        let m = k.modifiers;
        let count = self.found.len();
        match k.key.as_str() {
            "escape" => cx.emit(Outcome::Dismissed),
            "enter" => self.accept(cx),
            "up" if count > 0 => self.selected = (self.selected + count - 1) % count,
            "down" if count > 0 => self.selected = (self.selected + 1) % count,
            "p" if m.control && count > 0 => self.selected = (self.selected + count - 1) % count,
            "n" if m.control && count > 0 => self.selected = (self.selected + 1) % count,
            _ => return,
        }
        self.moved(cx);
        cx.stop_propagation();
        cx.notify();
    }
}

impl<T: Clone + 'static> Render for Palette<T> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (fg, bg) = self.colors;
        let ui = &cx.global::<Settings>().config.ui;
        let (look, size) = (ui.palette.clone(), px(ui.font.size + 1.));
        let first = (self.selected + 1).saturating_sub(SHOWN);
        let rows = self.found.iter().enumerate().skip(first).take(SHOWN).map(|(at, i)| {
            let item = self.item(*i).expect("found items exist");
            let choose = cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                this.selected = at;
                this.accept(cx);
                cx.stop_propagation();
            });
            div()
                .flex()
                .h(ROW)
                .px_3()
                .gap_3()
                .items_center()
                .justify_between()
                .bg(if at == self.selected { fg.opacity(0.15) } else { transparent_black() })
                .on_mouse_down(MouseButton::Left, choose)
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(item.title.clone()))
                .child(div().flex_shrink_0().text_color(fg.opacity(0.5)).child(item.note.clone()))
        });
        let nothing = (self.items.is_some() && self.found.is_empty()).then(|| {
            div().px_3().h(ROW).text_color(fg.opacity(0.5)).child(if self.typed.is_some() {
                ""
            } else {
                "Nothing found"
            })
        });
        div()
            .w(px(look.width))
            .max_w(relative(0.9))
            .flex()
            .flex_col()
            .pb_1()
            .rounded(px(look.radius))
            .border_1()
            .border_color(fg.opacity(0.25))
            .bg(bg.blend(fg.opacity(0.06)))
            .shadow_lg()
            .text_size(size)
            .text_color(fg)
            .on_key_down(cx.listener(Self::key_down))
            .child(div().flex().h(px(36.)).px_3().items_center().child(self.field.clone()))
            .children(rows.collect::<Vec<_>>())
            .children(nothing)
    }
}
