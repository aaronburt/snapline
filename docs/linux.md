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

## Not there yet

- Window capture and recording, and picking a region on a second monitor (the overlay uses one screen).
- Global hotkeys. Until then, bind a desktop shortcut to `snapline --action capture_screen`; the running instance receives the action.
- SFTP uploads (known-hosts store), OCR, sounds.
- Releases do not attach the `.deb` yet; CI builds it as the `snapline-linux-deb` artifact.

## Data

Settings live in `~/.config/SnapLine`, history and logs in `~/.local/share/SnapLine`.
