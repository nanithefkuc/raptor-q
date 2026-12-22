#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/common.sh"

cmd="${1:-doctor}"
shift || true

case "${cmd}" in
    doctor)
        status=0
        check() {
            if "${@:2}" >/dev/null 2>&1; then
                printf '  ok      %s\n' "$1"
            else
                printf '  MISSING %s\n' "$1"
                status=1
            fi
        }
        echo "${CRATE} tooling:"
        check "just"                      just --version
        check "cargo"                     cargo --version
        check "rustfmt"                   cargo fmt --version
        check "clippy"                    cargo clippy --version
        check "cargo-llvm-cov"            cargo llvm-cov --version
        check "cargo-nextest"             cargo nextest --version
        check "msrv toolchain ${MSRV}"    rustup run "${MSRV}" cargo --version
        check "jq"                        jq --version
        check "python3"                   python3 --version
        check "taskset"                   taskset --version
        if [[ -n "${MIRI}" ]]; then
            check "nightly miri"          cargo +nightly miri --version
        else
            printf '  n/a     nightly miri (library forbids unsafe; see UNSAFE.md)\n'
        fi
        core="${ETALE_CORE:-${FEC_GOLDEN_CORE:-}}"
        if [[ -n "${core}" ]]; then
            printf '  ok      ETALE_CORE=%s\n' "${core}"
        else
            printf '  unset   ETALE_CORE (set automatically on compute nodes)\n'
        fi
        exit "${status}"
        ;;
    deps)
        allowed=$(printf '%s\n' ${EXTERNAL} ${ECOSYSTEM} "${CRATE}" | sort -u)
        tree=$(cargo tree -e normal --all-features --depth 1 --prefix none 2>/dev/null) || {
            echo "cargo tree could not resolve --all-features" >&2
            exit 1
        }
        found=$(echo "${tree}" | awk 'NF {print $1}' | sed 's/^[^a-zA-Z0-9_-]*//' | sort -u)
        extra=$(comm -23 <(echo "${found}") <(echo "${allowed}"))
        if [[ -n "${extra}" ]]; then
            echo "unapproved runtime dependencies (U5):" >&2
            echo "${extra}" >&2
            exit 1
        fi
        dups=$(cargo tree -e normal --all-features --duplicates) || {
            echo "cargo tree --duplicates could not resolve --all-features" >&2
            exit 1
        }
        dup_crates=$(echo "${dups}" | awk '/^[a-zA-Z0-9_]/ {print $1}' | sort -u)
        bad_dups=$(comm -12 <(echo "${dup_crates}") <(printf '%s\n' ${ECOSYSTEM} archmage | sort -u))
        if [[ -n "${bad_dups}" ]]; then
            echo "duplicate ecosystem/SIMD runtime dependency versions detected (U4):" >&2
            echo "${dups}" >&2
            exit 1
        fi
        echo "runtime dependency set is within the allowlist"
        ;;
    miri)
        if [[ -z "${MIRI}" ]]; then
            echo "${CRATE} lists no Miri targets (library forbids unsafe; see UNSAFE.md)"
            exit 0
        fi
        export MIRIFLAGS="-Zmiri-disable-isolation"
        while IFS= read -r args; do
            [[ -z "${args}" ]] && continue
            echo "── cargo +nightly miri test ${args}"
            # shellcheck disable=SC2086
            cargo +nightly miri test ${args}
        done <<< "${MIRI}"
        ;;
    msrv)
        cargo +"${MSRV}" check --all-features --all-targets
        ;;
    package)
        scratch=$(mktemp -d "${TMPDIR:-/tmp}/${CRATE}-package-check.XXXXXXXX")
        trap 'rm -rf "${scratch}"' EXIT
        mkdir "${scratch}/source" "${scratch}/package"
        tar --exclude=.git --exclude=.sheaf --exclude=.plans --exclude=.lucid \
            --exclude=target --exclude=bench-records --exclude=__pycache__ -cf - . \
            | tar -xf - -C "${scratch}/source"
        (cd "${scratch}/source" && CARGO_TARGET_DIR="${scratch}/source/target" cargo package --allow-dirty --no-verify)
        archives=("${scratch}/source/target/package/"*.crate)
        [[ "${#archives[@]}" -eq 1 ]] || { printf 'package_archive_count count=%s\n' "${#archives[@]}" >&2; exit 1; }
        if tar -tf "${archives[0]}" | grep -qE '/(api|benchmarks|scripts|\.plans|\.github)/'; then
            echo "package-check: internal tooling or planning files leaked into the archive" >&2
            exit 1
        fi
        tar -xf "${archives[0]}" -C "${scratch}/package"
        (cd "${scratch}/package"/* && cargo +"${MSRV}" check --lib --all-features)
        ;;
    publish)
        mode="${1:-}"
        crate_dir="$(pwd)"
        dirty=$(git status --porcelain -- . ':(exclude)Cargo.lock' 2>/dev/null || true)
        if [[ -n "${dirty}" ]]; then
            printf 'refusing to publish: working tree has changes\n%s\n' "${dirty}" >&2
            exit 1
        fi
        staging=""
        cleanup() {
            [[ -n "${staging}" ]] && rm -rf "${staging}"
            git -C "${crate_dir}" checkout HEAD -- Cargo.lock 2>/dev/null || true
        }
        trap cleanup EXIT
        git -C "${crate_dir}" checkout HEAD -- Cargo.lock 2>/dev/null || true
        cargo package --allow-dirty
        archive=$(ls -t target/package/*.crate | head -1)
        staging=$(mktemp -d "${TMPDIR:-/tmp}/${CRATE}-publish.XXXXXXXX")
        tar xf "${archive}" -C "${staging}"
        cd "${staging}"/*/
        rm -f Cargo.toml.orig
        # shellcheck disable=SC2086
        cargo publish ${mode} --allow-dirty
        ;;
    *)
        printf 'checks.sh: unknown command "%s"\n' "${cmd}" >&2
        exit 2
        ;;
esac
