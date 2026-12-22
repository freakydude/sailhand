#!/bin/sh
# Start script of the kiosk service (installer service and package service alike): turns picture and touch by the
# `rotation` of the settings file at every start, so changing the file and restarting the service is enough.
#
#   sailhand-start.sh rotation <settings-file>                      prints the rotation (0, 90, 180 or 270)
#   sailhand-start.sh prepare <settings-file>                       as root before the start: the touch rule
#   sailhand-start.sh run <settings-file> <program> [arguments...]  starts cage with the rotation around the program
#
# rotation is in degrees clockwise. Not used by the framebuffer fallback: it turns picture and touch itself.

TOUCH_ROTATION_RULE="/etc/udev/rules.d/71-sailhand-touch-rotation.rules"
SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)

# `rotation` of the settings file as Sailhand reads it (crates/core/src/settings/file_format.rs); 0 without the file
# or the option, and for a value that is no angle (Sailhand reports it itself).
saved_rotation() {
  # The key in any case; the value without an inline comment (`180  # 0, 90, 180 or 270`).
  value=$(grep -siE '^rotation[[:space:]]*[:=]' "$1" | head -n 1 \
    | sed -E 's/^[^:=]*[:=][[:space:]]*//; s/[[:space:]]+[#;].*$//; s/[[:space:]]+$//')
  case $value in
    90 | 180 | 270) echo "$value" ;;
    *) echo 0 ;;
  esac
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

# True when cage turns its output by itself (-r, up to 0.1.4 as in Bookworm: cage.c v0.1.4 line 194); later versions
# take the transform from a client such as wlr-randr instead (rotate-output.sh).
cage_rotates_by_itself() {
  /usr/bin/cage -h 2>&1 | grep -q "Rotate the output"
}

# Writes or removes the touch rule for the rotation and lets udev apply it to the touch screens that are there.
prepare() {
  rotation=$(saved_rotation "$1")
  if [ "$rotation" = 0 ]; then
    [ -e "$TOUCH_ROTATION_RULE" ] || return 0
    rm -f "$TOUCH_ROTATION_RULE"
  else
    rule=$(printf '%s, ENV{LIBINPUT_CALIBRATION_MATRIX}="%s"\n' \
      'ACTION=="add|change", KERNEL=="event*", ENV{ID_INPUT_TOUCHSCREEN}=="1"' "$(touch_rotation_matrix "$rotation")")
    if [ "$rule" = "$(cat "$TOUCH_ROTATION_RULE" 2> /dev/null)" ]; then
      return 0
    fi
    printf '%s\n' "$rule" > "$TOUCH_ROTATION_RULE"
    if [ -f /etc/udev/rules.d/99-touch-calibration.rules ]; then
      echo "Note: /etc/udev/rules.d/99-touch-calibration.rules sets the touch matrix too and wins over the rotation;" >&2
      echo "remove it if taps land turned." >&2
    fi
  fi
  udevadm control --reload-rules || true
  udevadm trigger --subsystem-match=input --action=change || true
  udevadm settle --timeout=5 || true
}

# Starts cage around the program; the script is replaced by it.
run() {
  rotation=$(saved_rotation "$1")
  shift
  transform=$(wayland_transform "$rotation")
  # -d: no client-side frame, otherwise winit keeps room for its title bar after leaving fullscreen (black bar).
  if [ "$rotation" = 0 ]; then
    exec /usr/bin/cage -d -s -- "$@"
  elif cage_rotates_by_itself; then
    # Each -r turns by one Wayland step of 90 degrees.
    case $transform in
      90) exec /usr/bin/cage -d -s -r -- "$@" ;;
      180) exec /usr/bin/cage -d -s -r -r -- "$@" ;;
      *) exec /usr/bin/cage -d -s -r -r -r -- "$@" ;;
    esac
  else
    exec /usr/bin/cage -d -s -- /bin/sh "$SCRIPT_DIR/rotate-output.sh" "$transform" "$@"
  fi
}

command=$1
settings=$2
case $command in
  rotation) saved_rotation "$settings" ;;
  prepare) prepare "$settings" ;;
  run)
    [ $# -ge 3 ] || { echo "usage: $0 run <settings-file> <program> [arguments...]" >&2; exit 2; }
    shift 2
    run "$settings" "$@"
    ;;
  *)
    echo "usage: $0 rotation|prepare <settings-file> | run <settings-file> <program> [arguments...]" >&2
    exit 2
    ;;
esac
