//! The built-in icons, drawn for ottertty as lines in a square of 16.

macro_rules! icons {
    ($($name:literal $lines:literal)*) => {
        /// By name.
        pub const ICONS: &[(&str, &str)] = &[$(($name, concat!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16' viewBox='0 0 16 16' fill='none' ",
            "stroke='black' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'>",
            $lines,
            "</svg>"
        ))),*];
    };
}

icons! {
    "agent" "<rect x='3' y='5.5' width='10' height='7.5' rx='2'/><path d='M8 5.5V3M6 9v1M10 9v1M1 8.5v2M15 8.5v2'/>"
    "bell" "<path d='M4 11V7a4 4 0 0 1 8 0v4l1 1.5H3zM7 14.5h2'/>"
    "branch" "<circle cx='4.5' cy='3.5' r='1.5'/><circle cx='4.5' cy='12.5' r='1.5'/><circle cx='11.5' cy='5' r='1.5'/><path d='M4.5 5v6M11.5 6.5c0 3-7 1.5-7 4'/>"
    "check" "<path d='M3 8.5 6.5 12 13 4.5'/>"
    "clock" "<circle cx='8' cy='8' r='6'/><path d='M8 4.5V8l2.5 1.5'/>"
    "close" "<path d='M4 4l8 8M12 4l-8 8'/>"
    "folder" "<path d='M2 12.5v-9h4l1.5 2H14v7z'/>"
    "heart" "<path d='M8 13.5C3 10 2 8 2 6a3 3 0 0 1 6-1 3 3 0 0 1 6 1c0 2-1 4-6 7.5z'/>"
    "home" "<path d='M2 8l6-5.5L14 8M4 7v6.5h8V7'/>"
    "play" "<path d='M5 3v10l8-5z'/>"
    "plus" "<path d='M8 3v10M3 8h10'/>"
    "reload" "<path d='M13 8a5 5 0 1 1-1.5-3.5L13 6M13 2.5V6H9.5'/>"
    "search" "<circle cx='7' cy='7' r='4.5'/><path d='M10.5 10.5 14 14'/>"
    "server" "<rect x='2' y='3' width='12' height='4' rx='1'/><rect x='2' y='9' width='12' height='4' rx='1'/><path d='M4.5 5h.1M4.5 11h.1'/>"
    "settings" "<path d='M2 4.5h6M12 4.5h2M2 11.5h2M8 11.5h6'/><circle cx='10' cy='4.5' r='2'/><circle cx='6' cy='11.5' r='2'/>"
    "sidebar" "<rect x='2' y='3' width='12' height='10' rx='1.5'/><path d='M6.5 3v10'/>"
    "split" "<rect x='2' y='3' width='12' height='10' rx='1.5'/><path d='M8 3v10'/>"
    "star" "<path d='M8 2l1.8 3.8 4.2.5-3.1 2.9.8 4.1L8 11.3l-3.7 2 .8-4.1L2 6.3l4.2-.5z'/>"
    "stop" "<rect x='4' y='4' width='8' height='8' rx='1'/>"
    "terminal" "<path d='M3 4l4 4-4 4M8.5 12H13'/>"
    "warning" "<path d='M8 2.5 14.5 13.5h-13zM8 6.5v3M8 11.7v.1'/>"
}

pub fn icon(name: &str) -> Option<&'static str> {
    ICONS.iter().find(|(n, _)| *n == name).map(|(_, svg)| *svg)
}
