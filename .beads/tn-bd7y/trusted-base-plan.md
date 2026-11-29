# Trusted boundary

Trusted: reviewed gate/harness/production bytes and official pinned Verus, Z3, vstd/proc-macro payloads, trusted worker OS and Rustup with Verus's recorded Rust 1.95.0 x86_64 sysroot. The Verus archive SHA-256 and concrete payload list are in `proof-strategy.md`; insist on tool pins before launch and version in the structured verdict. No assume, trusted solver axiom, body erasure, runtime behavior switch, or behavior waiver. Ghost-only activation must not select a different body. Do not promote assumed KHI/source-linked checks.
