#!/bin/sh
# Turns every output of the running Wayland compositor and then runs the given program in its place. The kiosk
# service starts it inside cage 0.2 and later, which take the output transform from a client (wlr-output-management)
# instead of an option of their own.
#
#   rotate-output.sh <transform> <program> [arguments...]
#
# transform as wlr-randr takes it: normal, 90, 180 or 270 (Wayland counts counter-clockwise).

transform=$1
shift
# wlr-randr starts each output with its name at the start of a line; its modes and properties are indented.
for output in $(wlr-randr | grep -o '^[^ ]*'); do
  wlr-randr --output "$output" --transform "$transform" || echo "cannot turn output $output" >&2
done
exec "$@"
