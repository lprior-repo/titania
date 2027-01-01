#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 3 || ! $3 =~ ^[+-]?[0-9]+$ ]]; then
    printf 'Usage: %s OUT_DIR DEST EXPIRY_UNIX\n' "$0" >&2
    exit 1
fi

out=$1
dest=$2
tmp=$(mktemp -- "$dest.tmp.XXXXXX")
trap 'rm -f -- "$tmp"' EXIT
jq -en --slurpfile mutants "$out/mutants.json" --slurpfile outcomes "$out/outcomes.json" --arg expiry "$3" '
    def single:
        if length == 1 then .[] else error("expected one JSON document") end;
    def list:
        if type == "array" then . else error("expected array") end;
    def text:
        if type == "string" then . else error("expected string") end;
    def position:
        if type == "number" and floor == . then . else error("expected integer position") end;
    def binary:
        if contains("replace == with !=") then "equal_replace"
        elif contains("replace != with ==") then "not_inserted"
        elif contains("replace && with ||") or contains("replace || with &&") then "and_or"
        else
            (capture("replace (?<op>\\S+) with ").op // "") as $op
            | if ["<",">","<=",">="] | any(. == $op) then "relational_replace"
              elif ["+","-","*","/","%","+=","-=","*=","/=","%="] | any(. == $op) then "arithmetic_op_flip"
              elif ["&","|","^","<<",">>","&=","|=","^=","<<=",">>="] | any(. == $op) then "bitwise_op_flip"
              else error("unclassified binary mutant: \(.)") end
        end;
    def operator:
        if .genre == "BinaryOperator" then .name | binary
        elif .genre == "UnaryOperator" then
            .name | if contains("delete !") or contains("delete -") then "remove_negation"
                    else error("unclassified unary mutant: \(.)") end
        elif .genre == "FnValue" then
            if .replacement == "1" then "integer_plus_one"
            elif .replacement == "-1" then "integer_minus_one"
            else "default_replace" end
        elif .genre == "MatchArm" then "match_arm_delete"
        elif .genre == "MatchArmGuard" then "match_guard_replace"
        elif .genre == "StructField" then "struct_field_delete"
        else error("unknown genre: \(.genre)") end;
    def relative($pkg):
        if startswith("crates/\($pkg)/") then ltrimstr("crates/\($pkg)/")
        elif startswith("crates/") then error("wrong crate for \($pkg): \(.)")
        else ltrimstr("./") end;
    def survivor:
        (.package | text) as $pkg | (.file | text | relative($pkg)) as $file
        | .span.start as $start
        | {id: "\($pkg)::\($file):\($start.line | position):\($start.column | position):\(operator)",
           detail: (.name | if contains(": ") then sub("^[\\s\\S]*?: "; "") else error("invalid name: \(.)") end)};
    ($expiry | sub("^\\+"; "") | sub("^(?<sign>-?)0+(?=[0-9])"; "\(.sign)") | tonumber) as $unix
    | INDEX($mutants | single | list | .[]; .name | text) as $lookup
    | [$outcomes | single | .outcomes | list | .[] | select(.summary == "MissedMutant")
        | .scenario.Mutant.name | text as $name
        | ($lookup | getpath([$name]) // error("unknown mutant: \($name)")) | survivor]
    | group_by(.id)
    | map({mutation_id: (first | .id), accepted_by_rule: "mutant-accept/lprior/initial-baseline/\($unix)",
           reason: ("Survived the first full mutants run on 2026-12-15: " + (map(.detail) | join("; "))),
           expires_on_unix: $unix, count: length}) as $groups
    | {schema_version: 1, computed_at: (now | todateiso8601), entries: ($groups | map(del(.count)))} ,
      ($groups | "\(length) entries from \(map(.count) | add // 0) survivors")
' > "$tmp" || exit 1
summary=$(jq -ers 'last | strings' "$tmp")
result=$(mktemp -- "$dest.tmp.XXXXXX")
trap 'rm -f -- "$tmp" "$result"' EXIT
jq -es 'first | objects' "$tmp" > "$result"
mv -fT -- "$result" "$dest"
printf '%s\n' "$summary"
