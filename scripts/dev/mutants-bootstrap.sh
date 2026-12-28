#!/usr/bin/env bash

set -euo pipefail

readonly DEFAULT_BASELINE_PATH=".titania/profiles/strict-ai/mutants.baseline.json"
readonly EXPECTED_SCHEMA_VERSION=1
readonly SCRIPT_NAME="$(basename "$0")"

log_info()  { printf '[%s] INFO  %s\n'  "$SCRIPT_NAME" "$*" >&2; }
log_warn()  { printf '[%s] WARN  %s\n'  "$SCRIPT_NAME" "$*" >&2; }
log_error() { printf '[%s] ERROR %s\n'  "$SCRIPT_NAME" "$*" >&2; }
die()       { log_error "$*"; exit 1; }

usage() {
    cat <<USAGE
Usage: ${SCRIPT_NAME} --owner <name> --reason <text> [OPTIONS]

Bootstrap the v1.5 cargo-mutants baseline by running cargo mutants in full
test-mode against the requested package(s) and appending every survivor to
the baseline JSON as an accepted-by-rule entry.

Options:
  --package <pkg>       Target a specific workspace package. Repeat the flag
                        to target multiple packages. Default: all workspace
                        members (resolved via \`cargo metadata --no-deps\`).
  --baseline <path>     Baseline JSON path.
                        Default: ${DEFAULT_BASELINE_PATH}
  --owner <name>        Owner recorded in every \`accepted_by_rule\` field.
                        Required. Example: titania-maintainers.
  --reason <text>       Human-readable reason recorded in every entry.
                        Required. Will be embedded into the rule id as
                        \`mutant-accept/<owner>/<reason>/never\`.
  --dry-run             Run cargo mutants and report what would be appended,
                        but do NOT modify the baseline file.
  -h, --help            Print this help and exit.

Exit codes:
  0   success (baseline updated or no-op)
  1   fatal precondition failure (tool missing, bad args, bad baseline)
  2   baseline on disk has incompatible schema_version
  3   cargo-mutants run failed or produced no parseable outcomes

Examples:
  ${SCRIPT_NAME} --owner titania-maintainers --reason "v1.5 initial sweep"

  ${SCRIPT_NAME} --package titania-core --owner lewis --reason "audit" --dry-run

  ${SCRIPT_NAME} --owner titania-maintainers --reason "v1.5 initial sweep" \\
                  --baseline .titania/profiles/strict-ai/mutants.baseline.json
USAGE
}

PACKAGES=()
BASELINE_PATH="${DEFAULT_BASELINE_PATH}"
OWNER=""
REASON=""
DRY_RUN="false"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --package)
            [[ $# -ge 2 ]] || die "--package requires a value"
            PACKAGES+=("$2")
            shift 2
            ;;
        --package=*)
            PACKAGES+=("${1#*=}")
            shift
            ;;
        --baseline)
            [[ $# -ge 2 ]] || die "--baseline requires a value"
            BASELINE_PATH="$2"
            shift 2
            ;;
        --baseline=*)
            BASELINE_PATH="${1#*=}"
            shift
            ;;
        --owner)
            [[ $# -ge 2 ]] || die "--owner requires a value"
            OWNER="$2"
            shift 2
            ;;
        --owner=*)
            OWNER="${1#*=}"
            shift
            ;;
        --reason)
            [[ $# -ge 2 ]] || die "--reason requires a value"
            REASON="$2"
            shift 2
            ;;
        --reason=*)
            REASON="${1#*=}"
            shift
            ;;
        --dry-run)
            DRY_RUN="true"
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        --)
            shift
            break
            ;;
        -*)
            die "unknown option: $1 (use --help)"
            ;;
        *)
            die "unexpected positional argument: $1 (use --help)"
            ;;
    esac
done

if [[ -z "${OWNER}" ]]; then
    die "--owner is required (use --help)"
fi
if [[ -z "${REASON}" ]]; then
    die "--reason is required (use --help)"
fi
if [[ "${OWNER}" == */* || "${OWNER}" =~ [[:cntrl:]] ]]; then
    die "--owner must not contain '/' or control characters"
fi
if [[ "${REASON}" == */* || "${REASON}" =~ [[:cntrl:]] ]]; then
    die "--reason must not contain '/' or control characters"
fi

command -v cargo >/dev/null 2>&1 \
    || die "cargo not found in PATH"
command -v jq >/dev/null 2>&1 \
    || die "jq not found in PATH (required for safe JSON I/O)"
command -v cargo-mutants >/dev/null 2>&1 \
    || die "cargo-mutants not found in PATH; install with: cargo install cargo-mutants --locked"

if [[ ${#PACKAGES[@]} -eq 0 ]]; then
    log_info "no --package given; defaulting to all workspace members"
    names=$(cargo metadata --no-deps --format-version=1 | jq -ers '
        if length != 1 then error("expected one metadata document") else .[] end
        | .packages | arrays | .[].name | strings | select(length > 0)
    ') || die "no packages resolved; pass --package or run from a Cargo workspace root"
    mapfile -t PACKAGES <<< "$names"
fi

log_info "target packages (${#PACKAGES[@]}): ${PACKAGES[*]}"
log_info "baseline path:           ${BASELINE_PATH}"
log_info "owner:                   ${OWNER}"
log_info "reason:                  ${REASON}"
if [[ "$DRY_RUN" == true ]]; then
    log_info "mode:                    DRY-RUN (baseline will NOT be modified)"
fi

work=$(mktemp -d -t mutants-bootstrap.XXXXXXXXXX)
readonly work
baseline_tmp=''
cleanup() {
    if [[ -n "$baseline_tmp" ]]; then rm -f -- "$baseline_tmp"; fi
    (cd -- "$work" && find . -mindepth 1 -delete) && rmdir -- "$work"
}
trap cleanup EXIT

for pkg in "${PACKAGES[@]}"; do
    log_info "==> running cargo mutants (full test-mode) for package: ${pkg}"
    output=$(mktemp -d "$work/package.XXXXXXXXXX")
    log_info "    command: cargo mutants --no-shuffle --output $output -p ${pkg}"
    pkg_log="$output/cargo.log"
    rc=0
    cargo mutants --no-shuffle --output "$output" -p "$pkg" >"$pkg_log" 2>&1 || rc=$?
    case "$rc" in
        0) ;;
        2|3) log_info "cargo mutants found survivors or timeouts (rc=$rc) for $pkg" ;;
        *) log_error "cargo mutants failed (rc=$rc) for $pkg; see cargo output"; cat "$pkg_log" >&2; exit 3 ;;
    esac

    outcomes_path="$output/mutants.out/outcomes.json"
    if [[ ! -e "$outcomes_path" ]]; then outcomes_path="$output/outcomes.json"; fi
    if [[ ! -f "$outcomes_path" ]] || ! jq -ecs --arg pkg "$pkg" '
        if length != 1 then error("expected one outcomes document") else .[] end
        | .outcomes | if type != "array" then error("expected outcomes array") else . end
        | map(if .scenario == "Baseline" and .summary == "Success" then empty
              elif (.scenario | type) != "object" or (.scenario | keys) != ["Mutant"]
                  or (.scenario.Mutant | type) != "object" then error("invalid mutant scenario")
              elif (.scenario.Mutant.name | type) != "string" or (.scenario.Mutant.name | test("\\S") | not)
                  then error("missing mutant name")
              elif .summary == "MissedMutant" or .summary == "CaughtMutant"
                  or .summary == "Timeout" or .summary == "Unviable" then .
              else error("invalid mutant summary") end)
        | if any(.summary == "CaughtMutant" or .summary == "MissedMutant") then .
          else error("no tested mutants") end
        | {pkg: $pkg, generated: length,
           survivors: [.[] | select(.summary == "MissedMutant") | .scenario.Mutant.name]}
    ' "$outcomes_path" >> "$work/runs"; then
        log_error "cannot parse $outcomes_path for $pkg"
        cat "$pkg_log" >&2
        exit 3
    fi
done

log_info "==> summary of cargo-mutants runs"
jq -r --arg script "$SCRIPT_NAME" '
    "[\($script)] INFO      \(.pkg): generated=\(.generated)  survivors=\(.survivors | length)"
' "$work/runs" >&2

total_generated=$(jq -s 'map(.generated) | add' "$work/runs")
total_survivors=$(jq -s 'map(.survivors | length) | add' "$work/runs")
if [[ -e "$BASELINE_PATH" ]]; then
    cat -- "$BASELINE_PATH" > "$work/base"
else
    printf '%s\n' '{"schema_version":1,"entries":[]}' > "$work/base"
fi

jq -es --argjson version "$EXPECTED_SCHEMA_VERSION" --arg path "$BASELINE_PATH" '
    if length != 1 then error("expected one baseline document") else .[] end
    | if type != "object" then error("\($path) is not a JSON object")
      elif has("schema_version") | not then error("\($path) missing schema_version")
      elif .schema_version != $version then
          "ERROR: \($path) has schema_version=\(.schema_version); expected \($version)\n" | halt_error(2)
      elif (.entries | type) != "array" then error("\($path) missing list-valued entries")
      else . end
' "$work/base" > "$work/validated" || {
    if [[ $? == 2 ]]; then exit 2; fi
    exit 1
}

before=$(jq '.entries | length' "$work/validated")
after=$before
if [[ "$DRY_RUN" == true ]]; then
    log_info "DRY-RUN: not modifying baseline file at $BASELINE_PATH"
    if [[ "$total_survivors" == 0 ]]; then
        log_info "DRY-RUN: nothing to add"
    else
        log_info "DRY-RUN: would append the following $total_survivors mutation_ids:"
        jq -r '.survivors[] | "  \(.)"' "$work/runs" >&2
    fi
else
    jq -e --slurpfile runs "$work/runs" --arg owner "$OWNER" --arg reason "$REASON" '
        . as $base
        | reduce ($runs[].survivors[]) as $id
            ({seen: INDEX($base.entries[] | objects | select(.mutation_id | type == "string"); .mutation_id), added: []};
             if .seen | has($id) then . else
                .seen += {($id): true}
                | .added += [{mutation_id: $id, accepted_by_rule: "mutant-accept/\($owner)/\($reason)/never",
                              reason: $reason, expires_on_unix: null}]
             end)
        | .added as $added | $base | .entries += $added | .computed_at = (now | todateiso8601)
    ' "$work/validated" > "$work/result"
    after=$(jq -e '.entries | length' "$work/result")
    if (( after > before )); then
        mkdir -p -- "$(dirname -- "$BASELINE_PATH")"
        baseline_tmp=$(mktemp -- "$BASELINE_PATH.tmp.XXXXXX")
        cat "$work/result" > "$baseline_tmp"
        mv -fT -- "$baseline_tmp" "$BASELINE_PATH"
        baseline_tmp=''
    fi
fi
printf 'discovered=%d survivors=%d appended=%d baseline_entries=%d\n' \
    "$total_generated" "$total_survivors" "$((after - before))" "$after"
