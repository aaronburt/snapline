# SnapLine on Linux (Wayland)

Early build. It targets Wayland through the desktop portals; Ubuntu 24.04 and later with GNOME is the reference.

## Install

Download `snapline_<version>_amd64.deb` from the CI artifacts and run `sudo apt install ./snapline_*.deb`. It installs `/usr/bin/snapline`, a launcher entry and icons, and pulls in `xdg-desktop-portal`, `wl-clipboard` and `ffmpeg`.

The tray icon needs a StatusNotifier host. KDE has one; on GNOME install `gnome-shell-extension-appindicator` (Ubuntu ships it enabled).

## What works

- History, workflows, tools and settings in the main window.
- Capture screen and region capture through the Screenshot portal. The first capture shows the desktop's permission prompt. Region capture shows the screenshot full screen so you can drag the area (Esc or right click cancels).
- Save, copy to clipboard, notifications and uploads (S3, GitHub Gist, custom HTTP).
- Credentials in the desktop keyring (GNOME Keyring or KWallet).
- Start at sign-in through an XDG autostart entry.
- Global hotkeys through the GlobalShortcuts portal (GNOME 48 and newer, KDE Plasma 6). The Hotkeys page sets the preferred keys; the desktop may ask you to confirm them and has the final say. On Ubuntu 24.04 (GNOME 46) the portal does not exist: bind a system keyboard shortcut to `snapline --action capture_region` instead, the running instance receives the action.

## Not there yet

- Window capture and recording, and picking a region on a second monitor (the overlay uses one screen).
- SFTP uploads (known-hosts store), OCR, sounds.
- Releases do not attach the `.deb` yet; CI builds it as the `snapline-linux-deb` artifact.

## Data

Settings live in `~/.config/SnapLine`, history and logs in `~/.local/share/SnapLine`.
