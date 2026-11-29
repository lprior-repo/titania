# Global readiness — tn-bd7y

The initial forced canonical run failed on the cold bootstrap/frozen dependencies and reported RUSTSEC-2026-0486 as a warning for rustix 1.1.4 (raw output: `evidence/initial-moon.log`). The subsequent cold canonical run covered `:build` and `:verus` only; it repaired the observed dependency setup failure for that scope. Full Moon readiness and required executable proof are not established. The advisory is not changed or waived by this bead.
