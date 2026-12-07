#!/usr/bin/env bash
# Renders the pages of the Slint UI headless as PNG against a freshly started fake Moonraker.
# Usage (repo root): scripts/ui-snapshot.sh [-o <folder>] [-p voron] [-s 800x480] [-F] [-S pages,network] [-P 7126]
#                    [-X "--round-bed --no-history"]
# -X: further options for the fake, space separated (see fake-moonraker --help). With --long-names the scenes' checks
#     of known texts fail; every scene still runs (--keep-going) and the failures are listed.
# -P: port of its own fake; 7126 by default, so a fake on Moonraker's 7125 (the debug setup) is left alone.
# -F: no fit; the window of the given size without scaling the layout to 800x480 (as a desktop window; at least
#     800x480). Without -F the layout is fitted to the size like the app does in fullscreen.
# Without -S all scenes except the slow 'idle' and 'login' run; with 'login' the fake wants a login (user test,
# password secret) and the other chosen scenes run logged in. Exit code 0 on success; the PNG paths are printed.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
out_dir="${TMPDIR:-/tmp}/sailhand-ui-snapshots"
profile=voron
size=800x480
scenes=
port=7126
fit_flag=()
extra_fake_arguments=()

while getopts "o:p:s:S:P:X:Fh" option; do
    case $option in
        o) out_dir=$OPTARG ;;
        p) profile=$OPTARG ;;
        s) size=$OPTARG ;;
        S) scenes=$OPTARG ;;
        P) port=$OPTARG ;;
        F) fit_flag=(--no-fit) ;;
        X) read -r -a extra_fake_arguments <<< "$OPTARG" ;;
        *) sed -n '2,11p' "$0"; exit 2 ;;
    esac
done

case $profile in
    basic | voron | happy-hare | ercf | happy-hare-encoder | happy-hare-co | happy-hare-to | toolchanger | toolchanger-required | happy-hare-units | toolchanger-mmu | toolchanger-mixed | afc | afc-toolchanger | bltouch | load-cell) ;;
    *) echo "profile must be basic, voron, happy-hare, ercf, happy-hare-encoder, happy-hare-co, happy-hare-to, toolchanger, toolchanger-required, happy-hare-units, toolchanger-mmu, toolchanger-mixed, afc, afc-toolchanger, bltouch or load-cell" >&2; exit 2 ;;
esac

cd "$root"
cargo build -q -p fake-moonraker -p ui-snapshot

# Stale instances from an earlier run on this port would hold it; instances on other ports are left alone.
pkill -f "fake-moonraker --port $port( |$)" 2>/dev/null || true
pkill -f "ui-snapshot --moonraker http://127.0.0.1:$port( |$)" 2>/dev/null || true
rm -rf "$out_dir"

fake_arguments=(--port "$port" --time-scale 20 --profile "$profile" "${extra_fake_arguments[@]}")
if [[ ,$scenes, == *,login,* ]]; then
    fake_arguments+=(--auth test:secret)
fi
# Its output is shown only when something fails: a fake that dies or refuses explains the failed scenes.
fake_log=$(mktemp)
"${CARGO_TARGET_DIR:-target}"/debug/fake-moonraker "${fake_arguments[@]}" > "$fake_log" 2>&1 &
fake=$!
trap 'kill "$fake" 2>/dev/null || true; rm -f "$fake_log"' EXIT
show_fake_log() {
    echo "--- fake-moonraker, last lines:" >&2
    tail -n 30 "$fake_log" >&2
}

for _ in $(seq 50); do
    if (echo > "/dev/tcp/127.0.0.1/$port") 2> /dev/null; then
        break
    fi
    sleep 0.1
done
if ! kill -0 "$fake" 2>/dev/null; then
    echo "fake-moonraker did not start" >&2
    show_fake_log
    exit 1
fi

arguments=(--moonraker "http://127.0.0.1:$port" --out "$out_dir" --size "$size" ${fit_flag[@]+"${fit_flag[@]}"})
if [[ -n $scenes ]]; then
    arguments+=(--scenes "$scenes")
fi
if [[ " ${extra_fake_arguments[*]} " == *" --long-names "* ]]; then
    arguments+=(--keep-going)
fi
if ! "${CARGO_TARGET_DIR:-target}"/debug/ui-snapshot "${arguments[@]}"; then
    show_fake_log
    exit 1
fi
