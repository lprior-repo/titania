**APPROVED — `tn-bd7y`, six-file AST/Dylint repair scope.** No scoped blockers.

- The receipt predicate still accepts exactly `u32` value `2`, and both the Verus harness and serde caller still use it. The new `schema.rs` digest matches the embedded lock, the recorded SHA-256, and the authenticated Moon attempt. The harness and tool pins are unchanged.
- The selector still requires an exact path and production authority. The Kani assertions preserve the same checks and symbolic inputs. `WholeCrate` is Serde-transparent, so `is-verifying-entire-crate` remains a JSON boolean and the acceptance conditions are unchanged.
- Both fuzz targets still assert agreement with their reference models. Registry round-trip and verdict duplicate-field checks remain intact.

The recorded scoped analyzer, native proof, Kani, fuzz, Clippy, test, and Moon release checks passed. No edits or reruns. Canonical dependency and generated-template failures remain outside this approval; no global readiness claim.
