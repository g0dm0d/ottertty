//! What all panes share: the settings file and what the user changed since.
use crate::{menu, rows::Faces};
use gpui::*;
use ottertty_client::{
    Address, Client,
    config::{self, Config, Loaded, Names},
    look::UiFamily,
};
use ottertty_proto::api::{Call, Empty, RestoreSettings};
use ottertty_vt::Appearance;
use std::sync::Arc;

const FONT: &str = if cfg!(target_os = "macos") { "Menlo" } else { "DejaVu Sans Mono" };

pub struct Settings {
    pub config: Config,
    /// The functions in the file, for shortcuts.
    pub loaded: Loaded,
    /// Starts as in the settings and follows Cmd+Plus and Cmd+Minus.
    pub font_size: Pixels,
    /// A theme chosen by hand; None follows the system's appearance.
    pub theme: Option<Appearance>,
    /// A look chosen by hand; None is the one in the file.
    pub look: Option<String>,
    /// A font chosen by hand; None is the one in the file.
    pub font: Option<String>,
    /// Print every key press and what became of it.
    pub keys: bool,
    /// Print how long drawing takes.
    pub stats: bool,
}

impl Global for Settings {}

impl Settings {
    pub fn family(&self) -> SharedString {
        self.font.as_ref().or(self.config.font_family.as_ref()).map_or(FONT.into(), SharedString::from)
    }

    /// The fonts of the terminals.
    pub fn faces(&self) -> Faces {
        // Those from the file belong to the font in the file.
        let own = |name: &Option<String>| name.clone().filter(|_| self.font.is_none()).map(SharedString::from);
        let styles = &self.config.styles;
        Faces {
            regular: self.family(),
            bold: own(&styles.bold),
            italic: own(&styles.italic),
            bold_italic: own(&styles.bold_italic),
            features: FontFeatures(Arc::new(self.config.features.clone())),
            ligatures: self.config.ligatures,
        }
    }
}

/// Reads the file, for the first time or again, and returns what is wrong with it.
/// If its code fails, everything stays as it was.
pub fn load(cx: &mut App) -> Vec<String> {
    let names = menu::names();
    let mut loaded = config::load(Names { commands: &names, is_key: menu::is_key });
    let mut problems = std::mem::take(&mut loaded.problems);
    let first = !cx.has_global::<Settings>();
    if loaded.failed && !first {
        return problems;
    }
    let mut config = loaded.config.clone();
    // An unknown font would silently become one that isn't made for terminals.
    if let Some(family) = config.font_family.take_if(|f| !cx.text_system().all_font_names().contains(f)) {
        problems.push(format!("there is no font \"{family}\""));
    }
    let styles = &mut config.styles;
    for style in [&mut styles.bold, &mut styles.italic, &mut styles.bold_italic] {
        if let Some(family) = style.take_if(|f| !cx.text_system().all_font_names().contains(f)) {
            problems.push(format!("there is no font \"{family}\""));
        }
    }
    if let Some(shell) = config.restore.shell.as_ref().filter(|s| ottertty_server::find_shell(s).is_none()) {
        problems.push(format!("there is no shell \"{shell}\""));
    }
    if let UiFamily::Named(family) = &config.ui.font.family
        && !cx.text_system().all_font_names().contains(family)
    {
        problems.push(format!("there is no font \"{family}\""));
        config.ui.font.family = UiFamily::System;
    }
    menu::install(&loaded.binds, cx);
    if !loaded.failed && (first || config.restore != cx.global::<Settings>().config.restore) {
        let restore = config.restore.clone();
        cx.background_executor()
            .spawn(async move {
                if let Ok(here) = Address::local() {
                    tell(&here, restore);
                }
            })
            .detach();
    }
    let font_size = px(config.font_size);
    if first {
        cx.set_global(Settings {
            config,
            loaded,
            font_size,
            theme: None,
            look: None,
            font: None,
            keys: false,
            stats: false,
        });
    } else {
        let s = cx.global_mut::<Settings>();
        // A size set by hand stays until the file has another one.
        if config.font_size != s.config.font_size {
            s.font_size = font_size;
        }
        // A theme chosen by hand ends when the file changes the themes it would win over.
        if config.dark != s.config.dark || config.light != s.config.light {
            s.theme = None;
        }
        if config.font_family != s.config.font_family {
            s.font = None;
        }
        // The same for the look, or when the one chosen by hand is gone.
        let kept = s.look.take().filter(|l| config.look == s.config.look && loaded.looks.contains_key(l));
        (s.config, s.loaded) = (config, loaded);
        if kept.is_some() {
            wear(kept, cx);
        }
    }
    cx.refresh_windows();
    problems
}

/// The installed fonts in which every character is equally wide.
pub fn terminal_fonts(cx: &App) -> Vec<String> {
    let text = cx.text_system();
    let mut names = text.all_font_names();
    // What stands in for a font that can't be read.
    let other = text.resolve_font(&gpui::font("no such font"));
    names.retain(|name| {
        let id = text.resolve_font(&gpui::font(SharedString::from(name.clone())));
        let width = |c| text.advance(id, px(100.), c).ok().map(|s| s.width).filter(|w| *w > px(0.));
        // Those with a dot are the system's own.
        !name.starts_with('.')
            && id != other
            && width('i').is_some_and(|i| [width('m'), width('W'), width('0')] == [Some(i); 3])
    });
    names
}

/// Changes to another look until the file says something new. None is the one in the file.
pub fn wear(look: Option<String>, cx: &mut App) {
    let s = cx.global_mut::<Settings>();
    if let Some(l) = s.loaded.looks.get(look.as_ref().unwrap_or(&s.config.look)).cloned() {
        (s.config.ui, s.config.window, s.config.motion) = (l.ui, l.window, l.motion);
        s.look = look;
    }
    cx.refresh_windows();
}

/// Starts the server here if needed and tells it the settings, before it makes its first pane.
pub fn prepare(server: &Address) {
    let loaded = config::load(Names { commands: &menu::names(), is_key: menu::is_key });
    // Whoever opens a session next reports a server that doesn't start.
    if !loaded.failed && Client::connect_or_start(server).is_ok() {
        tell(server, loaded.config.restore);
    }
}

/// A server has to know this without a window: it restores things before one is there.
pub fn tell(server: &Address, mut restore: RestoreSettings) {
    if server.host().is_some() {
        // Another computer has its own programs.
        restore.shell = None;
    }
    let told = Client::connect(server).and_then(|mut c| c.call::<Empty>(Call::ServerSetRestore(restore)));
    if let Err(e) = told {
        tracing::warn!("can't tell the server what to restore: {e:#}");
    }
}

/// The theme that fits the system's appearance, or the one chosen by hand.
pub fn appearance(window: &Window, cx: &App) -> Appearance {
    let settings = cx.global::<Settings>();
    if let Some(theme) = &settings.theme {
        return theme.clone();
    }
    match window.appearance() {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => settings.config.dark.clone(),
        WindowAppearance::Light | WindowAppearance::VibrantLight => settings.config.light.clone(),
    }
}
