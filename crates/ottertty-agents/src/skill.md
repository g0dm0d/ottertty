---
name: ottertty
description: Use ottertty, the terminal this session may run in, to run tests, builds and servers in visible panes, read their output, control other terminal sessions, and tell the user when you are blocked or done. Use when OTTERTTY_PANE is set, or when the user mentions ottertty, panes, splits or tabs.
---

<!-- Installed by "ottertty skill setup". Remove it with "ottertty skill remove". -->

Run tests, builds, installs and whatever may take over 20 seconds with `ottertty run --wait -- COMMAND`, so that the user can watch. Quick commands stay in your own shell.

For everything else, run `ottertty skill show` and follow the guide it prints. It comes from the installed version, so it always describes the commands that exist.

If `ottertty` is not found, use the path in the variable `OTTERTTY_BIN`. If that is not set either, this session is not running in ottertty.
