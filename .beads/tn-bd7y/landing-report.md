# tn-bd7y landing blocked

The source candidate is `c6ae918e7f331974a9f3d38a192579a66340db1a` on `phase1-proof-gate-tn-bd7y`, after `fa458c63e0` (enforcement) and `52663b8d34` (process and stale-evidence denial). No push to `origin/main` or Dolt sync was made. No gate was disabled or waived.

## Canonical gate

`TITANIA_VERUS_ROOT=/home/lewis/.local/share/verus/0.2026.05.05.d03e906/verus-x86-linux moon ci --base 1db147e2b82764c1105cd2f9288aec605596cd36 --head 52663b8d34 --summary minimal` exited 1. [Full output](evidence/canonical-landing-ci.txt) · [exit status](evidence/canonical-landing-ci.status).

| Gate | Latest disposition | Evidence |
|---|---|---|
| `:titania-ast-grep`, `:titania-dylint` | Scoped rerun passed after removing prohibited panic macros and lint exceptions without weakening assertions. | [Analyzer rerun](evidence/repaired-selector-and-analyzers.txt) |
| `:audit`, `:deny`, `:titania-deny` | Scoped rerun passed with rustix 1.1.6, the patched version for RUSTSEC-2026-0486 (`tn-9jps`). | [Dependency rerun](evidence/patched-dependency-lanes.txt) |
| `:check`, `:titania-compile` | Scoped rerun passed; the earlier child exit 101 did not recur. | [Dependency rerun](evidence/patched-dependency-lanes.txt) |
| `:vet` | **Blocked (`tn-dyrm`)**: eight dependencies lack `safe-to-deploy` evidence. The production worker makes the rustix and tempfile chain a deployment dependency. | [Current vet output](evidence/patched-dependency-lanes.txt#L24) |
| `:test` | **Blocked (`tn-e376`)**: `template_prepush_generated_workspace_smoke` failed when the generated project's `PolicyScan` saw ambient `CARGO_HOME` and `RUSTUP_HOME`. Its companion Moon smoke passed. | [Canonical smoke output](evidence/canonical-landing-ci.txt#L2304) |

The full gate has not passed for the current candidate. A new full run is required once both blockers are resolved, against the current `origin/main`, before a non-force push to `main`.

## Scoped verification

- [After the rustix update](evidence/patched-rustix-proof.txt): all 32 targeted tests passed (3 worker, 25 CLI, 4 verdict). Moon `:verus` ran the authenticated native verifier and reported 3 verified. [Raw proof](evidence/patched-rustix-ci/verdict.json).
- [Proof policy replay](evidence/policy-lane-repair.txt): scoped Clippy, format and comment gates passed. With unrelated lane artifacts seeded, the actual Moon release task passed on valid inputs and denied invalid inventory after successful aggregation. Live verifier attempts denied late policy, source and toolchain drift; restoring the inputs required a fresh attempt. This does not establish a successful production release.
- [Native and Kani](evidence/repaired-native-and-kani.txt): Verus 3, Flux 2, receipt Kani 2/2 covers, verdict Kani 4/4 covers. [Selector Kani](evidence/repaired-selector-and-analyzers.txt): 0/80 failures, 3/3 covers. [Registry fuzz](evidence/fuzz_proof_registry-policy-repair.txt) and [verdict fuzz](evidence/fuzz_verifier_verdict-policy-repair.txt): bounded ASan smoke runs exited 0 after 2,215,817 and 775,477 executions respectively.
- Independent [native proof](transcripts/015-NativeProofReview-policy-repair.md) and [release authority](transcripts/015-ReleaseAuthorityReview-policy-repair.md) reviews approved the six-file analyzer repair. The subsequent rustix pin is covered by the scoped Moon and behavior checks above, not by those reviews.

The pre-repair [assurance bundle](assurance-bundle.md) and its digest-bound reviews are historical snapshots. This report records the subsequent checks and supersedes their landing disposition, not their proof claims.
