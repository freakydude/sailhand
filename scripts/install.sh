#!/bin/bash
# Installs Sailhand from an unpacked release zip as a kiosk service (cage on tty1; on systems without a DRM/KMS
# device the framebuffer fallback without cage) and
# registers it with the Moonraker update manager (type: zip), so Mainsail, Fluidd and Sailhand
# itself can install later releases.
#
# Run inside the unpacked folder: ./install.sh [-m <moonraker-url>] [-d <printer_data>] [-c stable|beta]
#   [-r 0|90|180|270]
# Running it again (also as ~/sailhand/install.sh) brings the setup outside the program folder up to date, which
# Moonraker's updates do not touch; without -m and -d it keeps the values of the existing installation. -r turns
# picture and touch clockwise; without it the script asks in a terminal and otherwise keeps `rotation` of the settings.
# Young software: use it with care and at your own risk (see the README).

set -euo pipefail

NAME="sailhand"
SOURCE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
INSTALL_DIR="$HOME/$NAME"
SERVICE_FILE="/etc/systemd/system/$NAME.service"
POLKIT_RULE="50-sailhand.rules"
UDEV_RULE="70-sailhand-backlight.rules"
TOUCH_ROTATION_RULE="/etc/udev/rules.d/71-sailhand-touch-rotation.rules"
SETUP_MARKER="/etc/$NAME/setup-version"
MOONRAKER=""
DATA_DIR=""
CHANNEL="stable"
ROTATION=""
# glibc of the build container (.github/workflows/build.yml); systems that also have cage and seatd.
MIN_GLIBC="2.35"
SUPPORTED_SYSTEMS="Debian 12 or 13, Raspberry Pi OS Bookworm or newer, Ubuntu or Armbian 22.04 or newer"

while getopts "m:d:c:r:" option; do
  case $option in
    m) MOONRAKER=$OPTARG ;;
    d) DATA_DIR=$OPTARG ;;
    c) CHANNEL=$OPTARG ;;
    r) ROTATION=$OPTARG ;;
    *) echo "usage: $0 [-m moonraker-url] [-d printer_data] [-c stable|beta] [-r 0|90|180|270]"; exit 2 ;;
  esac
done
case $CHANNEL in
  stable | beta) ;;
  *) echo "channel must be stable or beta"; exit 2 ;;
esac
case $ROTATION in
  "" | 0 | 90 | 180 | 270) ;;
  *) echo "rotation must be 0, 90, 180 or 270"; exit 2 ;;
esac

# The value of an option in the existing service, e.g. `previous_option moonraker`; empty without one.
previous_option() {
  if [ -f "$SERVICE_FILE" ]; then
    grep -o -- "--$1 [^ ]*" "$SERVICE_FILE" | head -n 1 | cut -d ' ' -f 2 || true
  fi
}
if [ -z "$MOONRAKER" ]; then
  MOONRAKER=$(previous_option moonraker)
fi
if [ -z "$DATA_DIR" ]; then
  previous_settings=$(previous_option settings)
  if [ -n "$previous_settings" ]; then
    DATA_DIR=$(dirname "$(dirname "$previous_settings")")
  fi
