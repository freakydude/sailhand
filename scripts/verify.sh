#!/usr/bin/env bash
# Runs all checks of a work package in one go: formatting, Clippy, tests, app build, UI previews, Clippy for
# Android (where an SDK is installed) and the skill check. Every step runs even when an earlier one fails; the exit code is 1 if any step failed.
# Takes about 70 s after a .slint change and 25 s after a change in the core (dev machine, 32 threads). All cargo steps
# share one feature set, so the large generated UI code is compiled once for check and once for the build; keep it so
# (see the tokio entry in Cargo.toml and the clippy steps below).
# Linux only. Usage (repo root): scripts/verify.sh [--snapshot[=<scenes>]]
#   --snapshot           also renders all UI snapshot scenes against a fake Moonraker (about 1 minute more); once
#                        before a commit
#   --snapshot=pages,..  only these scenes, for the part of the UI that changed (names: scripts/ui-snapshot.sh -h)
set -uo pipefail

cd "$(dirname "$0")/.." || exit 1
log_dir=$(mktemp -d "${TMPDIR:-/tmp}/sailhand-verify.XXXXXX")
with_snapshot=false
snapshot_arguments=()
case "${1:-}" in
    --snapshot) with_snapshot=true ;;
    --snapshot=*) with_snapshot=true; snapshot_arguments=(-S "${1#--snapshot=}") ;;
esac
failed=()

run_step() {
    local name=$1
    shift
    local log="$log_dir/${name// /_}.log"
    local start=$SECONDS
    if "$@" > "$log" 2>&1; then
        echo "OK    $name ($((SECONDS - start)) s)"
    else
        echo "FAIL  $name after $((SECONDS - start)) s (last lines in $log)"
        tail -n 15 "$log" | sed 's/^/        /'
        failed+=("$name")
        return 1
    fi
}

# Steps that do not wait for the cargo lock of target/ run next to the cargo steps; their result lines follow at the
# end, in the order they were started.
background_names=()
background_pids=()
run_step_in_background() {
    local name=$1
    run_step "$@" > "$log_dir/${name// /_}.result" 2>&1 &
    background_names+=("$name")
    background_pids+=($!)
}
finish_background_steps() {
    local i
    for i in "${!background_pids[@]}"; do
        wait "${background_pids[$i]}" || failed+=("${background_names[$i]}")
        cat "$log_dir/${background_names[$i]// /_}.result"
    done
}

# Clippy for Android as in CI: code behind `cfg(target_os = "android")` is not compiled on the desktop (#239 broke
# only there). Needs cargo-ndk, the Rust target and an SDK with the NDK of android/app/build.gradle.kts. A target
# directory of its own, so it does not wait for the cargo lock of target/ and runs next to the desktop steps.
android_clippy() {
    local sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
    local ndk_version jar
    ndk_version=$(sed -n 's/^ *ndkVersion = "\(.*\)"/\1/p' android/app/build.gradle.kts)
    # Slint's build script finds no platform by itself, so the newest android.jar is passed explicitly.
    jar=$(find "$sdk/platforms" -maxdepth 2 -name android.jar 2>/dev/null | sort -V | tail -n 1)
    ANDROID_NDK_HOME=$sdk/ndk/$ndk_version ANDROID_JAR=$jar \
        cargo ndk -t arm64-v8a clippy --target-dir target/android -p sailhand-android -- -D warnings
}
android_sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
if cargo ndk --version > /dev/null 2>&1 && [ -d "$android_sdk/ndk" ] \
    && rustup target list --installed 2>/dev/null | grep -qx aarch64-linux-android; then
    run_step_in_background "cargo clippy android" android_clippy
else
    echo "SKIP  cargo clippy android (needs cargo-ndk, rustup target aarch64-linux-android and ANDROID_HOME)"
fi
run_step_in_background "ui previews" scripts/ui-preview.sh

run_step "cargo fmt --check" cargo fmt --all -- --check
# Without sailhand-ui as a package of its own: check and clippy ignore its `test = false` and check the large generated
# UI code a second time as a test target. It is still checked once as a dependency of the app; its ten lines of own
# code are linted in CI, which runs over the whole workspace.
run_step "cargo clippy" cargo clippy --workspace --exclude sailhand-ui --all-targets -- -D warnings
# Without dev-mode as the release build, but over the workspace (without ui-snapshot, which turns dev-mode on): with
# only -p sailhand, getrandom misses the `std` feature that fake-moonraker's rand turns on, and that difference reaches
# Slint and compiled the large generated UI code a second time.
run_step "cargo clippy release" cargo clippy --workspace --exclude ui-snapshot --no-default-features -- -D warnings
run_step "cargo test" cargo test --workspace
# The whole workspace, not only -p sailhand: the same features as the test run, so the UI crate is not compiled again.
run_step "cargo build" cargo build --workspace --bins
run_step "text overflow" scripts/check-text-overflow.sh
run_step "jump arrow" scripts/check-jump-arrow.sh
finish_background_steps
# The AI skills are local (.claude/ is not in the repository); check them only where they exist.
skill_check=.claude/skills/session-handover/scripts/check-skills.sh
if [ -x "$skill_check" ]; then
    run_step "skill check" "$skill_check"
fi
if [ "$with_snapshot" = true ]; then
    run_step "ui snapshot" scripts/ui-snapshot.sh ${snapshot_arguments[@]+"${snapshot_arguments[@]}"}
fi

echo
if [ "${#failed[@]}" -eq 0 ]; then
    rm -rf "$log_dir"
    echo "All checks passed."
    exit 0
fi
echo "Failed: ${failed[*]}. Logs: $log_dir"
exit 1
