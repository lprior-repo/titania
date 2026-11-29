# tn-bd7y landing verification

Verified source revision: `da1e5bc259ab560fee256508d75ba7aea083980a`. This report and the attached evidence were recorded after CI; they do not change the verified source. No gate was disabled or waived.

## Canonical gate

`TITANIA_VERUS_ROOT=/home/lewis/.local/share/verus/0.2026.05.05.d03e906/verus-x86-linux moon ci --base 1db147e2b82764c1105cd2f9288aec605596cd36 --head da1e5bc259ab560fee256508d75ba7aea083980a --summary minimal` exited 0: 32 tasks completed (4 cached), 3 skipped. [Full output](evidence/final-landing-ci.txt) · [exit status](evidence/final-landing-ci.status).

| Gate | Latest disposition | Evidence |
|---|---|---|
| `:titania-ast-grep`, `:titania-dylint`, `:check`, `:titania-compile` | Passed in canonical CI. | [Full output](evidence/final-landing-ci.txt) |
| `:audit`, `:deny`, `:titania-deny` | Passed with rustix 1.1.6, the patched version for RUSTSEC-2026-0486 (`tn-9jps`). | [Dependency checks](evidence/deploy-dependency-repair.txt) |
| `:vet` | Passed (`tn-dyrm`): 63 fully audited, 1 partially audited, 51 exempted. No new exemption. The production worker no longer deploys `tempfile`; bitflags uses existing imported audits, and publisher trust is limited to the rustix and linux-raw-sys release dates. | [Vet output](evidence/final-landing-ci.txt#L100) |
| `:test` | Passed (`tn-e376`): both generated-workspace pre-push smokes passed. The subprocess receives workspace-local `CARGO_HOME` and `RUSTUP_HOME` paths rather than their host symlink targets. | [CLI smoke](evidence/final-landing-ci.txt#L1914), [Moon smoke](evidence/final-landing-ci.txt#L1397) |
| `:gate-release` | Passed: the release gate returned `Pass` and authenticated three native Verus obligations. | [Proof verdict](evidence/final-landing-proof/verdict.json) · [verifier stdout](evidence/final-landing-proof/verus.stdout) |

The [earlier failed run](evidence/canonical-landing-ci.txt) remains evidence for source `52663b8d34`, not for this revision.

## Scoped verification

- [Final scoped rerun](evidence/deploy-final-scoped.txt): format and strict Clippy passed; 56 dispatch tests and 25 production-proof CLI tests passed. Moon AST-grep, Dylint, and native Verus passed. [Live late-drift replay](evidence/late-drift-lxea57j5/) denied policy, payload, and Rust identity changes and required a fresh attempt after restoring inputs.

- [After the rustix update](evidence/patched-rustix-proof.txt): all 32 targeted tests passed (3 worker, 25 CLI, 4 verdict). Moon `:verus` ran the authenticated native verifier and reported 3 verified. [Raw proof](evidence/patched-rustix-ci/verdict.json).
- [Proof policy replay](evidence/policy-lane-repair.txt): scoped Clippy, format and comment gates passed. With unrelated lane artifacts seeded, the actual Moon release task passed on valid inputs and denied invalid inventory after successful aggregation. Live verifier attempts denied late policy, source and toolchain drift; restoring the inputs required a fresh attempt. This does not establish a successful production release.
- [Native and Kani](evidence/repaired-native-and-kani.txt): Verus 3, Flux 2, receipt Kani 2/2 covers, verdict Kani 4/4 covers. [Selector Kani](evidence/repaired-selector-and-analyzers.txt): 0/80 failures, 3/3 covers. [Registry fuzz](evidence/fuzz_proof_registry-policy-repair.txt) and [verdict fuzz](evidence/fuzz_verifier_verdict-policy-repair.txt): bounded ASan smoke runs exited 0 after 2,215,817 and 775,477 executions respectively.
- Independent [native proof](transcripts/015-NativeProofReview-policy-repair.md) and [release authority](transcripts/015-ReleaseAuthorityReview-policy-repair.md) reviews approved the six-file analyzer repair. The subsequent rustix pin is covered by the scoped Moon and behavior checks above, not by those reviews.

The pre-repair [assurance bundle](assurance-bundle.md) and its digest-bound reviews are historical snapshots. This report records the subsequent checks and supersedes their landing disposition, not their proof claims.
