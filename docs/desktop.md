# Linux and Windows desktop

On a desktop Sailhand opens as a window and connects to any Moonraker on the network.

## Install

- **Debian and Ubuntu:** install the [`.deb`](packages.md#debian-and-ubuntu) without the `systemctl` lines, then start
  Sailhand from the application menu or with `sailhand`.
- **Windows:** unpack `sailhand-x86_64-pc-windows-msvc.zip` and run `sailhand.exe`. There is no installer yet.

Both are on the [releases page](https://github.com/freakydude/sailhand/releases). Choose the printer on System →
Printers.

## Fullscreen

System → Settings → Display → Fullscreen fills the screen and keeps the mouse pointer. For a touch screen start it with
`-f`, which hides the pointer (see [Command line](configuration.md#command-line)).

## Update

- **Windows:** Sailhand looks for a newer release once a day; System → Settings → About shows it with a **Download**
  button.
- **Debian and Ubuntu:** install the next `.deb` by hand.
