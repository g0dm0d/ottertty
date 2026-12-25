//! The sidebar: every session, and the programs in them that say how they are doing.

use crate::{
    carry::DraggedPane,
    dress::Colors,
    logins,
    menu::{ConnectHost, ToggleSidebar},
    servers::{self, Server},
    settings::Settings,
    widgets::TITLEBAR,
    window::{WindowView, sign},
    windows,
};
use gpui::{prelude::FluentBuilder, *};
use ottertty_client::{
    Address,
    look::Edge,
    sidebar::{AgentRow, SessionRow, rows},
    widget::{Place, Slot},
};
use std::time::{Duration, Instant};

/// How often the ages are redrawn while the sidebar shows any, so they keep moving.
const AGE: Duration = Duration::from_secs(10);

impl WindowView {
    /// Shows or hides the sidebar.
    pub(crate) fn toggle_sidebar(&mut self, _: &ToggleSidebar, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        self.tick_ages(window, cx);
        cx.notify();
    }

    /// Redraws every [`AGE`] while the sidebar is open and shows ages, so that they keep
    /// moving on their own. No timer while the sidebar is closed or shows none.
    pub(crate) fn tick_ages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let showing =
            self.sidebar && self.servers.iter().any(|s| s.inbox.as_ref().is_some_and(|i| !i.since.is_empty()));
        if !showing {
            self.age_timer = Task::ready(());
            return;
        }
        self.age_timer = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(AGE).await;
            let _ = this.update_in(cx, |this, window, cx| {
                cx.notify();
                this.tick_ages(window, cx);
            });
        });
    }

    /// The sidebar itself, at the left of the window.
    pub(crate) fn sidebar(&self, colors: &Colors, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fg = colors.fg;
        let ui = cx.global::<Settings>().config.ui.clone();
        let (look, size) = (ui.sidebar.clone(), px(ui.font.size));
        let current = self.workspace.as_ref().map(|w| w.session.id.clone());
        let places = self.places();
        // With this computer alone, there is nothing to tell apart.
        let several = self.servers.len() > 1;
        let groups = self.servers.iter().map(|server| {
            let all = server.inbox.as_ref();
            let all = all.map_or_else(Vec::new, |i| rows(&i.sessions, &i.since, Instant::now(), &places));
            // What is out of date is still there, but pale.
            let list = div()
                .flex_col()
                .when(!server.live && server.address.host().is_some(), |d| d.opacity(0.5))
                .children(all.iter().map(|r| {
                    let own = ui.sidebar.item.is_some().then(|| {
                        let slot = Slot::Session(r.id.clone());
                        self.drawn(self.widgets.shown.get(&slot), &format!("session {}", r.id), colors, cx)
                    });
                    session_row(&server.address, r, current.as_deref(), own, colors, cx)
                }));
            div()
                .flex_col()
                .when(several, |d| d.pb_2().child(heading(server, colors, cx)))
                .child(list)
                .child(new_session(&server.address, colors, cx))
                .children(self.port_rows(&server.address, colors, cx))
        });
        let groups: Vec<_> = groups.collect();
        let connect = line(colors).child("+ Connect to Host…").on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.connect_host(&ConnectHost, window, cx);
            }),
        );
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(look.width))
            .flex()
            .flex_col()
            .occlude()
            // A bit lighter than the terminal's, like the tab bar's.
            .bg(colors.bar)
            .map(|d| if look.side == Edge::Left { d.left_0().border_r_1() } else { d.right_0().border_l_1() })
            .border_color(colors.border)
            .text_size(size)
            .text_color(fg)
            // The system's buttons lie over it.
            .when(self.own_titlebar && look.side == Edge::Left && !window.is_fullscreen(), |d| {
                d.child(self.grip().h(TITLEBAR).flex_shrink_0())
            })
            .children(self.place(Place::SidebarTop, colors, cx).map(|w| div().flex_shrink_0().p_2().child(w)))
            .child(div().id("sidebar").flex_1().min_h_0().overflow_y_scroll().flex_col().children(groups))
            .children(self.place(Place::SidebarBottom, colors, cx).map(|w| div().flex_shrink_0().p_2().child(w)))
            // Always in sight, however long the list is.
            .child(div().flex_shrink_0().border_t_1().border_color(colors.border).child(connect))
    }
}

