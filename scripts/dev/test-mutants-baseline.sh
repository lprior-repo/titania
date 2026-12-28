#!/usr/bin/env bash
set -euo pipefail

scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "$PWD/.test-mutants.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
export TMPDIR="$tmp"
export PATH="$tmp:$PATH"
cat > cargo <<'STUB'
#!/usr/bin/env bash
set -eu
if [[ $1 == metadata ]]; then
    printf '%s\n' '{"packages":[{"name":"a"},{"name":"b"}]}'
    exit 0
fi
[[ $* == "mutants --no-shuffle --output mutants.out -p "* ]]
mkdir -p mutants.out/mutants.out
cp outcomes.json mutants.out/mutants.out/
exit "${RC:-2}"
STUB
chmod +x cargo
ln -s cargo cargo-mutants

fails() {
    local want=$1 actual=0
    shift
    "$@" >stdout 2>stderr || actual=$?
    [[ $actual == "$want" ]]
}
bootstrap() {
    bash "$scripts/dev/mutants-bootstrap.sh" --owner me --reason 'first pass' --baseline sub/base "$@" 2>log
}
make_base() {
    bash "$scripts/make_mutants_baseline.sh" . generated 001234
}

jq -n '["replace + with -", "replace + with *", "replace >= with <", "replace << with >>"]
    | map({name:("x: " + .), package:"p", file:"crates/p/lib.rs", span:{start:{line:1,column:2}}, genre:"BinaryOperator"})' > mutants.json
jq '{outcomes: (map({summary:"MissedMutant",scenario:{Mutant:{name:.name}}}) + [{summary:"CaughtMutant",scenario:{Mutant:{}}},{scenario:"Baseline"}])}' mutants.json > outcomes.json
[[ $(make_base) == '3 entries from 4 survivors' ]]
jq -e '(.entries | map(.mutation_id)) == ["p::lib.rs:1:2:arithmetic_op_flip","p::lib.rs:1:2:bitwise_op_flip","p::lib.rs:1:2:relational_replace"] and
    (.entries | first | .reason == "Survived the first full mutants run on 2026-12-15: replace + with -; replace + with *" and .expires_on_unix == 1234 and .accepted_by_rule == "mutant-accept/lprior/initial-baseline/1234")' generated
cp generated saved
jq 'map(.file = "crates/other/lib.rs")' mutants.json > wrong
mv wrong mutants.json
fails 1 make_base
cmp saved generated
printf '[]\n' > mutants.json
fails 1 make_base
cmp saved generated
[[ $(bootstrap --dry-run) == 'discovered=10 survivors=8 appended=0 baseline_entries=0' ]]
[[ ! -e sub/base ]]
[[ $(bootstrap) == 'discovered=10 survivors=8 appended=4 baseline_entries=4' ]]
jq -e 'all(.entries[]; .accepted_by_rule == "mutant-accept/me/first pass/never" and .expires_on_unix == null)' sub/base
cp sub/base saved
[[ $(bootstrap --package a) == 'discovered=5 survivors=4 appended=0 baseline_entries=4' ]]
cmp saved sub/base
printf '{"schema_version":2,"entries":[]}' > sub/base
fails 2 bootstrap
printf '{"schema_version":1,"entries":{}}' > sub/base
fails 1 bootstrap
RC=1 fails 3 bootstrap
printf 'broken' > outcomes.json
fails 3 bootstrap
printf '{"outcomes":[]}' > outcomes.json
[[ $(make_base) == '0 entries from 0 survivors' ]]

classify() {
    jq -n --arg genre "$1" --arg name "prefix: $2" --arg replacement "$3" '
        [{name:$name, genre:$genre, replacement:$replacement, file:"./x", package:"p", span:{start:{line:2,column:3}}}]' > mutants.json
    jq '{outcomes:map({summary:"MissedMutant",scenario:{Mutant:{name:.name}}})}' mutants.json > outcomes.json
    if [[ $4 == invalid ]]; then
        fails 1 make_base
    else
        [[ $(make_base) == '1 entries from 1 survivors' ]]
        jq -e --arg id "p::x:2:3:$4" '(.entries | first | .mutation_id) == $id' generated >/dev/null
    fi
}
classify BinaryOperator 'replace == with !=' '' equal_replace
classify BinaryOperator 'replace != with ==' '' not_inserted
classify BinaryOperator 'replace && with ||' '' and_or
classify BinaryOperator 'replace ? with !' '' invalid
classify UnaryOperator 'delete !' '' remove_negation
classify UnaryOperator 'delete ?' '' invalid
classify FnValue f 1 integer_plus_one
classify FnValue f -1 integer_minus_one
classify FnValue f 0 default_replace
classify MatchArm arm '' match_arm_delete
classify MatchArmGuard guard '' match_guard_replace
classify StructField field '' struct_field_delete
classify Unknown unknown '' invalid
