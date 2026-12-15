"""Build Titania's mutants baseline from a cargo-mutants output dir.

Mirrors crates/titania-lanes/src/run_lane_mutants/{operators,survivors}.rs:
id = package::relpath:line:col:operator.
"""
import json, re, sys, datetime

out_dir, dest, expiry = sys.argv[1], sys.argv[2], int(sys.argv[3])
mutants = {m["name"]: m for m in json.load(open(f"{out_dir}/mutants.json"))}
outcomes = json.load(open(f"{out_dir}/outcomes.json"))["outcomes"]

def scenario_name(o):
    sc = o.get("scenario")
    if isinstance(sc, dict):
        mu = sc.get("Mutant")
        if isinstance(mu, dict):
            return mu.get("name")
    return None

FIXED = [("replace == with !=", "equal_replace"), ("replace != with ==", "not_inserted"),
         ("replace && with ||", "and_or"), ("replace || with &&", "and_or")]
def binary(name):
    for pat, op in FIXED:
        if pat in name:
            return op
    m = re.search(r"replace (\S+) with ", name)
    frm = m.group(1) if m else ""
    if frm in ("<", ">", "<=", ">="): return "relational_replace"
    if frm in ("+","-","*","/","%","+=","-=","*=","/=","%="): return "arithmetic_op_flip"
    if frm in ("&","|","^","<<",">>","&=","|=","^=","<<=",">>="): return "bitwise_op_flip"
    raise SystemExit(f"unclassified binary mutant: {name}")

def operator(m):
    g = m.get("genre"); name = m["name"]; rep = m.get("replacement") or ""
    if g == "BinaryOperator": return binary(name)
    if g == "UnaryOperator":
        if "delete !" in name or "delete -" in name: return "remove_negation"
        raise SystemExit(f"unclassified unary mutant: {name}")
    if g == "FnValue":
        return {"1": "integer_plus_one", "-1": "integer_minus_one"}.get(rep, "default_replace")
    return {"MatchArm": "match_arm_delete", "MatchArmGuard": "match_guard_replace",
            "StructField": "struct_field_delete"}[g]

def rel(pkg, f):
    if f.startswith("crates/"):
        rest = f[len("crates/"):]
        assert rest.startswith(pkg + "/"), (pkg, f)
        return rest[len(pkg) + 1:]
    return f[2:] if f.startswith("./") else f

ids = {}
for o in outcomes:
    if o.get("summary") != "MissedMutant":
        continue
    m = mutants[scenario_name(o)]
    start = m["span"]["start"]
    mid = f'{m["package"]}::{rel(m["package"], m["file"])}:{start["line"]}:{start["column"]}:{operator(m)}'
    ids.setdefault(mid, []).append(m["name"].split(": ", 1)[1])

rule = f"mutant-accept/lprior/initial-baseline/{expiry}"
entries = [{"mutation_id": k, "accepted_by_rule": rule,
            "reason": "Survived the first full mutants run on 2026-12-15: " + "; ".join(v),
            "expires_on_unix": expiry} for k, v in sorted(ids.items())]
doc = {"schema_version": 1,
       "computed_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
       "entries": entries}
open(dest, "w").write(json.dumps(doc, indent=2) + "\n")
print(len(entries), "entries from", sum(len(v) for v in ids.values()), "survivors")