fi
MOONRAKER=${MOONRAKER:-http://127.0.0.1:7125}
DATA_DIR=${DATA_DIR:-$HOME/printer_data}
# Settings live next to the Klipper configs, so they can be edited in Mainsail or Fluidd and backups of printer_data
# include them. The program creates the file with the defaults at its first start.
SETTINGS_FILE="$DATA_DIR/config/sailhand.conf"
# cage needs a DRM/KMS device. Without one (only a framebuffer driver such as fbtft) the fallback draws straight to
# the framebuffer.
FRAMEBUFFER_ONLY=""
if ! compgen -G "/dev/dri/card*" > /dev/null && compgen -G "/dev/fb[0-9]*" > /dev/null; then
  FRAMEBUFFER_ONLY="yes"
fi

report() { echo -e "\n###### $1"; }

ROTATION_OPTION='^rotation[[:space:]]*[:=]'
# `rotation` of the settings file; 0 without the file or the option.
saved_rotation() {
  grep -sE "$ROTATION_OPTION" "$SETTINGS_FILE" | head -n 1 | grep -oE '[0-9]+' || echo 0
}
# Sets `rotation` in the settings file and leaves the rest of it as it is. A new [sailhand] section goes to the top:
# below the SAVE_CONFIG block at the end every line must start with `#*#`.
save_rotation() {
  if grep -qsE "$ROTATION_OPTION" "$SETTINGS_FILE"; then
    sed -i -E "s/$ROTATION_OPTION.*/rotation: $ROTATION/" "$SETTINGS_FILE"
  elif [ "$ROTATION" = 0 ]; then
    return 0
  elif grep -qs '^\[sailhand\]' "$SETTINGS_FILE"; then
    sed -i "/^\[sailhand\]/a rotation: $ROTATION" "$SETTINGS_FILE"
  elif [ -s "$SETTINGS_FILE" ]; then
    sed -i "1i [sailhand]\nrotation: $ROTATION\n" "$SETTINGS_FILE"
  else
    mkdir -p "$(dirname "$SETTINGS_FILE")"
    printf '[sailhand]\nrotation: %s\n' "$ROTATION" > "$SETTINGS_FILE"
  fi
}
# The Wayland output transform for a clockwise rotation. Wayland counts counter-clockwise: wlroots turns the touch of
# an output with transform 90 to (1 - y, x) (types/wlr_cursor.c, apply_output_transform), which is clockwise 270 in
# the framebuffer fallback (crates/app/src/framebuffer/rotation.rs).
wayland_transform() {
  echo $(((360 - $1) % 360))
}
# libinput's calibration matrix that turns the touch with the picture. wlroots turns only touch devices mapped to an
# output, and cage maps them only by udev's WL_OUTPUT, which wlroots 0.16 and later ignore (cage issue 243).
touch_rotation_matrix() {
  case $1 in
    90) echo "0 1 0 -1 0 1" ;;
    180) echo "-1 0 1 0 -1 1" ;;
    270) echo "0 -1 1 1 0 0" ;;
  esac
}
# True when cage turns its output by itself (-r, up to 0.1.4 as in Bookworm); later versions take the transform from
# a client such as wlr-randr instead.
cage_rotates_by_itself() {
  grep -q "Rotate the output" <<< "$(/usr/bin/cage -h 2>&1 || true)"
}

# The architecture of an ELF file as dpkg names it, read from e_machine (bytes 18-19, little endian).
elf_architecture() {
  case $(od -An -tx1 -j18 -N2 "$1" | tr -d ' \n') in
    3e00) echo amd64 ;;
    b700) echo arm64 ;;
    2800) echo armhf ;;
    *) echo unknown ;;
  esac
}

# The architecture of the installed packages: a 32-bit Raspberry Pi OS often runs on a 64-bit kernel.
system_architecture() {
  local architecture
  architecture=$(dpkg --print-architecture 2> /dev/null || uname -m)
  case $architecture in
    x86_64) echo amd64 ;;
    aarch64) echo arm64 ;;
    armv7l) echo armhf ;;
    *) echo "$architecture" ;;
  esac
}

if [ "$EUID" -eq 0 ]; then
  echo "Run as normal user; sudo is used where needed."
  exit 1
fi
# Sailhand was called FreakyMate and does not take over from it (both want tty1, both have an update entry), so stop
# before changing anything. Pressing Update on FreakyMate after the rename empties ~/freakymate, uninstall.sh included
# (Moonraker removes the folder and then fails on the wrong asset), so the manual steps in the docs are the fallback.
OLD_NAME="freakymate"
MIGRATION_DOCS="https://github.com/freakydude/sailhand/blob/main/docs/install.md#coming-from-freakymate"
# Prints what is left of FreakyMate, one item per line; nothing when it is gone. An empty ~/freakymate is harmless.
freakymate_leftovers() {
  local item
  if freakymate_package > /dev/null; then
    echo "package $OLD_NAME"
  fi
  for item in "/etc/systemd/system/$OLD_NAME.service" /etc/systemd/system/multi-user.target.wants/"$OLD_NAME"@*.service \
    "/etc/polkit-1/rules.d/50-$OLD_NAME.rules" "/etc/udev/rules.d/70-$OLD_NAME-backlight.rules" "/etc/$OLD_NAME"; do
    [ -e "$item" ] && echo "$item"
  done
  if [ -n "$(find "$HOME/$OLD_NAME" -mindepth 1 -print -quit 2> /dev/null)" ]; then
    echo "$HOME/$OLD_NAME"
  fi
  if grep -qs "^\[update_manager $OLD_NAME\]" "$DATA_DIR/config/moonraker.conf"; then
    echo "[update_manager $OLD_NAME] in $DATA_DIR/config/moonraker.conf"
  fi
  if grep -qsx "$OLD_NAME" "$DATA_DIR/moonraker.asvc"; then
    echo "'$OLD_NAME' in $DATA_DIR/moonraker.asvc"
  fi
  return 0
}
# Prints the command that removes the FreakyMate package; fails when no package is installed.
freakymate_package() {
  if dpkg-query -W -f '${Status}' "$OLD_NAME" 2> /dev/null | grep -q "ok installed"; then
    echo "sudo apt remove $OLD_NAME"
  elif pacman -Q "$OLD_NAME" > /dev/null 2>&1; then
    echo "sudo pacman -R $OLD_NAME"
  else
    return 1
  fi
}
# Prints how to remove FreakyMate here: its package, its own uninstaller, or the manual steps.
freakymate_removal() {
  local package
  if package=$(freakymate_package); then
    echo "  $package"
  elif [ -x "$HOME/$OLD_NAME/uninstall.sh" ]; then
    echo "  ~/$OLD_NAME/uninstall.sh"
  else
    echo "  by hand (its uninstall.sh is gone), with the steps from the page below"
  fi
}
leftovers=$(freakymate_leftovers)
if [ -n "$leftovers" ]; then
  echo "FreakyMate (the former name of Sailhand) is still installed here:"
  sed 's/^/  /' <<< "$leftovers"
  echo "Remove it first, then run this script again:"
  freakymate_removal
  echo "Its settings stay in $DATA_DIR/config/. Steps and how to keep the settings: $MIGRATION_DOCS"
  exit 1
