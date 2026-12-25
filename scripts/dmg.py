# What the disk image looks like when it's opened: settings for dmgbuild, see bundle-macos.sh.
app = defines["app"]  # noqa: F821
files = [app]
symlinks = {"Applications": "/Applications"}
background = "builtin-arrow"
window_rect = ((200, 200), (640, 280))
icon_locations = {"ottertty.app": (140, 120), "Applications": (500, 120)}
icon_size = 128
text_size = 13
format = "UDZO"
