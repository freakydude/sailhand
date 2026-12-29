# Debian and Arch packages

The [installer](install.md) is the easier way on a printer host: it sets up everything and updates through Moonraker. The
packages suit those who manage the system themselves.

## Debian and Ubuntu

Each release contains `sailhand_<version>_<arch>.deb` for `amd64`, `arm64` and `armhf`. apt installs the dependencies.
Neither Moonraker nor Sailhand updates the package or reports a newer one: install the next file. Use either the
installer or a package, not both: both want `tty1`. Displays that need the
[framebuffer fallback](display.md#spi-displays-framebuffer-fallback) need the installer.

For the brightness of a DDC/CI monitor also install `ddcutil` and add the user to the group `i2c`
(`sudo usermod -aG i2c $USER`). The same applies to the Arch package.

```bash
sudo apt install ./sailhand_<version>_arm64.deb
sudo systemctl disable getty@tty1             # free tty1 for the kiosk
sudo groupadd -f netdev
sudo usermod -aG video,netdev $USER           # brightness, Wi-Fi
sudo systemctl enable --now sailhand@$USER    # fullscreen on tty1 as this user
```

To remove it:

```bash
sudo apt remove sailhand && sudo systemctl enable getty@tty1
```

## Arch Linux

Each release contains `sailhand-<version>-1-<arch>.pkg.tar.zst` for `x86_64`, `aarch64` and `armv7h` (Arch Linux
ARM), built from the same binary as the `.deb` with the same service. There is no repository;
update by installing the next file.

```bash
sudo pacman -U sailhand-<version>-1-x86_64.pkg.tar.zst
sudo systemctl disable getty@tty1
sudo groupadd -f netdev
sudo usermod -aG video,netdev $USER           # brightness, Wi-Fi
sudo systemctl enable --now sailhand@$USER
```

To remove it:

```bash
sudo pacman -R sailhand && sudo systemctl enable getty@tty1
```
