# tn-bd7y: Phase 1 production-proof contract

- **R1 (scope)** — CI and the Phase 1 release gate must verify all selected obligations. Receipt schema is selected; registered KHI and smoke are classified separately and cannot satisfy it. Registry deletion, selected-entry omission, or invalid inventory blocks.
- **R2 (binding)** — The checked production receipt predicate returns true exactly for wire version 2 for every u32. The verifier must check the production executable body, not an assumed contract, shadow implementation, or unrelated proof.
- **R3 (freshness)** — Evidence used to authorize Phase 1 must come from a complete successful verifier execution against the same identifiable registry, policy, proof, production and tool inputs. Input changes or mismatches block; a new run must reverify. Persist raw stdout and stderr, command, working directory, tool identity, exit status and input identity.
- **R4 (denial)** — Missing verifier, unsuccessful, timeout, skipped, zero verified, unproven or weak/source-only evidence never authorizes Phase 1 shipping. Do not read locally supplied PASS receipts as authority; report the reason.

Phase 1 shipping is Titania’s canonical Moon release gate. General-purpose v1 aggregation remains a lane report, not a Phase 1 shipping authorization by itself. Canonical `moon ci` runs the same selected control. No commit, sync or publishing.
