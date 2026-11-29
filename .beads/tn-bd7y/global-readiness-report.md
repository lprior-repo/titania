# Global readiness — tn-bd7y

The initial forced canonical run failed on cold bootstrap/frozen dependencies and reported RUSTSEC-2026-0486 for rustix 1.1.4 (`evidence/initial-moon.txt`). The subsequent cold run passed canonical `:build` and `:verus` (`evidence/cold-moon.txt`). The final scoped proof and release checks passed (`evidence/final-enforcement.txt`); final workspace-wide readiness remains unverified. The advisory is unchanged and tracked separately as `tn-9jps`.
