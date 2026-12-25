//! Opening again what was closed.
use crate::{
    menu::{ReopenClosed, ReopenLast},
    palette::Item,
    window::{Pick, WindowView},
};
use gpui::*;
use ottertty_client::{Client, Error, address::Address, closed};
use ottertty_proto::api::{Call, ClosedInfos, Empty, ErrorCode, PanePlace, ReopenParams};

impl WindowView {
    pub(crate) fn reopen_last(&mut self, _: &ReopenLast, window: &mut Window, cx: &mut Context<Self>) {
        self.reopen(self.here.clone(), None, window, cx);
    }

    /// Opens again what has this ID on that computer, or what was closed last there.
    pub(crate) fn reopen(&mut self, at: Address, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let to = at.clone();
        let reopening = cx
            .background_executor()
            .spawn(async move { Client::connect(&to)?.call::<PanePlace>(Call::ClosedReopen(ReopenParams { id })) });
        cx.spawn_in(window, async move |this, cx| {
            let done = reopening.await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                // The server has focused it, so a window that shows the session follows by itself.
                Ok(p) if this.workspace.as_ref().is_some_and(|w| w.session.id == p.session) => {}
                Ok(p) => this.show(&at, &p.session, window, cx),
                Err(e) => this.say(problem(&e), cx),
            });
        })
        .detach();
    }

    /// Lists what can be opened again on the computer of the shown session.
    pub(crate) fn ask_reopen(&mut self, _: &ReopenClosed, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let (at, to) = (self.here.clone(), self.here.clone());
        let listing = cx
            .background_executor()
            .spawn(async move { Client::connect(&to)?.call::<ClosedInfos>(Call::ClosedList(Empty {})) });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let closed = match listed {
                    Ok(c) => c.closed,
                    Err(e) => return this.say(problem(&e), cx),
                };
                if closed.is_empty() {
                    return this.say(NOTHING.into(), cx);
                }
                // The home of another computer is unknown here.
                let home = std::env::home_dir().filter(|_| at.host().is_none());
                let item = |c| Item {
                    title: closed::name(c, home.as_deref()),
                    note: closed::note(c),
                    value: Pick::Reopen(at.clone(), c.id.clone()),
                };
                let items = closed.iter().map(item).collect();
                // Something else may have been opened meanwhile.
                if this.palette.is_none() {
                    this.ask("What to open again", String::new(), Some(items), None, window, cx);
                }
            });
        })
        .detach();
    }
}

const NOTHING: &str = "Nothing was closed lately.";

fn problem(e: &Error) -> String {
    match e {
        Error::Api(e) if e.code == ErrorCode::NotFound => NOTHING.into(),
        e => format!("Can't open it again: {e:#}."),
    }
}
