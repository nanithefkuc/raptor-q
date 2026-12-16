#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/common.sh"

run_criterion() {
    local name="$1"
    shift
    local core pin=() select=()
    core=$(resolve_bench_core)
    pin=(taskset -c "${core}")
    echo "pinned to core ${core}"
    [[ -n "${name}" ]] && select=(--bench "${name}")
    "${pin[@]}" cargo bench --all-features "${select[@]}" -- "$@"
}

mode="${1:-help}"
shift || true

case "${mode}" in
    help|-h|--help)
        cat <<'EOF'
Usage: just bench <mode> [args...]

Modes:
  save [name] [args...]           Save Criterion baseline (`before`)
  compare [name] [args...]        Compare against Criterion baseline (`before`)
  run [name] [args...]            Run Criterion with raw arguments
  native [args...]                Run dev-only 4-way competitor harness (`benchmarks/native`)
  profile [args...]               Build profiling profile with frame pointers
  perf <name> [seconds] [args...] Record perf profile for one bench target

Benchmarks must run under etale-bench on a compute node, pinned to ETALE_CORE,
and never compared across sessions. See BENCHMARKS.md.
EOF
        ;;
    save)
        name="${1:-}"
        [[ $# -gt 0 ]] && shift
        run_criterion "${name}" --save-baseline before "$@"
        ;;
    compare)
        name="${1:-}"
        [[ $# -gt 0 ]] && shift
        run_criterion "${name}" --baseline before "$@"
        ;;
    run)
        name="${1:-}"
        [[ $# -gt 0 ]] && shift
        run_criterion "${name}" "$@"
        ;;
    native)
        core=$(resolve_bench_core)
        echo "pinned to core ${core}"
        exec taskset -c "${core}" cargo bench \
            --manifest-path "$(dirname "$0")/../benchmarks/native/Cargo.toml" \
            --bench all_competitors -- "$@"
        ;;
    profile)
        RUSTFLAGS="-C force-frame-pointers=yes" cargo build --profile profiling --all-features --all-targets "$@"
        ;;
    perf)
        name="${1:?usage: bench.sh perf <bench-name> [seconds] [args...]}"
        shift
        seconds="${1:-5}"
        [[ $# -gt 0 ]] && shift
        bin=$(RUSTFLAGS="-C force-frame-pointers=yes" cargo build --profile profiling \
            --all-features --bench "${name}" --message-format=json-render-diagnostics \
            | jq -r 'select(.executable != null) | .executable' | tail -1)
        [[ -n "${bin}" ]] || { echo "no bench binary for ${name}" >&2; exit 1; }
        core=$(resolve_bench_core)
        taskset -c "${core}" perf record -g --call-graph fp -o perf.data -- \
            "${bin}" --bench --profile-time "${seconds}" "$@"
        echo "perf report -i perf.data"
        ;;
    *)
        printf 'bench.sh: unknown mode "%s" (run `just bench help`)\n' "${mode}" >&2
        exit 2
        ;;
esac