fi
for file in "$NAME" release_info.json system-dependencies.json; do
  if [ ! -f "$SOURCE_DIR/$file" ]; then
    echo "'$file' missing; run this script inside the unpacked release zip for your architecture."
    exit 1
  fi
done

if [ -z "$ROTATION" ]; then
  ROTATION=$(saved_rotation)
  if [ -t 0 ]; then
    read -r -p "Turn the display clockwise by 0, 90, 180 or 270 degrees [$ROTATION]: " answer
    ROTATION=${answer:-$ROTATION}
  fi
  case $ROTATION in
    0 | 90 | 180 | 270) ;;
    *) echo "rotation must be 0, 90, 180 or 270"; exit 2 ;;
  esac
fi

report "Checking the system"
echo "Moonraker: $MOONRAKER, printer_data: $DATA_DIR, rotation: $ROTATION degrees clockwise"
glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}')
if [ -n "$glibc" ] && ! printf '%s\n%s\n' "$MIN_GLIBC" "$glibc" | sort -V -C; then
  echo "This system has glibc $glibc; Sailhand needs $MIN_GLIBC or newer: $SUPPORTED_SYSTEMS."
  exit 1
fi
program_architecture=$(elf_architecture "$SOURCE_DIR/$NAME")
if [ "$program_architecture" != "$(system_architecture)" ]; then
  echo "The program in this folder is built for $program_architecture, this system is $(system_architecture);"
  echo "download the zip for its architecture."
  exit 1
fi
# A package (.deb, Arch) brings its own kiosk service sailhand@<user>; it and this one both want tty1.
for packaged in /etc/systemd/system/multi-user.target.wants/sailhand@*.service; do
  [ -e "$packaged" ] || continue
  echo "Note: the kiosk of the Sailhand package is enabled too ($(basename "$packaged")); both want tty1."
  echo "Keep one of them, e.g.: sudo systemctl disable --now $(basename "$packaged")"
done

report "Installing system packages"
mapfile -t packages < <(python3 -c 'import json, sys; print("\n".join(json.load(open(sys.argv[1]))["debian"]))' \
  "$SOURCE_DIR/system-dependencies.json")
sudo apt-get update
missing=()
for package in "${packages[@]}"; do
  apt-cache show "$package" > /dev/null 2>&1 || missing+=("$package")
