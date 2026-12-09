# Linux desktop entry

`painit.desktop` is the template a package or a user installs into
`$XDG_DATA_HOME/applications` (usually `~/.local/share/applications`). It claims
folders, Markdown files, and the `painit://` scheme; `Exec=painit %u` passes a
vault path, a note path, or a URI as the single argument the command line
accepts.

Two keys must stay in step with the application:

- `Icon=painit` is the icon-theme name, matching `assets/icons/painit-*.png`.
- `StartupWMClass=dev.dvoi.painit` must equal the GPUI `app_id` in
  `crates/painit-ui/src/lib.rs` (`WindowOptions::app_id`), so the task bar ties
  a running window back to this entry and its icon.

An installer that puts the binary somewhere other than `PATH` should rewrite
the `Exec=` line with the absolute path, quoting it when the path contains a
space. After installation, refresh the desktop database and icon cache:

```sh
update-desktop-database ~/.local/share/applications
gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor
```
