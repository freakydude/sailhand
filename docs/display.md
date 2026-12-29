# Display and touch

Turn the picture, dim the backlight, calibrate the touch panel, or use a small SPI display.

## Sizes

The layout is made for 800x480 and works best on 5" or more. In fullscreen other resolutions show the same layout
scaled, e.g. 1024x600 on 7" or 480x272 on 4.3". A desktop window is at least 800x480; a larger one shows more room
instead of scaling. Own layouts for 7" and 4.3" are planned.

## Turning the display

For a display mounted upside down (180) or a panel that is upright by nature (90 or 270), set `rotation` in
`sailhand.conf` (clockwise: 0, 90, 180 or 270) and restart Sailhand:

```bash
sudo systemctl restart sailhand            # zip installer; package: sailhand@$USER
```

The installer can write the value too, and asks for it when run in a terminal: `~/sailhand/install.sh -r 180`.

The service reads the value at every start through `sailhand-start.sh` (zip installer and `.deb`/Arch package alike) and
turns picture and touch together:

- Under `cage` the compositor turns the picture: cage 0.1.4 (Bookworm) with its option `-r`, newer versions through
  `wlr-randr` (a dependency of installer and packages). The touch is turned by a libinput
  matrix in `/etc/udev/rules.d/71-sailhand-touch-rotation.rules`, which the start script writes. Sailhand keeps drawing
  on the GPU.
- In the [framebuffer fallback](#spi-displays-framebuffer-fallback) Sailhand turns both itself.

Updates through Moonraker keep the rotation. The kernel option `video=…,rotate=` and `display_rotate` in `config.txt`
do not help: the first turns only the text console, the second does not work with the KMS driver of current Raspberry
Pi OS.

## Brightness and standby

Displays whose backlight Linux controls (`/sys/class/backlight`: DSI displays such as the Raspberry Pi Touch Display,
SPI displays with a backlight pin, laptops) get a **Display** row in the light panel of the status bar: a brightness
slider (10–100 %) and **Off**. System → Settings → Display sets when the screen turns off by itself, separately for
idle and printing; both are **Never** by default.

The next touch wakes the screen and does nothing else; touches in the next half second are ignored as well. The
printer wakes it too: a print starts, pauses, resumes, ends or fails, a macro shows a prompt, Klipper shuts down, the
connection drops or Klipper answers with an error (`!!`).

The backlight needs the udev rule `70-sailhand-backlight.rules` and the user in the group `video`. The installer sets
up both; with a package add the user yourself:

```bash
sudo usermod -aG video $USER
```

**HDMI and DisplayPort monitors** are controlled over DDC/CI when `ddcutil` is installed and the user is in the group
`i2c` (the installer adds it):

```bash
sudo apt install ddcutil     # or: sudo pacman -S ddcutil
```

The first monitor that answers is used; `device: ddc:i2c-N` chooses another, and the log lists them. **Off** uses the
monitor's power mode, or dims to 0 without one. A monitor that stops answering DDC once off cannot be woken by a touch;
the log says so, and standby is then not offered. DDC takes about a tenth of a second per command.

Displays without DDC/CI and without `/sys/class/backlight`, such as the BTT HDMI5, show neither slider nor standby.

The log names every backlight found, the one used, and why the screen turned off or on.

## SPI displays (framebuffer fallback)

`cage` needs a DRM/KMS device (`/dev/dri/card*`). Small displays with only a framebuffer driver (SPI, fbtft, e.g.
`fb_st7796s`) have none. On such a system the installer sets up the service with `--framebuffer`: Sailhand draws to
`/dev/fbN` with software rendering, and the text console is detached from the framebuffer while it runs. HDMI and DSI
displays use `cage`.

Leave the display driver at `rotate=0` and [turn the display](#turning-the-display) with Sailhand instead, so that
picture and touch turn together.

## Calibrating the touch panel

A resistive touch panel (ADS7846, TSC2007 and similar) that was never calibrated reports taps beside the finger,
often pulled towards the middle of the screen. Buttons then light up but do not react, the narrow ones at the edges
most of all. Calibrate it once:

```bash
sudo bash ~/sailhand/touch-calibrate.sh            # zip installer
sudo bash /usr/share/sailhand/touch-calibrate.sh   # .deb or Arch package
```

The script stops Sailhand and shows five crosshairs; tap their centres (a fingernail is more precise). After you
confirm with `y`, it stores the result as libinput calibration matrix in
`/etc/udev/rules.d/99-touch-calibration.rules`; then Sailhand starts again. It installs tslib's tools (`libts-bin`, on
Arch `tslib`) if they are missing. The option `-f /dev/fb1` chooses another framebuffer than `/dev/fb0`.

The rule belongs to the display and stays when Sailhand is removed. To undo the calibration, delete the file, run the
following and restart Sailhand:

```bash
sudo udevadm control --reload && sudo udevadm trigger
```