done
if [ ${#missing[@]} -gt 0 ]; then
  echo "Not available from the package sources: ${missing[*]}."
  echo "On Ubuntu and Ubuntu-based Armbian enable 'universe' (sudo add-apt-repository universe); otherwise Sailhand"
  echo "needs $SUPPORTED_SYSTEMS."
  exit 1
fi
sudo apt-get install -y "${packages[@]}"
if [ -z "$FRAMEBUFFER_ONLY" ] && [ "$ROTATION" != 0 ] && ! cage_rotates_by_itself; then
  sudo apt-get install -y wlr-randr
fi
# The libraries come with the packages above, so the program can only start now.
if ! start_error=$("$SOURCE_DIR/$NAME" --version 2>&1 > /dev/null); then
  echo "The program does not start: $start_error"
  missing_libraries=$(ldd "$SOURCE_DIR/$NAME" 2> /dev/null | awk '/not found/ {print $1}' | paste -sd ' ' || true)
  if [ -n "$missing_libraries" ]; then
    echo "Missing libraries: $missing_libraries."
    echo "Sailhand's package list ($SOURCE_DIR/system-dependencies.json) lacks them; please report this at"
    echo "https://github.com/freakydude/sailhand/issues"
  fi
  exit 1
fi
sudo usermod -aG video,input,render "$USER" || true
# Monitors on DDC/CI (brightness through ddcutil, if installed) need access to /dev/i2c-*.
if getent group i2c > /dev/null; then
  sudo usermod -aG i2c "$USER" || true
fi

report "Allowing network management (NetworkManager via polkit, group netdev)"
if [ -f "$SOURCE_DIR/$POLKIT_RULE" ] && [ -d /etc/polkit-1/rules.d ]; then
  sudo install -m 0644 "$SOURCE_DIR/$POLKIT_RULE" "/etc/polkit-1/rules.d/$POLKIT_RULE"
  sudo groupadd -f netdev
  sudo usermod -aG netdev "$USER" || true
else
  echo "polkit rules directory not found; Wi-Fi settings in Sailhand will be read-only."
fi

report "Allowing brightness and screen standby (backlight via udev, group video)"
if [ -f "$SOURCE_DIR/$UDEV_RULE" ] && [ -d /etc/udev/rules.d ]; then
  sudo install -m 0644 "$SOURCE_DIR/$UDEV_RULE" "/etc/udev/rules.d/$UDEV_RULE"
  sudo udevadm control --reload-rules || true
  # Applies the rule to the backlight that is already there, without a reboot.
  sudo udevadm trigger --subsystem-match=backlight --action=add || true
else
  echo "udev rules directory not found; Sailhand will not offer brightness and standby."
fi

report "Turning the display by $ROTATION degrees clockwise"
save_rotation
# The framebuffer fallback turns picture and touch itself; under cage the compositor turns the picture (service below)
# and libinput the touch.
if [ -z "$FRAMEBUFFER_ONLY" ] && [ "$ROTATION" != 0 ]; then
  touchscreen='ACTION=="add|change", KERNEL=="event*", ENV{ID_INPUT_TOUCHSCREEN}=="1"'
  printf '%s, ENV{LIBINPUT_CALIBRATION_MATRIX}="%s"\n' "$touchscreen" "$(touch_rotation_matrix "$ROTATION")" |
    sudo tee "$TOUCH_ROTATION_RULE" > /dev/null
  if [ -f /etc/udev/rules.d/99-touch-calibration.rules ]; then
    echo "Note: /etc/udev/rules.d/99-touch-calibration.rules sets the touch matrix too and wins over the rotation;"
    echo "remove it if taps land turned."
  fi
else
  sudo rm -f "$TOUCH_ROTATION_RULE"
fi
sudo udevadm control --reload-rules || true
sudo udevadm trigger --subsystem-match=input --action=change || true

report "Installing to $INSTALL_DIR"
if [ "$SOURCE_DIR" != "$INSTALL_DIR" ]; then
  mkdir -p "$INSTALL_DIR"
  # A running Sailhand cannot be overwritten ("Text file busy"); replacing the file leaves the old one to the running
  # process until the restart below.
  cp -a --remove-destination "$SOURCE_DIR"/. "$INSTALL_DIR"/
fi
chmod 0755 "$INSTALL_DIR/$NAME" "$INSTALL_DIR/install.sh" "$INSTALL_DIR/uninstall.sh"

report "Creating $SERVICE_FILE"
USER_ID=$(id -u)
ARGUMENTS="--moonraker $MOONRAKER --settings $SETTINGS_FILE --logfile $DATA_DIR/logs/sailhand.log"
PROGRAM="$INSTALL_DIR/$NAME --fullscreen $ARGUMENTS"
transform=$(wayland_transform "$ROTATION")
# -d: no client-side frame, otherwise winit keeps room for its title bar after leaving fullscreen (black bar).
if [ "$ROTATION" = 0 ]; then
  START="/usr/bin/cage -d -s -- $PROGRAM"
elif cage_rotates_by_itself; then
  # Each -r turns by one Wayland step of 90 degrees.
  START="/usr/bin/cage -d -s $(printf -- '-r %.0s' $(seq $((transform / 90))))-- $PROGRAM"
else
  # Through sh: the script lies in the program folder, which Moonraker's updates replace.
  START="/usr/bin/cage -d -s -- /bin/sh $INSTALL_DIR/rotate-output.sh $transform $PROGRAM"
fi
CONSOLE_LINES=""
FRAMEBUFFER_HINT=""
# The text console would draw into the framebuffer as well, so it is detached from the framebuffer while the
# service runs (as root: `+`); systemd turns `$$` into `$`.
if [ -n "$FRAMEBUFFER_ONLY" ]; then
  echo "No DRM/KMS device, only a framebuffer: using the framebuffer fallback without cage."
  FRAMEBUFFER_HINT="Taps land off target (common on resistive SPI displays)? Calibrate: sudo bash $INSTALL_DIR/touch-calibrate.sh"
  START="$INSTALL_DIR/$NAME --framebuffer $ARGUMENTS"
  console_loop='for c in /sys/class/vtconsole/vtcon*; do grep -q "frame buffer" "$$c/name" && echo BIND > "$$c/bind"; done; true'
  CONSOLE_LINES="ExecStartPre=+/bin/sh -c '${console_loop/BIND/0}'
ExecStopPost=+/bin/sh -c '${console_loop/BIND/1}'"
fi
sudo tee "$SERVICE_FILE" > /dev/null << EOF
[Unit]
Description=Sailhand touch UI for Klipper
After=systemd-user-sessions.service network-online.target moonraker.service
Wants=network-online.target
Conflicts=getty@tty1.service

[Service]
Type=simple
User=$USER
PAMName=login
TTYPath=/dev/tty1
StandardInput=tty
Environment=XDG_RUNTIME_DIR=/run/user/$USER_ID
$CONSOLE_LINES
ExecStart=$START
Restart=always
RestartSec=5

[Install]
# Klipper hosts run multi-user.target without a desktop; graphical.target is never reached there.
WantedBy=multi-user.target
EOF
# The program compares it with the setup it needs and asks for this script again when it is older.
sudo mkdir -p "$(dirname "$SETUP_MARKER")"
"$INSTALL_DIR/$NAME" --setup-version | sudo tee "$SETUP_MARKER" > /dev/null
sudo systemctl daemon-reload
sudo systemctl disable getty@tty1.service || true
sudo systemctl enable "$NAME.service"
# Restart, not only start: when run again, the running instance still has the old arguments and the old marker.
sudo systemctl restart "$NAME.service"

report "Registering with the Moonraker update manager"
MOONRAKER_CONF="$DATA_DIR/config/moonraker.conf"
ALLOWED_SERVICES="$DATA_DIR/moonraker.asvc"
if [ ! -f "$MOONRAKER_CONF" ]; then
  echo "$MOONRAKER_CONF not found; add the [update_manager $NAME] section manually (see docs/install.md)."
else
  if [ -f "$ALLOWED_SERVICES" ]; then
    if ! grep -qx "$NAME" "$ALLOWED_SERVICES"; then
      # Without a trailing newline the name would be glued onto the last service.
      if [ -s "$ALLOWED_SERVICES" ] && [ -n "$(tail -c 1 "$ALLOWED_SERVICES")" ]; then
        echo >> "$ALLOWED_SERVICES"
      fi
      echo "$NAME" >> "$ALLOWED_SERVICES"
    fi
  else
    echo "WARNING: $ALLOWED_SERVICES not found. Moonraker may refuse to restart $NAME after an update;"
    echo "         add the line '$NAME' to that file yourself and restart Moonraker."
  fi
  if ! grep -q "^\[update_manager $NAME\]" "$MOONRAKER_CONF"; then
    cat >> "$MOONRAKER_CONF" << EOF

[update_manager $NAME]
type: zip
channel: $CHANNEL
repo: freakydude/sailhand
path: $INSTALL_DIR
managed_services: $NAME
system_dependencies: system-dependencies.json
EOF
  fi
  sudo systemctl restart moonraker || echo "Restart Moonraker yourself to activate the update entry."
fi

echo "Done. Log: $DATA_DIR/logs/sailhand.log (Mainsail: Machine, logs) or journalctl -u $NAME -f"
if [ -n "$FRAMEBUFFER_HINT" ]; then
  echo "$FRAMEBUFFER_HINT"
fi
