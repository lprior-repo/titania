STATUS: APPROVED — R2 plan revision 3 only.

**Accepted lane IDs**
- `tn-bd7y.R2.verus.lane` — The reviewed pins now cover the harness and the Cargo-to-serde module chain. The plan requires cfg-parity review, gate denial on module redirection, and a real Verus failure on a wrong predicate body. The ghost-only Rust handoff is recorded in `dispatch/4-ghost-only-rust-owner.json`; its return is required before State 5 smoke.
- `tn-bd7y.R2.flux-rs.lane` — The required obligation checks `bool[schema_version == 2]` on the production body for unrestricted `u32`, without a trusted or external spec. It includes a wrong-body negative control.
- `tn-bd7y.R2.proptest.lane` — Both exact filters match existing tests. `prop_schema_gate_rejects_other_versions` exercises generated rejection; `schema_gate_accepts_v2_envelope` deterministically exercises Version 2 acceptance through production serde. The plan requires one matched test per command.
- `tn-bd7y.R2.kani.lane`, `tn-bd7y.R2.loom.lane`, `tn-bd7y.R2.cargo-fuzz.lane` — Prior acceptances stand.

**Rejected lanes:** none. **Remaining R2 plan blockers:** none. This approves the plan, not execution evidence. No files changed or checks run.
