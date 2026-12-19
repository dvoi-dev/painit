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

`dev.dvoi.painit.metainfo.xml` is the AppStream metadata software centers read.
Install it as `$XDG_DATA_HOME/metainfo/dev.dvoi.painit.metainfo.xml` (or
`/usr/share/metainfo/` for a system package). Its `<id>` must equal the
`StartupWMClass` and `app_id` above, and its `<launchable>` must equal the
installed desktop file name, `painit.desktop`. `scripts/check-repo.sh` checks
all three; run `appstreamcli validate` on it before a release.

## Arch Linux package

`arch/PKGBUILD` builds `painit-git` from the newest commit on `main` and
installs the binary, this desktop entry, the AppStream metadata, the
`assets/icons/painit-*.png` icons under `hicolor`, and the license files. Build
and install it from a copy of the folder:

```sh
cd assets/linux/arch
makepkg -si
```

The [Packaging workflow](../../.github/workflows/packaging.yml) builds and
installs the package in a clean Arch container and validates the installed
desktop entry and metadata whenever these files change. Keep its `depends` in
step with the GUI libraries CI installs for the build.

## Other installers

Every GitHub release carries `painit-X.Y.Z-linux-x86_64.tar.gz` and its
`.sha256` checksum, built by the
[Release workflow](../../.github/workflows/release.yml) when a `vX.Y.Z` tag is
pushed. The archive uses the same layout as the Arch package below a prefix
(`bin/`, `share/applications/`, `share/metainfo/`, `share/icons/hicolor/`,
`share/licenses/painit/`), so it unpacks into `~/.local` or `/usr/local`:

```sh
sha256sum -c painit-X.Y.Z-linux-x86_64.tar.gz.sha256
tar -xzf painit-X.Y.Z-linux-x86_64.tar.gz --strip-components=1 -C ~/.local
```

An installer that puts the binary somewhere other than `PATH` should rewrite
the `Exec=` line with the absolute path, quoting it when the path contains a
space. `scripts/install.sh` does this: it builds a release binary from a checkout
and installs it, the desktop entry, the metadata, the icons, and the licenses
into `~/.local` (`--prefix` for another prefix, `--binary` for a prebuilt
binary, `--uninstall` to remove them):

```sh
./scripts/install.sh
```

After installation, refresh the desktop database and icon cache:

```sh
update-desktop-database ~/.local/share/applications
gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor
```

## AppImage

Each release also carries `painit-X.Y.Z-linux-x86_64.AppImage` and its
`.sha256` checksum. The Release workflow wraps the archive's tree as the
AppDir `usr/` prefix, links `AppRun` to `usr/bin/painit`, and packs it with
pinned `appimagetool` and the static type 2 runtime, so FUSE 2 is not needed.
Like the archive, it uses the system's glibc, fontconfig, freetype,
xkbcommon, Wayland/X11, and Vulkan libraries, which every Linux desktop has:

```sh
sha256sum -c painit-X.Y.Z-linux-x86_64.AppImage.sha256
chmod +x painit-X.Y.Z-linux-x86_64.AppImage
./painit-X.Y.Z-linux-x86_64.AppImage
```
