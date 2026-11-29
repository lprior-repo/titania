**STATUS: APPROVED — tn-bd7y, State 4 revision 3, R1/R3/R4 only.** No prior blockers remain.

| Requirement | Accepted lane IDs |
|---|---|
| R1 | `tn-bd7y.R1.verus.lane`, `tn-bd7y.R1.kani.lane`, `tn-bd7y.R1.flux-rs.lane`, `tn-bd7y.R1.proptest.lane`, `tn-bd7y.R1.loom.lane`, `tn-bd7y.R1.cargo-fuzz.lane` |
| R3 | `tn-bd7y.R3.verus.lane`, `tn-bd7y.R3.kani.lane`, `tn-bd7y.R3.flux-rs.lane`, `tn-bd7y.R3.proptest.lane`, `tn-bd7y.R3.loom.lane`, `tn-bd7y.R3.cargo-fuzz.lane` |
| R4 | `tn-bd7y.R4.verus.lane`, `tn-bd7y.R4.kani.lane`, `tn-bd7y.R4.flux-rs.lane`, `tn-bd7y.R4.proptest.lane`, `tn-bd7y.R4.loom.lane`, `tn-bd7y.R4.cargo-fuzz.lane` |

**Rejected lane IDs:** None. Acceptance includes the documented `not_applicable` decisions.

- **R1:** Registered paths are confined before access. The graph test, unaffected `moon ci :verus` witness, and actual `moon run :gate-release` failure after successful aggregation are separate obligations. Kani uses the two real authorities and symbolic one-byte path substitutions, complemented by prefix/suffix behavior cases.
- **R3:** The runner embeds the reviewed lock; the plan names the captured inputs and rechecks the workspace, configured verifier payloads, Rustup executable, and selected sysroot/compiler identity before success. Standard worker Rustup and sysroot trust is explicit.
- **R4:** The 30-second deadline, 1 MiB per-stream cap, group-wide KILL, and retained reaped status address timeout evidence loss. Kani checks timeout and identity mismatch independently of a positive result, and the fuzz oracle now rejects duplicate JSON fields and extra frames.

Read-only plan review. No artifacts changed; no builds, tests, or verifiers run.
