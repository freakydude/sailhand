#!/usr/bin/env bash
# Renders the pages of the Slint UI headless as PNG against a freshly started fake Moonraker.
# Usage (repo root): scripts/ui-snapshot.sh [-o <folder>] [-p voron] [-s 800x480] [-F] [-S pages,network] [-P 7126]
#                    [-X "--round-bed --no-history"]
# -X: further options for the fake, space separated (see fake-moonraker --help). With --long-names the scenes' checks
#     of known texts fail; every scene still runs (--keep-going) and the failures are listed.
# -P: port of its own fake; 7126 by default, so a fake on Moonraker's 7125 (the debug setup) is left alone.
# -F: no fit; the window of the given size without scaling the layout to 800x480 (as a desktop window; at least
#     800x480). Without -F the layout is fitted to the size like the app does in fullscreen.
# Without -S the scenes run in groups side by side, each against a fake of its own (ports from -P upwards); the
# pictures are numbered as if they had run one after another. A run mostly waits for the simulated printer.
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
        *) sed -n '2,13p' "$0"; exit 2 ;;
    esac
done

case $profile in
    basic | voron | happy-hare | ercf | happy-hare-encoder | happy-hare-co | happy-hare-to | toolchanger | toolchanger-required | happy-hare-units | toolchanger-mmu | toolchanger-mixed | afc | afc-toolchanger | bltouch | load-cell) ;;
    *) echo "profile must be basic, voron, happy-hare, ercf, happy-hare-encoder, happy-hare-co, happy-hare-to, toolchanger, toolchanger-required, happy-hare-units, toolchanger-mmu, toolchanger-mixed, afc, afc-toolchanger, bltouch or load-cell" >&2; exit 2 ;;
esac

cd "$root"
cargo build -q -p fake-moonraker -p ui-snapshot

# Neighbouring scenes in their fixed order (`Scene::DEFAULT`), split so that the groups take about equally long.
# `z-height` stays with `calibrate`: it shows "Apply to tap" only when a tap has been calibrated on the same fake.
groups=(pages spools,toolchanger,lanes,network,taps,typing macros,calibrate,setup,setup-steps,z-height printing,shutdown)
if [[ -n $scenes ]]; then
    groups=("$scenes")
fi

# Stale instances from an earlier run on these ports would hold them; instances on other ports are left alone.
for index in "${!groups[@]}"; do
    pkill -f "fake-moonraker --port $((port + index))( |$)" 2>/dev/null || true
    pkill -f "ui-snapshot --moonraker http://127.0.0.1:$((port + index))( |$)" 2>/dev/null || true
done
rm -rf "$out_dir"
mkdir -p "$out_dir"
work_dir=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$work_dir"' EXIT

# Runs one group against its own fake; its pictures go to $work_dir/<index>. Runs in a subshell of its own.
run_group() {
    local index=$1 group=$2
    local group_port=$((port + index)) fake_log=$work_dir/$index.fake.log
    local fake_arguments=(--port "$group_port" --time-scale 20 --profile "$profile" "${extra_fake_arguments[@]}")
    if [[ ,$group, == *,login,* ]]; then
        fake_arguments+=(--auth test:secret)
    fi
    "${CARGO_TARGET_DIR:-target}"/debug/fake-moonraker "${fake_arguments[@]}" > "$fake_log" 2>&1 &
    fake=$!
    trap 'kill "$fake" 2>/dev/null || true' EXIT
    for _ in $(seq 50); do
        if (echo > "/dev/tcp/127.0.0.1/$group_port") 2> /dev/null; then
            break
        fi
        sleep 0.1
    done
    local arguments=(--moonraker "http://127.0.0.1:$group_port" --out "$work_dir/$index" --size "$size"
        ${fit_flag[@]+"${fit_flag[@]}"} --scenes "$group")
    if [[ " ${extra_fake_arguments[*]} " == *" --long-names "* ]]; then
        arguments+=(--keep-going)
    fi
    # The fake's output is shown only when something fails: a fake that dies or refuses explains the failed scenes.
    if ! kill -0 "$fake" 2>/dev/null || ! "${CARGO_TARGET_DIR:-target}"/debug/ui-snapshot "${arguments[@]}"; then
        echo "--- scenes $group failed; fake-moonraker, last lines:"
        tail -n 30 "$fake_log"
        return 1
    fi
}

pids=()
for index in "${!groups[@]}"; do
    (run_group "$index" "${groups[$index]}") > "$work_dir/$index.log" 2>&1 &
    pids+=($!)
done

# Collects the pictures in the order of the groups; every group starts with the same picture of the connection.
number=0
failed=0
for index in "${!groups[@]}"; do
    wait "${pids[$index]}" || failed=1
    for picture in "$work_dir/$index"/*.png; do
        [[ -e $picture ]] || continue
        name=$(basename "$picture")
        name=${name#*-}
        if ((index > 0)) && [[ $name == connecting.png ]]; then
            continue
        fi
        number=$((number + 1))
        target=$(printf '%s/%02d-%s' "$out_dir" "$number" "$name")
        mv "$picture" "$target"
        echo "$target"
    done
    # Everything but the paths of the pictures: errors and, on a failure, the end of the fake's log.
    grep -v "^$work_dir/.*\.png$" "$work_dir/$index.log" >&2 || true
done
exit "$failed"
