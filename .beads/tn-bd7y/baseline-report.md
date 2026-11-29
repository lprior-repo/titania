# Baseline — tn-bd7y

Workdir: `/home/lewis/src/titania-phase1-proof-gate`; base `1db147e` plus existing local bootstrap and inventory changes. Prior targeted canonical command: `printf '%s\n' Cargo.lock contracts/proof_obligations.yaml | CARGO_HOME="$cold_home" moon ci --stdin --downstream none --concurrency 2 --summary minimal :build :verus`. The temporary Cargo home started empty. Moon 2.2.4; Verus 0.2026.05.05.d03e906; exit 0. Cargo.lock SHA-256 before and after: `83f35670ffe6829a53a3ca8a6a1285b94c163a43460d69f29e2e4bd2924baa0c`.

Raw output: `evidence/cold-moon.log`. The inventory test passed and three Verus inputs respectively reported 3, 1, and 3 verified with 0 errors. Receipt-schema and KHI runs rely on assumed specifications; that output is not executable production verification. No release proof eligibility is established.
