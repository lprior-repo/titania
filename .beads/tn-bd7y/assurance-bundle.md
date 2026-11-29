# tn-bd7y production proof assurance

Code commits: `fa458c63e0` (enforcement) and `52663b8d34` (late drift and process-denial regressions).

## Requirement coverage

| Requirement | Contract clause | Proof/Test Evidence | Review evidence | Disposition |
| --- | --- | --- | --- | --- |
| R1 | Selected registered production proof enforced by CI and release | final-enforcement.txt (scoped Moon and 25 CLI tests); Kani selector, registry fuzz | proof-review.md; test-suite-review.md; black-hat-review.md | pass |
| R2 | Wire version 2 exactly; native must verify executable body | native traced Verus and Flux reports plus wrong-body rejections; Kani all-u32; serde property and v2 acceptance | proof-review.md; proof-to-rust-review.md | pass |
| R3 | Exact inputs, raw evidence and fresh native proof | final-enforcement.txt; late-drift-1cy_f82t raw evidence | proof-to-rust-review.md; test-suite-review.md | pass |
| R4 | Fail closed with actionable denial | final-enforcement.txt; native missing-tool CI denial; typed Kani; verdict parser fuzz | proof-review.md; black-hat-review.md | pass |

## Raw evidence and limits

- [Verification ledger](verification-ledger.jsonl), [source alignment](proof-test-source-alignment.md), [native proof evidence](proof-evidence.md), [final scoped execution](evidence/final-enforcement.txt). Original local `.log` files are archived verbatim as `.txt` for delivery; the R2 Kani receipt run is `evidence/kani-receipt.txt` (not a split stdout/stderr pair).
- [Final native CI attempt](evidence/final-ci/verdict.json) contains the PASS associated with attempt `wr6jJb` from `final-enforcement.txt`; its hash matches the archived input manifest.
- The trusted Linux x86-64 worker and its configured Rust toolchain are part of the boundary. A passing receipt is a witness for captured bytes, not permission to use a mutated checkout. It is never re-used as authorization.
- No behavior waivers. Negative test fixtures seed unrelated release-lane artifacts; this is not a production release or a full workspace CI pass. The pre-existing xattr advisory is separately tracked, not changed or waived.

## Findings disposition

| Finding | Reviewer skill | Disposition | Evidence |
| --- | --- | --- | --- |
| R4_UNSIGNED_ORACLE | proof-reviewer | fixed_with_evidence | evidence/fuzz_verifier_verdict-verified.txt, proof-review.md |
| R3_POST_LAUNCH_DRIFT | proof-reviewer | fixed_with_evidence | evidence/final-enforcement.txt, proof-to-rust-review.md |
| R3_FRESH_AFTER_DRIFT | test-reviewer | fixed_with_evidence | evidence/final-enforcement.txt, test-suite-review.md |
| R4_EXIT_PRECEDENCE | test-reviewer | fixed_with_evidence | evidence/final-enforcement.txt, test-suite-review.md |
| R1_WRONG_ROLE_ISOLATION | test-reviewer | fixed_with_evidence | evidence/final-enforcement.txt, test-suite-review.md |
| R4_OUTPUT_LIMIT_REASON | black-hat-reviewer | fixed_with_evidence | evidence/final-enforcement.txt, black-hat-review.md |

Earlier repair and residual evidence: [regression diff](regression-diff.md), [global readiness](global-readiness-report.md).
