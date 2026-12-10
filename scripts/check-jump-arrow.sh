#!/usr/bin/env bash
# Checks that the chevron `Icons.ui-chevron-right` is the sign of a jump only through `JumpArrow`. In
# crates/ui/ui/**/*.slint (without preview/) it may stand only in components/jump.slint, or in a line directly below
# a comment `// not-a-jump: <reason>` (a pager, a direction arrow). Prints `file:line` per finding.
# Usage (repo root): scripts/check-jump-arrow.sh; SAILHAND_ROOT=<dir> checks another tree (tests of this script).
set -euo pipefail

cd "${SAILHAND_ROOT:-$(dirname "$0")/..}" || exit 1

mapfile -t slint_files < <(
    find crates/ui/ui -name '*.slint' -not -path 'crates/ui/ui/preview/*' -not -path 'crates/ui/ui/components/jump.slint' | sort
)

awk '
    FNR == 1 { previous = "" }
    {
        if ($0 ~ /Icons\.ui-chevron-right/ && previous !~ /\/\/[ \t]*not-a-jump:/) {
            printf "%s:%d: ui-chevron-right outside JumpArrow (use JumpArrow, or a // not-a-jump: <reason> comment on the line above)\n", FILENAME, FNR
            findings++
        }
        previous = $0
    }
    END { exit findings > 0 }
' "${slint_files[@]}"