/// One session: its color bar, its name and directory, and the agents in it.
fn session_row(
    at: &Address,
    row: &SessionRow,
    current: Option<&str>,
    own: Option<AnyElement>,
    colors: &Colors,
    cx: &mut Context<WindowView>,
) -> Div {
    let color = colors.basic[row.color];
    let (at, id) = (at.clone(), row.id.clone());
    // A pane from the shown session can go to another one on the same computer.
    let (from, to) = (at.clone(), row.id.clone());
    let elsewhere = Some(row.id.as_str()) != current;
    let dropped = cx.listener(move |this, held: &DraggedPane, _, cx| {
        if this.here == from {
            this.put_in_new_tab(&held.id, Some(to.clone()));
        } else {
            this.say("A pane can't go to another computer.".into(), cx);
        }
    });
    let show = cx.listener(move |this, e: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        if e.modifiers.secondary(cx) {
            return windows::present(at.clone(), id.clone(), cx);
        }
        logins::want(&at, window, cx);
        this.show(&at, &id, window, cx);
    });
    div()
        .flex()
        .when(Some(row.id.as_str()) == current, |d| d.bg(color.opacity(0.15)))
        .when_some(colors.hover.filter(|_| elsewhere), |d, hover| d.hover(move |d| d.bg(hover)))
        .on_mouse_down(MouseButton::Left, show)
        .when(elsewhere, |d| {
            d.drag_over::<DraggedPane>(move |style, _, _, _| style.bg(color.opacity(0.3))).on_drop(dropped)
        })
        .child(div().w(px(3.)).flex_shrink_0().bg(color))
        .child(match own {
            Some(own) => div().flex_1().min_w_0().p_2().child(own),
            None => div()
                .flex_1()
                .min_w_0()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl(px(8.))
                        .pr(px(8.))
                        .pt(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(row.name.clone()),
                        )
                        .children(row.state.map(|s| div().flex_shrink_0().text_color(colors.state(s)).child(sign(s)))),
                )
                .child(
                    div()
                        .pl(px(8.))
                        .pr(px(8.))
                        .pb(px(6.))
                        .text_size(px(10.))
                        .text_color(colors.muted)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(row.directory.clone()),
                )
                .children(row.agents.iter().map(|a| agent_row(a, colors, cx))),
        })
}

/// One pane with a status, under its session.
fn agent_row(row: &AgentRow, colors: &Colors, cx: &mut Context<WindowView>) -> Div {
    let pane = row.pane.clone();
    let go = cx.listener(move |this, _: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        this.go(&pane, window, cx);
    });
    div()
        .flex()
        .items_center()
        .gap_1()
        // Indented under the session's name.
        .pl(px(16.))
        .pr(px(8.))
        .py(px(1.))
        .on_mouse_down(MouseButton::Left, go)
        .child(div().flex_shrink_0().text_color(colors.state(row.state)).child(sign(row.state)))
        .child(div().flex_shrink_0().child(row.app.clone()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(colors.muted)
                .child(row.text.clone()),
        )
        .child(div().flex_shrink_0().text_color(colors.muted).child(row.age.clone()))
}

/// The name of a computer above its sessions, and what is wrong with the connection to it.
fn heading(server: &Server, colors: &Colors, cx: &mut Context<WindowView>) -> Div {
    let fg = colors.fg;
    let here = if cfg!(target_os = "macos") { "This Mac" } else { "This Computer" };
    let name = servers::called(&server.address, cx).unwrap_or_else(|| here.into());
    // With a name of its own, the address is still worth knowing.
    let address = server.address.host().filter(|h| h.to_string() != name).map(|h| h.short().to_owned());
    let at = server.address.clone();
    let again = cx.listener(move |this, e: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        if e.click_count == 2 {
            return this.ask_host_name(&at, window, cx);
        }
        logins::want(&at, window, cx);
        // Not later but now, if somebody wants to know.
        match this.server(&at) {
            // Asks whether to install it.
            Some(s) if s.missing => this.connect(at.clone(), window, cx),
            Some(s) if !s.live => this.listen(&at, window, cx),
            _ => {}
        }
    });
    let remove = server.address.host().map(|_| {
        let at = server.address.clone();
        div()
            .id(SharedString::from(format!("remove {}", server.address)))
            .flex_shrink_0()
            .px_1()
            .text_color(fg.opacity(0.4))
            .hover(|d| d.text_color(fg))
            .child("×")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.forget(&at, window, cx);
                }),
            )
    });
    let trouble = server.trouble.as_ref().filter(|_| server.address.host().is_some());
    div()
        .flex_col()
        .px(px(8.))
        .pt(px(8.))
        .pb(px(4.))
        .text_size(px(10.))
        .on_mouse_down(MouseButton::Left, again)
        .child(
            div()
                .flex()
                .items_center()
                .text_color(fg.opacity(0.7))
                .font_weight(FontWeight::SEMIBOLD)
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(name))
                .children(address.map(|a| div().flex_shrink_0().font_weight(FontWeight::NORMAL).opacity(0.6).child(a)))
                .children(remove),
        )
        .children(
            trouble.map(|why| div().max_h(px(54.)).overflow_hidden().text_color(colors.basic[3]).child(why.clone())),
        )
}

/// The line that starts a new session, below a computer's sessions.
fn new_session(at: &Address, colors: &Colors, cx: &mut Context<WindowView>) -> Div {
    let at = at.clone();
    let create = cx.listener(move |this, _: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        this.new_session(at.clone(), window, cx);
    });
    line(colors).on_mouse_down(MouseButton::Left, create).child("+ New Session")
}

/// A line that does something, less loud than the sessions.
fn line(colors: &Colors) -> Div {
    div().px(px(8.)).py(px(6.)).text_color(colors.muted)
}
