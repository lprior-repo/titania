# Proof artifact implementation

- R2: Verus and Flux import the ordinary production receipt schema module and check its executable predicate. Ghost annotations do not change its runtime body.
- R1/R2/R4: Kani harnesses call the real selector, receipt predicate, and typed decision. Covers witness reachability only.
- R1/R4: safe libFuzzer targets compare inventory and verdict semantics with separate reference models; the inventory also checks canonical round trip. A shared numeric lexer primitive is confined to opaque verdict metadata.
- Runtime evidence: Linux x86-64 official Verus engine and Rust identities pinned. The same release authority runs under the uncached Moon CI lane.
- Native artifact checks, bounded commands, and behavioral observations are indexed in proof-evidence.md. No equivalence claim about the entire receipt parser or gate workflow.
