# Production implementation

## Source Coverage Matrix

| Requirement | Source | Evidence |
| --- | --- | --- |
| R1 | crates/titania-lanes/src/proof_registry/audit.rs::matches_required_entry, crates/titania-lanes/src/production_proof/snapshot.rs::audit_and_pin | crates/titania-check/tests/production_proof_cli.rs::registry_wrong_role_denies_durably, crates/titania-check/tests/production_proof_cli.rs::moon_gate_release_denies_after_passing_aggregation |
| R2 | crates/titania-core/src/receipt/schema.rs::is_supported_receipt_schema_version, crates/titania-core/src/receipt/serde_support.rs::check_receipt_schema_version | crates/titania-core/tests/receipt_domain_properties.rs::prop_schema_gate_rejects_other_versions, crates/titania-core/tests/receipt_domain_invariants.rs::schema_gate_accepts_v2_envelope |
| R3 | crates/titania-lanes/src/production_proof/gate.rs::verify_snapshot, crates/titania-lanes/src/production_proof/gate.rs::confirm_tool, crates/titania-lanes/src/production_proof/gate.rs::confirm | .beads/tn-bd7y/verify-late-drift.py, crates/titania-check/tests/production_proof_cli.rs::stale_receipt_does_not_authorize |
| R4 | crates/titania-lanes/src/production_proof/worker.rs::adjudicate, crates/titania-lanes/src/production_proof/verdict.rs::decide, crates/titania-lanes/src/production_proof/gate.rs::publish | crates/titania-lanes/src/production_proof/worker/tests.rs::positive_frame_cannot_override_failed_or_timed_out_execution, crates/titania-check/tests/production_proof_cli.rs::tool_root_unset_denies_durably, crates/titania-lanes/tests/production_verdict.rs::incorrect_tool_identity_and_incomplete_results_are_denied |

Pinned verifier and copy of exact proof inputs, whole-crate JSON result, post-run live observations, durable verdict, uncached CI/release. Verifier success cannot override tool, status or custody denial.
