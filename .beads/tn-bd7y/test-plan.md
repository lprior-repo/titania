# Behavior plan — amended execution mapping

## Proof/Refinement Coverage Matrix

| Requirement | Given | When | Then |
| --- | --- | --- | --- |
| R1 | Receipt registered as production and KHI retains its own row | CI sees unrelated input; release aggregation succeeds; or receipt role alone changes | Fresh proof runs on CI; valid release passes, invalid release denies; wrong role names missing selected receipt exactly |
| R2 | Production receipt envelope with a generated non-v2 version or valid v2 | Deserialize via production serde | Reject non-v2; deterministic envelope accepted for v2; native verifier separately checks actual predicate |
| R3 | Authentic PASS and private snapshot of live inputs | Pinned native verifier starts, then policy or tool changes, or Rust probe changes; restore inputs and repeat | Native proof completes in all cases; three durable denials and a separate new digest-bound PASS |
| R4 | Valid-looking JSON and nonzero, timed-out or capped worker; malformed and incomplete JSON | Adjudicate real process observation and decoder cases | Exact failed/timeout/limit reasons; positive frame cannot mask failure; timed out wins over cap |

R3 supplements CLI tests with `python3 .beads/tn-bd7y/verify-late-drift.py "$PWD" "$PWD/target/debug/titania-check" "$TITANIA_VERUS_ROOT" /cache/cargo-shared/bin/rustup`; the launcher callback fires after staging and before native execution, and the live Rust identity changes only at re-probe. R4 supplements CLI tests with `cargo test --frozen -p titania-lanes --lib production_proof::worker::tests` and the verdict integration target. Original planned rows are retained as reviewed history.
