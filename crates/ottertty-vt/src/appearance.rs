//! The window's colors, which [`Term::set_appearance`] makes the terminal's defaults.
use crate::Rgb;

/// What the window looks like. A program starts with these colors and can
/// replace them with its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    /// The first sixteen palette entries; the rest stay the library's standard.
    pub palette: [Rgb; 16],
    /// Whether the window is dark, which programs can ask about with mode 2031.
    pub dark: bool,
}
