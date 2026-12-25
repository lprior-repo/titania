# Titania-Check v1 Specification

> **Status: BUILDABLE CONTRACT** — Moon 2026
> **Moon is non-negotiable:** MOON CI/CD is the absolute foundation for all of this work.
> Every v1 lane is specified as a typed Rust check that Moon orchestrates.
> Companion: [`VISION.md`](./VISION.md) (the grand ambition)
>
> This document is the implementation contract. Every type is defined here.
> If a type, file format, lane, rule, or public behavior is referenced, this
> document must define it directly.

---

## 1. Product Statement

Titania-check is the typed Rust quality layer for Moon CI/CD. Moon is the
absolute foundation: Titania-check exists to give Moon CI/CD typed, auditable
Rust quality lanes instead of bash-in-YAML log soup. It enforces the
`strict-ai` coding standard via typed lanes, structured findings, and a
reproducible `QualityReceipt`. Distribution is a single binary plus a
co-located dylint library, orchestrated by Moon's task graph.

Titania is Rust tooling only. It judges Rust/Cargo workspaces and Rust-focused
Moon pipelines; it is not a polyglot QA framework. That constraint is a product
feature: Rust gives AI-assisted development a hard compiler, strict ownership
model, rich lint ecosystem, typed errors, newtype discipline, and a path to
deeper verification through Kani, Flux, Verus, Miri, Loom, fuzzing, and related
tools.

**Binary name:** `titania-check`
**Config directory:** `.titania/`
**Crate prefix:** `titania-*`
**Env var prefix:** `TITANIA_*`

**What v1 proves:** the code conforms to strict structural and style rules,
compiles cleanly, passes tests, and has a clean supply chain.

**What v1 does NOT prove:** panic-freedom (v1.5), type invariants (v2.0),
functional correctness (v2.5). These are the verification batches — see
[`VISION.md`](./VISION.md) §4 and §14 below.

---

## 2. Scope

### In scope for v1

- Moon CI/CD as orchestration substrate (required dependency)
- Rust/Cargo workspaces as the only judged source domain
- Single binary `titania-check` (CLI + lane runners + aggregator + doctor + explain)
- Co-located dylint dynamic library for type-aware lint scans
- ast-grep embedded as Rust dependency for structural rules
- Built-in cargo lanes: `fmt`, `compile`, `clippy`, `test`
- `cargo-deny` for supply chain (advisories, licenses, bans, sources, dupes)
- `panic-scan` lane (clean compatibility artifact; Rust panic policy is Dylint-owned)
- `policy-scan` lane (TOML/env bypass detection)
- `strict-ai` policy as the only profile
- 3 scope tiers: `edit`, `prepush`, `release`
- `QualityReceipt` with 4 digests (source, lock, policy, toolchain)
- `cargo generate titania/template` for workspace adoption
- Cross-platform (Unix + Windows)

### Out of scope for v1 (deferred)

See §14 for the full deferred roadmap. Summary:

- Formal verification: Kani, Flux, Verus
- Mutation testing: cargo-mutants (v1.5)
- Supply chain depth: cargo-vet, cargo-geiger, cargo-machete, cargo-audit
- Concurrency testing: Shuttle, Loom
- Allocation-scan (requires "critical module" definition — deferred)
- Anti-circular meta-policy enforcement
- Init wizard (use `cargo generate` template)
- Multiple policy profiles (`strict-critical-rust` is future direction, not specified)
- Non-Rust language policy engines or polyglot CI quality gates
- Persistent Receipt ledger

---

## 3. Architecture Overview

```
┌──────────────────────────────────────────────────────────┐
│  Moon CI/CD                                               │
│  (.moon/tasks/all.yml — lane DAG, composites)            │
│                                                           │
│  ┌───────────────┐  ┌───────────────┐  ┌──────────────┐  │
│  │ titania-check  │  │ titania-check  │  │ titania-check│  │
│  │ run-lane fmt   │  │ run-lane clippy│  │ aggregate    │  │
│  └───────┬───────┘  └───────┬───────┘  └──────┬───────┘  │
│          │                  │                  │          │
│          ▼                  ▼                  ▼          │
│  .titania/out/<scope>/<lane>.json  (typed findings)      │
│          │                  │                  │          │
│          └──────────────────┼──────────────────┘          │
│                            ▼                             │
│                     Report + Receipt                     │
└──────────────────────────────────────────────────────────┘

titania-check binary:
  ├── CLI dispatcher (check, run-lane, aggregate, doctor, explain)
  ├── Lane runners (cargo/clippy/cargo-deny/dylint plus embedded/native analyzers)
  ├── ast-grep rules (embedded via include_str!)
  ├── Policy loader (strict-ai defaults + file overrides)
  ├── Digest computation (source, lock, policy, toolchain)
  ├── Report/Receipt serialization (versioned JSON)
  ├── Finding normalizer (clippy/deny output → typed Findings)
  └── Doctor (tool presence + version checks)

titania-dylint library (separate .so/.dylib/.dll, co-located):
  ├── BYPASS_PUB_ALLOW lint
  ├── BYPASS_REQUIRED_LINT_WEAKENING lint
  ├── BYPASS_ATTR_CONTEXT lint
  ├── BYPASS_INTERNAL_UNSTABLE lint
  ├── BYPASS_INTERNAL_UNSAFE lint
  ├── FUNC_* functional Rust policy lints
  └── HOLZMAN_PANIC_* panic-surface Rust policy lints

Crate DAG (dependency graph):
  titania-check (bin)
    ├── titania-aggregate
    │     └── titania-core
    ├── titania-lanes
    │     ├── titania-core
    │     └── titania-policy
    ├── titania-output
    │     └── titania-core
    ├── titania-policy
    │     └── titania-core
    └── titania-core (no internal deps)
```

---

## 4. The Lane DAG

### Lane enum

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lane {
    Fmt,
    Compile,
    Clippy,
    AstGrep,
    Dylint,
    PanicScan,
    PolicyScan,
    Test,
    Deny,
    Build,
}
```

### Lanes

| Lane | Tool | Scope | Depends on compile? | What it rejects |
|---|---|---|---|---|
| `Fmt` | `cargo fmt --check` | edit | No | formatting drift |
| `Compile` | `cargo check --workspace --frozen` | edit | — | compile errors, denied rustc lints |
| `Clippy` | `cargo clippy --workspace --lib --bins --frozen` with `-F` | edit | Yes | denied clippy lints |
| `AstGrep` | embedded ast-grep-core | edit | No | structural rule violations, bypass attribute presence, architecture import violations |
| `Dylint` | `cargo dylint titania` (loads libtitania_dylint) | edit | No | type-aware bypass, `FUNC_*`, and `HOLZMAN_PANIC_*` violations |
| `PanicScan` | compatibility artifact | edit | No | none; Dylint owns Rust panic policy |
| `PolicyScan` | titania-check native (TOML + env scanner) | edit | No | Cargo.toml `[lints]` weakening, `.cargo/config.toml` overrides, env var violations |
| `Test` | `cargo test --workspace --frozen -- --test-threads=1` | prepush | Yes | failing tests |
| `Deny` | `cargo deny check` | prepush | No | advisories, licenses, bans, sources, dupes |
| `Build` | `cargo build --workspace --release --frozen` | release | Yes | release build failure |

### Scopes (composite gates)

```
edit     = Fmt + Compile + Clippy + AstGrep + Dylint + PanicScan + PolicyScan
prepush  = edit + Test + Deny
release  = prepush + Build
```

### GateScope enum

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum GateScope {
    Edit,
    Prepush,
    Release,
    // Future (v1.5+): Full, Deep — not constructible in v1.
    // #[non_exhaustive] ensures forward compatibility: external
    // consumers cannot exhaustively match without a default arm.
}
```

**Forward compatibility:** `#[non_exhaustive]` is applied so that v1.5 can add
`Full` and v2.5 can add `Deep` without breaking downstream match expressions.
v1 constructors only produce `Edit`, `Prepush`, `Release`.

### Skip rules

- Lanes marked "Depends on compile?" skip with `SkipReason::PriorCompilationFailure`
  if `Compile` fails.
- All other lanes run regardless.
- `AstGrep`, `Dylint`, `PanicScan`, `PolicyScan` run on source/config files
  regardless of compilation status.

### Execution model

Each lane is a Moon task. Moon handles:
- Parallel execution of independent lanes
- Per-lane `CARGO_TARGET_DIR` isolation (breaks cargo lock contention)
- 3-layer caching (sccache + bazel-remote + Cargo)
- Affected-file detection (`moon ci` skips lanes whose inputs are unchanged)
- CI integration via Moon itself: CI runs `moon ci` (equivalently, the
  `gate-*` composite tasks for a single scope). The lane artifacts under
  `.titania/out/` and the aggregate Report are the CI evidence; the hosting
  environment retains them as build artifacts. No CI-vendor-specific
  mechanism is part of this contract.

**sccache requirement:** sccache is **strongly recommended** but not hard-required.
Without sccache, per-lane `CARGO_TARGET_DIR` means each cargo-invoking lane
recompiles from scratch. With sccache, the first lane populates the cache and
subsequent lanes hit it. `titania-check doctor` reports sccache availability.

---

## 5. Enforcement Layers

The strict-ai standard is enforced by multiple layers, each catching what the
previous cannot:

| Layer | Tool | Catches | Cannot catch |
|---|---|---|---|
| 0 | `cargo fmt --check` | formatting drift | — |
| 1 | `cargo check` + rustc lints | compile errors, `unsafe_code=forbid` | — |
| 2 | `cargo clippy` with `-F` critical lints | unwrap/expect/panic/todo/indexing/arithmetic | third-party panics, macro-expanded panics |
| 3 | ast-grep catalog + native detectors (embedded) | structural patterns, bypass attributes, architecture imports | type-aware context |
| 4 | `dylint` library | type-aware bypass detection plus Rust `FUNC_*` and `HOLZMAN_PANIC_*` policy | — |
| 5 | `panic-scan` compatibility artifact | clean evidence for legacy reports; Rust panic policy is Dylint-owned | — |
| 6 | `policy-scan` (native) | Cargo.toml `[lints]` weakening, `.cargo/config.toml` overrides, env violations | — |
| 7 | `cargo test` | behavior failures | missing tests |
| 8 | `cargo deny check` | supply chain violations | unknown vulnerabilities |
| 9 | `cargo build --release` | release-mode build failures | runtime behavior |

### Finding normalization

External tools (clippy, cargo-deny) produce their own output formats. Titania
normalizes their output into typed `Finding` values:

| Source tool | Rule ID prefix | Example rule ID | How findings are produced |
|---|---|---|---|
| clippy | `CLIPPY_*` | `CLIPPY_UNWRAP_USED`, `CLIPPY_INDEXING_SLICING` | Parse `--message-format=json`, map `clippy::` lint name to uppercase rule ID |
| rustc / rustdoc (via cargo clippy) | `RUSTC_*`, `RUSTDOC_*` | `RUSTC_DEAD_CODE`, `RUSTC_E0308`, `RUSTC_ERROR`, `RUSTDOC_BARE_URLS` | Same JSON stream; non-clippy lint names and compile error codes map to uppercase rule IDs; unrecognized codes map to `RUSTC_UNKNOWN`; diagnostics without a code at error level map to `RUSTC_ERROR`; malformed JSON lines add a `CLIPPY_MALFORMED_OUTPUT` finding |
| cargo-deny | `DENY_*` | `DENY_ADVISORY`, `DENY_LICENSE`, `DENY_BANNED_CRATE`, `DENY_WILDCARD_DEPENDENCY`, `DENY_MALFORMED_OUTPUT` | Parse cargo-deny JSON output, map `fields.code` to rule ID; `warning` severity is informational; unmapped codes are `DENY_UNKNOWN`; malformed JSON lines add `DENY_MALFORMED_OUTPUT` |
| ast-grep | (as defined in §6) | `BOUNDED_EXECUTION_UNBOUNDED_LOOP`, `BYPASS_ALLOW_ATTR` | Native detectors construct typed findings directly; no external ast-grep process or JSON output is involved |
| dylint | (as defined in §7) | `BYPASS_PUB_ALLOW`, `FUNC_UNWRAP_USED`, `HOLZMAN_PANIC_ASSERT` | Parse Dylint/rustc diagnostics and construct typed findings |
| panic-scan | compatibility artifact | — | Emit clean evidence; no Rust text policy scan |
| policy-scan | `BYPASS_*` | `BYPASS_CARGO_LINTS_WEAKENING` | Native scan, construct Finding per violation |

---

## 6. ast-grep Rule Catalog

The rule catalog is embedded in the binary via `include_str!("rules/*.yml")`.
The YAML files are the catalog of record: each file lists the rule IDs the
lane enables, grouped by family. Rule semantics are implemented by native
detectors in `titania-lanes` — an ast-grep-core engine for the structural
and bypass rules, and native source detectors for the architecture rules —
which construct typed `Finding` values directly. Every rule ID, construct
description, effect, and repair hint in this section is normative: an
implementation must produce a finding for exactly the constructs specified
here, and the catalog's pattern text is the reference description of each
construct. A catalog ID with no corresponding detector, or a detector with
no catalog ID, is a lane configuration error and the lane fails closed.
Each rule produces a `Finding` with `FindingEffect::Reject` unless noted.

### Structural rules (functional-style enforcement)

| Rule ID | Pattern | Effect | RepairHint |
|---|---|---|---|
| `BOUNDED_EXECUTION_UNBOUNDED_LOOP` | `loop { ... }` or `while $COND` (excluding `while let`) in production source without a named bound | Reject | `RequiresHumanReview` |
| `BOUNDED_EXECUTION_UNBOUNDED_ITERATOR` | `repeat` / `repeat_with` / `successors` / `from_fn` / `.cycle()` in production source without a named bound | Reject | `RequiresHumanReview` |
| `FUNC_NESTING_DEPTH` | Nesting depth > 2 (AST depth measurement) | Reject | `FlattenNesting` |
| `FUNC_RESULT_STRING` | `Result<$T, String>` type annotation | Reject | `RequiresHumanReview` |
| `FUNC_RECURSION_DIRECT` | Function calls itself by name | Reject | `RequiresHumanReview` |
| `FUNC_PRINT_STDOUT` | `print!` or `println!` in production source | Reject | `RequiresHumanReview` |
| `FUNC_PRINT_STDERR` | `eprint!` or `eprintln!` in production source | Reject | `RequiresHumanReview` |
| `FUNC_UNWRAP_OR` | `.unwrap_or($X)` / `.unwrap_or_default()` / `.unwrap_or_else($F)` | Reject | `RequiresHumanReview` |
| `FUNC_WILDCARD_IMPORT` | `use $PATH::*;` | Informational | — |

Bounded iteration is permitted regardless of `for` syntax: a `for` loop over
finite input that propagates failures with `?`, and a `while let` loop bounded
by `Option`/iterator exhaustion, are both clean. Syntax never establishes
boundedness — an unbounded retry spelled as iterator combinators is rejected
by `BOUNDED_EXECUTION_UNBOUNDED_ITERATOR` under the same bound policy.

All structural rules exclude `tests/`, `benches/`, `examples/`, `build.rs`.

### Bypass detection rules (attribute presence)

| Rule ID | Pattern | Effect |
|---|---|---|
| `BYPASS_ALLOW_ATTR` | `#[allow($LINT)]` on any item | Reject |
| `BYPASS_EXPECT_ATTR` | `#[expect($LINT)]` on any item | Reject |
| `BYPASS_CFG_ATTR_ALLOW` | `cfg_attr($COND, allow($LINT))` | Reject |
| `BYPASS_CRATE_ALLOW` | `#![allow($LINT)]` at crate level | Reject |
| `BYPASS_CRATE_EXPECT` | `#![expect($LINT)]` at crate level | Reject |
| `BYPASS_INLINE_SUPPRESSION` | `// ast-grep-ignore` or `// sg-ignore` | Reject |
| `BYPASS_GENERATED_INCLUDE` | `include!(concat!(env!("OUT_DIR"), $PATH))` | Reject |

### Architecture import rules

| Rule ID | Pattern | Effect | Notes |
|---|---|---|---|
| `ARCHITECTURE_IMPORT_CORE_INFRA` | `use tokio::*` / `use axum::*` / `use sqlx::*` / `use reqwest::*` in `core/` or `domain/` | Reject | Core must not import infrastructure |
| `ARCHITECTURE_IMPORT_CORE_FS` | `use std::fs::*` / `use std::env::*` / `use std::net::*` in `core/` or `domain/` | Reject | Core must not do direct I/O |
| `ARCHITECTURE_IMPORT_CORE_TIME` | `use std::time::SystemTime` / `use std::time::Instant` in `core/` or `domain/` | Reject | Core must not read wall clock |
| `ARCHITECTURE_IMPORT_CORE_RANDOM` | `use rand::thread_rng` in `core/` or `domain/` | Reject | Core must not use entropy source |
| `ARCHITECTURE_IMPORT_CORE_PROCESS` | `use std::process::*` in `core/` or `domain/` | Reject | Core must not spawn processes |
| `ARCHITECTURE_EFFECT_CORE_ASYNC` | `async fn` / `.await` / `tokio::spawn` in `core/` or `domain/` | Reject | Core must stay synchronous |
| `ARCHITECTURE_EFFECT_CORE_STATE` | `static mut` / `Mutex` / `RefCell` / `thread::spawn` in `core/` or `domain/` | Reject | Core must not use ambient mutable state |

Architecture rules check file path prefix: if the file is under `core/`,
`domain/`, or a crate named `*-core` / `*-domain`, the rules apply.
Every rule also matches fully-qualified paths with no `use` import
(`std::fs::read_to_string`, `tokio::spawn`), `as`-aliased imports, and
macro bodies (scanned as code text); comment and string mentions never
fire. `std::sync::LazyLock` memoization over frozen compile-time input
and `include_str!` of frozen files are explicitly allowed.

---

## 7. dylint Rule Catalog

The dylint library (`libtitania_dylint`) contains type-aware lints that ast-grep
cannot express. These run via `cargo dylint titania` which loads the library
into the clippy driver process.

| Rule ID | What it detects | Why dylint (not ast-grep) |
|---|---|---|
| `BYPASS_PUB_ALLOW` | `#[allow(...)]` on `pub` items specifically (not `pub(crate)`) | Needs scope/visibility resolution |
| `BYPASS_REQUIRED_LINT_WEAKENING` | `#![allow(...)]` of lints that are in the required set | Needs knowledge of which lints are required |
| `BYPASS_ATTR_CONTEXT` | `#[allow]` on public items introduced by proc-macro expansion rather than hand-written source | Needs macro expansion context plus visibility resolution |
| `BYPASS_INTERNAL_UNSTABLE` | `#[allow_internal_unstable]` | Rare but critical escape hatch |
| `BYPASS_INTERNAL_UNSAFE` | `#[allow_internal_unsafe]` | Rare but critical escape hatch |

### dylint loading specification

dylint libraries are loaded by the clippy driver. Titania configures this via
`Cargo.toml`:

```toml
# In the checked-in workspace Cargo.toml:
[workspace.metadata.dylint]
libraries = [
    { path = "crates/titania-dylint" },
]
```

**Path resolution algorithm:**
1. If `TITANIA_DYLINT_LIB` env var is set, use that path directly.
2. If `[workspace.metadata.dylint]` is configured, `cargo dylint titania` uses it.
3. If neither, titania-check searches for `libtitania_dylint` in the same
   directory as the `titania-check` binary.

**Failure mode:** if the library is missing or has an ABI mismatch (wrong rustc
version), the dylint lane fails with `LaneFailure::InfraFailure` containing the
error message. The Report records this as a lane failure, not a silent skip.

**Cross-platform distribution:** `cargo-binstall` ships per-target packages:
- Linux: `libtitania_dylint.so`
- macOS: `libtitania_dylint.dylib`
- Windows: `titania_dylint.dll`

**ABI compatibility:** the dylint library must be compiled against the same
rustc internals version as the active toolchain. `titania-check doctor` verifies
compatibility and reports mismatches.

---

## 8. Policy-Scan Lane (TOML + env bypass detection)

These rules run as native Rust code in `titania-check` (not ast-grep or dylint)
because they scan TOML files and environment variables, not Rust source.

### Non-Rust bypass detection rules

| Rule ID | Target | Effect | Notes |
|---|---|---|---|
| `BYPASS_CARGO_LINTS_WEAKENING` | `Cargo.toml` `[lints]` sections | Reject | Detects lowering of required lints |
| `BYPASS_CARGO_CONFIG_WRAPPER` | `.cargo/config.toml` `rustc-wrapper` | Reject | Must be absent or `sccache` |
| `BYPASS_CARGO_CONFIG_FLAGS` | `.cargo/config.toml` `rustflags` | Reject | Must match policy-allowed flags |
| `BYPASS_CARGO_CONFIG_PARSE_ERROR` | `.cargo/config` or `.cargo/config.toml` malformed TOML | Reject | A checked-in config must parse before policy evaluation |
| `BYPASS_CARGO_CONFIG_READ_ERROR` | `.cargo/config` or `.cargo/config.toml` unreadable | Reject | A checked-in config must be readable before policy evaluation |
| `BYPASS_ENV_RUSTFLAGS` | `$RUSTFLAGS` / `$CARGO_ENCODED_RUSTFLAGS` | Reject | Unexpected values at runtime |
| `BYPASS_ENV_RUSTC_WRAPPER` | `$RUSTC_WRAPPER` / `$RUSTC_WORKSPACE_WRAPPER` | Reject | Must be absent or `sccache` |
| `BYPASS_ENV_CARGO_HOME` | `$CARGO_HOME` | Reject | Must equal the controlled `<target>/.titania/hermetic/cargo-home` directory |
| `BYPASS_ENV_RUSTUP_HOME` | `$RUSTUP_HOME` | Reject | Must equal the controlled `<target>/.titania/hermetic/rustup-home` directory |
| `BYPASS_ENV_RUSTC_BOOTSTRAP` | `$RUSTC_BOOTSTRAP` set | Reject | Always a violation |

---

## 9. The strict-ai Policy

The policy is the single source of truth for what "strict Rust" means. It is
embedded as defaults in the titania-check binary and overridable only via
checked-in policy files.

### 9.1 Cargo.toml `[workspace.lints]`

The strict-ai profile mandates the **complete** workspace-lint table below.
Member crates inherit it with `[lints] workspace = true;`. This table is the
single source of truth for what "strict Rust" means in a strict-ai consumer
workspace; overrides require an entry in `.titania/profiles/strict-ai/policy.toml`
per §9.7 and surface in `policy_digest` per §9.9.

**Rationale:** `pedantic`/`nursery`/`cargo`/`multiple_crate_versions` are
denied (not allowed) because the spec's whole product thesis is that AI
hallucinations on style and dependency hygiene are exactly the signals we want
to surface as typed findings; softening these makes the gate weaker than the
product warrants. `unreachable_pub = "deny"` forces explicit visibility on every
public item. `float_arithmetic = "deny"` is qualified by §9.13 for the
SIMD/numeric carve-out.

```toml
[workspace.lints.rust]
warnings = { level = "deny", priority = -1 }
future_incompatible = { level = "deny", priority = -1 }
rust_2018_idioms = { level = "deny", priority = -1 }

unsafe_code = "forbid"
unsafe_op_in_unsafe_fn = "deny"

unused_must_use = "deny"
unused_results = "deny"
let_underscore_drop = "deny"

elided_lifetimes_in_paths = "deny"
explicit_outlives_requirements = "deny"
missing_debug_implementations = "deny"
missing_docs = "deny"
unreachable_pub = "deny"

trivial_casts = "deny"
trivial_numeric_casts = "deny"
variant_size_differences = "deny"
unused_extern_crates = "deny"
unused_import_braces = "deny"
keyword_idents_2024 = "deny"

[workspace.lints.rustdoc]
broken_intra_doc_links = "deny"
bare_urls = "deny"
private_intra_doc_links = "deny"
invalid_codeblock_attributes = "deny"
missing_crate_level_docs = "deny"

[workspace.lints.clippy]
all = { level = "deny", priority = -1 }
cargo = { level = "deny", priority = -1 }
pedantic = { level = "deny", priority = -1 }
nursery = { level = "deny", priority = -1 }

# Escape-hatch discipline.
allow_attributes = "deny"
allow_attributes_without_reason = "deny"

# Panic-free / placeholder-free production.
unwrap_used = "deny"
expect_used = "deny"
unwrap_in_result = "deny"
panic = "deny"
panic_in_result_fn = "deny"
todo = "deny"
unimplemented = "deny"
unreachable = "deny"
dbg_macro = "deny"
print_stdout = "deny"
print_stderr = "deny"

# Indexing, slicing, casts, and arithmetic.
indexing_slicing = "deny"
string_slice = "deny"
get_unwrap = "deny"
arithmetic_side_effects = "deny"
as_conversions = "deny"
cast_possible_truncation = "deny"
cast_possible_wrap = "deny"
cast_sign_loss = "deny"
cast_precision_loss = "deny"
integer_division = "deny"
integer_division_remainder_used = "deny"
modulo_arithmetic = "deny"

# See §9.13 for the SIMD/numeric carve-out.
float_arithmetic = "deny"

# Error and API discipline.
result_large_err = "deny"
result_unit_err = "deny"
map_err_ignore = "deny"
missing_errors_doc = "deny"
missing_panics_doc = "deny"
missing_safety_doc = "deny"
large_enum_variant = "deny"

# Complexity and reviewability.
cognitive_complexity = "deny"
too_many_arguments = "deny"
too_many_lines = "deny"
type_complexity = "deny"
excessive_nesting = "deny"

# Async and concurrency.
await_holding_lock = "deny"
await_holding_refcell_ref = "deny"
future_not_send = "deny"
large_futures = "deny"

# Policy-driven config from clippy.toml (§9.3).
disallowed_methods = "deny"
disallowed_macros = "deny"
disallowed_types = "deny"
disallowed_fields = "deny"

# Manifest/dependency hygiene (subset of clippy::cargo, repeated for clarity).
multiple_crate_versions = "deny"
wildcard_dependencies = "deny"
negative_feature_names = "deny"
redundant_feature_names = "deny"
```

In every workspace member crate, the inheritance directive is mandatory:

```toml
[lints]
workspace = true
```

Lint *levels* can live in code attributes, command flags, or Cargo's lint tables;
`clippy.toml` (see §9.3) is reserved for configurable lint *options* such as
thresholds and disallowed methods/types/macros. Clippy documents `.clippy.toml`
support as `unstable`, so a pinned `rust-toolchain.toml` is part of the
strict-ai hermeticity posture (§9.5).

### 9.2 Clippy critical lints via `-F` / `-D` flags

The flag set below is the canonical command-line invocation of the strict-ai
policy. It is what every CI gate (§9.10), every pre-push hook, and every
local `--scope prepush` run emits. The `-F` (forbid) and `-D` (deny) flags
mirror the workspace-lint table in §9.1 — when a lint is denied in the table,
the corresponding `-D clippy::<name>` flag below is also set, so a future
editor that forgets the `[lints] workspace = true` inheritance still fails
the gate.

**Cargo invocation shape (matches §9.10 step 2 verbatim):**

```bash
cargo clippy --workspace --lib --bins --examples --frozen -- \
  -D warnings \
  -D unsafe_code \
  -D clippy::all \
  -D clippy::cargo \
  -D clippy::pedantic \
  -D clippy::nursery \
  -D clippy::unwrap_used \
  -D clippy::expect_used \
  -D clippy::unwrap_in_result \
  -D clippy::panic \
  -D clippy::panic_in_result_fn \
  -D clippy::todo \
  -D clippy::unimplemented \
  -D clippy::unreachable \
  -D clippy::dbg_macro \
  -D clippy::print_stdout \
  -D clippy::print_stderr \
  -D clippy::indexing_slicing \
  -D clippy::string_slice \
  -D clippy::get_unwrap \
  -D clippy::arithmetic_side_effects \
  -D clippy::as_conversions \
  -D clippy::integer_division \
  -D clippy::integer_division_remainder_used \
  -D clippy::let_underscore_must_use \
  -D clippy::await_holding_lock \
  -D clippy::future_not_send \
  -D clippy::large_futures \
  -D clippy::allow_attributes \
  -D clippy::allow_attributes_without_reason \
  -D clippy::disallowed_methods \
  -D clippy::disallowed_macros \
  -D clippy::disallowed_types \
  -D clippy::disallowed_fields
```

`--examples` is included because examples are first-class user-visible Rust
and ship with the workspace; `--tests` and `--benches` are deliberately
excluded by the source-only gate (§9.10 step 2) so test implementation style
does not block the gate. All other cargo invocations in the project use
`--frozen` (not `--locked`); see §9.5.

### 9.3 clippy.toml

The `clippy.toml` file lives at the workspace root and is the single source
of truth for *configurable* lint options: thresholds, disallowed methods,
disallowed macros, disallowed types, and `await-holding-invalid-types`. The
file content below is the strict-ai default. Clippy documents `.clippy.toml`
support as `unstable`, so a pinned `rust-toolchain.toml` is part of the
hermeticity posture (§9.5).

**Rationale notes:**

- `check-private-items = true` extends the gate to non-public API. Every
  internal helper is held to the same standard.
- `allow-dbg-in-tests = false` etc. keep tests honest — the gate is
  source/test-blind by default in §9.10, so these flags exist for projects
  that *do* run strict Clippy over `--all-targets`.
- `disallowed-types` bans `LinkedList`, `Rc`, `RefCell`, `Mutex`, `RwLock`
  globally. These structures usually signal non-auditable ownership or
  bad hot-path layout; they are not blanket wrong, but they require
  explicit domain justification. If a consumer workspace needs them,
  the `[architecture]` section of `policy.toml` (§9.7) can narrow the ban.

```toml
# Keep Clippy strict even for private APIs.
check-private-items = true
avoid-breaking-exported-api = false

# Reviewability thresholds.
cognitive-complexity-threshold = 8
excessive-nesting-threshold = 2
too-many-arguments-threshold = 5
too-many-lines-threshold = 60
type-complexity-threshold = 120
single-char-binding-names-threshold = 2
max-fn-params-bools = 1

# Layout / allocation / async thresholds.
enum-variant-size-threshold = 128
large-error-threshold = 64
future-size-threshold = 4096
stack-size-threshold = 262144
array-size-threshold = 4096
too-large-for-stack = 128
pass-by-value-size-limit = 128
trivial-copy-size-limit = 16
vec-box-size-threshold = 1024
unnecessary-box-size = 64

# Literal/name/doc hygiene.
upper-case-acronyms-aggressive = true
unreadable-literal-lint-fractions = true
doc-valid-idents = ["API", "CPU", "DTO", "FFI", "ID", "IR", "I/O", "JPL", "NASA", "SIMD", "WAL", ".."]

# Strictest mode: tests are linted too.
# Source/test split per §9.10 step 2 keeps the default gate source-only.
# These flags apply when a consumer runs `cargo clippy --all-targets`.
allow-dbg-in-tests = false
allow-expect-in-tests = false
allow-indexing-slicing-in-tests = false
allow-panic-in-tests = false
allow-print-in-tests = false
allow-unwrap-in-tests = false
allow-useless-vec-in-tests = false
allow-large-stack-frames-in-tests = false

# Do not allow compile-time unwrap either.
allow-unwrap-in-consts = false
allow-unwrap-types = []

# Catch lock-like types held across await.
await-holding-invalid-types = [
  { path = "std::sync::MutexGuard", reason = "Do not hold a blocking MutexGuard across await." },
  { path = "std::sync::RwLockReadGuard", reason = "Do not hold a blocking RwLockReadGuard across await." },
  { path = "std::sync::RwLockWriteGuard", reason = "Do not hold a blocking RwLockWriteGuard across await." },
  { path = "parking_lot::MutexGuard", reason = "Do not hold a blocking parking_lot MutexGuard across await.", allow-invalid = true },
  { path = "parking_lot::RwLockReadGuard", reason = "Do not hold a blocking parking_lot RwLockReadGuard across await.", allow-invalid = true },
  { path = "parking_lot::RwLockWriteGuard", reason = "Do not hold a blocking parking_lot RwLockWriteGuard across await.", allow-invalid = true },
]

# Ban happy-path lies, silent fallbacks, and process escape hatches.
disallowed-methods = [
  { path = "std::option::Option::unwrap", reason = "Use match, ok_or_else, or typed boundary parsing." },
  { path = "std::option::Option::expect", reason = "Use typed error conversion or explicit match." },
  { path = "std::option::Option::unwrap_or", reason = "Do not hide absence with a default. Use map_or_else or a domain default type." },
  { path = "std::option::Option::unwrap_or_else", reason = "Do not hide absence with a default. Use map_or_else or typed recovery." },
  { path = "std::option::Option::unwrap_or_default", reason = "Do not hide absence with Default. Use explicit domain recovery." },
  { path = "std::option::Option::unwrap_unchecked", reason = "Unsafe happy-path lie. Requires explicit unsafe waiver." },

  { path = "std::result::Result::unwrap", reason = "Preserve recoverable errors as typed errors." },
  { path = "std::result::Result::expect", reason = "Preserve recoverable errors as typed errors with context." },
  { path = "std::result::Result::unwrap_err", reason = "Pattern-match expected errors explicitly." },
  { path = "std::result::Result::unwrap_or", reason = "Do not hide errors with a default. Use map_or_else or typed recovery." },
  { path = "std::result::Result::unwrap_or_else", reason = "Do not hide errors with a default. Preserve the cause." },
  { path = "std::result::Result::unwrap_or_default", reason = "Do not hide errors with Default. Preserve the cause." },
  { path = "std::result::Result::unwrap_unchecked", reason = "Unsafe happy-path lie. Requires explicit unsafe waiver." },

  { path = "std::mem::forget", reason = "Leaking destructors is a resource-safety decision requiring explicit design." },
  { path = "std::mem::transmute", reason = "Unsafe layout reinterpretation requires explicit unsafe waiver." },
  { path = "std::mem::zeroed", reason = "Invalid bit-pattern risk requires explicit unsafe waiver." },
  { path = "std::process::exit", reason = "Bypasses destructors and normal error reporting. Return typed errors to main." },
]

# Ban panicking/debug macros and source-level assertions by policy.
# For tests, prefer domain-specific assertion helpers when panic-free tests are required.
disallowed-macros = [
  { path = "std::dbg", reason = "Debug macro must not ship." },
  { path = "std::print", reason = "Use tracing/metrics through the shell." },
  { path = "std::println", reason = "Use tracing/metrics through the shell." },
  { path = "std::eprint", reason = "Use tracing/metrics through the shell." },
  { path = "std::eprintln", reason = "Use tracing/metrics through the shell." },
  { path = "std::panic", reason = "Return typed errors." },
  { path = "std::todo", reason = "No placeholders in committed Rust." },
  { path = "std::unimplemented", reason = "No placeholders in committed Rust." },
  { path = "std::unreachable", reason = "Use exhaustive typestates or typed impossible-state errors." },
  { path = "std::assert", reason = "Production assertions are panic paths. Use typed validation/errors." },
  { path = "std::assert_eq", reason = "Production assertions are panic paths. Use typed validation/errors." },
  { path = "std::assert_ne", reason = "Production assertions are panic paths. Use typed validation/errors." },
]

# Ban structures that usually signal non-auditable ownership or bad hot-path layout.
# Apply globally only in projects that really accept this level of constraint.
disallowed-types = [
  { path = "std::collections::LinkedList", reason = "Pointer-heavy layout. Use Vec, VecDeque, indexes, or arena-backed dense storage." },
  { path = "std::rc::Rc", reason = "Prefer explicit ownership, Arc in shell, or indexes into dense storage." },
  { path = "std::cell::RefCell", reason = "Prefer compile-time borrowing, typestates, or explicit state transitions." },
  { path = "std::sync::Mutex", reason = "Use typed concurrency boundary, sharding, message passing, or async-aware lock when appropriate." },
  { path = "std::sync::RwLock", reason = "Use typed concurrency boundary, sharding, message passing, or async-aware lock when appropriate." },
]
```

### 9.4 deny.toml

```toml
[advisories]
db-path = "~/.cargo/advisory-dbs"
db-urls = ["https://github.com/rustsec/advisory-db"]
yanked = "deny"

[licenses]
allow = ["MIT", "Apache-2.0", "BSD-3-Clause", "ISC", "Unicode-DFS-2016"]
confidence-threshold = 0.8

[bans]
multiple-versions = "warn"
wildcards = "deny"

[sources]
unknown-registry = "deny"
unknown-git = "deny"
allow-registry = ["https://github.com/rust-lang/crates.io-index"]
```

### 9.5 Hermeticity rules

- `--frozen` everywhere (not `--locked`). `--frozen` = `--locked` + `--offline`.
- `rust-toolchain.toml` pinned (Moon-managed via `syncToolchainConfig`).
- `CARGO_HOME` set to a controlled directory under `<root>/.titania/hermetic/`.
- `RUSTUP_HOME` same.
- Reject parent-directory cargo configs.
- `.cargo/config` (extensionless) AND `.cargo/config.toml` both checked.
- `RUSTC_BOOTSTRAP` = violation.
- `RUSTC_WRAPPER` must be sccache or absent.

**Dev-mode symlink compromise:** In local development, `titania-check setup-hermetic`
creates `<root>/.titania/hermetic/{cargo-home,rustup-home}` as symlinks to the
developer's real homes (resolved via `std::fs::canonicalize`). This satisfies the
policy-scan path-equality check so the gate runs locally, but it is NOT true
hermeticity — the target is mutable. True hermeticity requires CI to populate the
controlled directories with vendored/pinned registries. This deviation is accepted
for local dev; CI must enforce the read-only invariant separately.

### 9.6 Generated code

`include!(concat!(env!("OUT_DIR"), ...))` is banned. Generated Rust must be
checked into source and gated like normal code.

### 9.7 policy.toml schema

Location: `.titania/profiles/strict-ai/policy.toml`

```toml
# Policy file for the strict-ai profile.
# Overrides binary defaults. Changes require CODEOWNER approval.

[lints]
# Override clippy lint levels (rare; defaults are in the binary)
# example: clippy::needless_return = "allow"

[thresholds]
# Override clippy.toml thresholds (rare)
# too_many_lines = 40

[architecture]
# Directories treated as "core" for architecture import rules (§6).
# In v1 the scope matcher is the fixed §6 rule — src/core/, src/domain/,
# crates/*-core/src/, crates/*-domain/src/ — and this list is the
# canonical statement of that rule: it is validated and folded into the
# policy digest. Editing core_dirs alone does not change which files
# the architecture rules scan in v1.
core_dirs = ["src/core", "src/domain", "crates/*-core/src", "crates/*-domain/src"]
infra_crates = ["tokio", "axum", "sqlx", "reqwest"]

[supply_chain]
# Override deny.toml settings (rare)
```

### 9.8 exceptions.toml schema

Location: `.titania/profiles/strict-ai/exceptions.toml`

No owner, no reason, no expiry, no exception.

```toml
[[exceptions]]
rule_id = "BOUNDED_EXECUTION_UNBOUNDED_LOOP"
path = "src/control/loop.rs"
owner = "flight-control"
reason = "Fixed 8-iteration control loop over sensor lanes"
expires_on = "2026-12-31"
review = "SAFETY-1234"
```

Every suppression — `#[allow]`, cargo-deny exception, env override — must be
in this file. The `PolicyScan` and `AstGrep` lanes consult this file before
emitting findings. Expired exceptions (`expires_on < today`) are themselves
rejected with `POLICY_EXCEPTION_EXPIRED`.

### 9.9 policy_digest algorithm

```
policy_digest = blake3(
    canonical_serialize(
        binary_defaults,
        policy_toml_contents,
        exceptions_toml_contents,
        deny_toml_contents,
        clippy_toml_contents
    )
)
```

Canonical serialization: TOML files normalized (sorted keys, no comments),
concatenated with length prefixes. blake3 hash, hex-encoded, 64 chars.

---

### 9.10 Source-only CI gate (the canonical strict-ai gate)

This section is the single command shape every strict-ai consumer runs in
place of a hand-written `cargo fmt / clippy / test` shell script. The shape
mirrors what the titania-check `.moon/tasks/all.yml` invokes on every
`gate-prepush` execution.

**Step 0 — Workspace inheritance.** Every member crate must contain:

```toml
[lints]
workspace = true
```

A member crate that fails this check is rejected before step 1. The
`PolicyScan` lane (§8) detects missing inheritance.

**Step 1 — Source-only gate.** This is the canonical invocation. Note the
`--lib --bins --examples` shape: it deliberately omits `--tests` and
`--benches` so test implementation style does not block the gate. Tests
must still compile and run (step 4) but are not rejected for source-shape
lints unless the consumer opts into `--all-targets` (see §9.11).

```bash
#!/usr/bin/env bash
set -euo pipefail

cargo fmt --all -- --check

cargo check \
  --workspace \
  --all-targets \
  --all-features

cargo clippy \
  --workspace \
  --lib \
  --bins \
  --examples \
  --all-features \
  -- \
  $(cat <<'EOF'
-D warnings
-D unsafe_code
-D clippy::all
-D clippy::cargo
-D clippy::pedantic
-D clippy::nursery
-D clippy::unwrap_used
-D clippy::expect_used
-D clippy::unwrap_in_result
-D clippy::panic
-D clippy::panic_in_result_fn
-D clippy::todo
-D clippy::unimplemented
-D clippy::unreachable
-D clippy::dbg_macro
-D clippy::print_stdout
-D clippy::print_stderr
-D clippy::indexing_slicing
-D clippy::string_slice
-D clippy::get_unwrap
-D clippy::arithmetic_side_effects
-D clippy::as_conversions
-D clippy::integer_division
-D clippy::integer_division_remainder_used
-D clippy::let_underscore_must_use
-D clippy::await_holding_lock
-D clippy::future_not_send
-D clippy::large_futures
-D clippy::allow_attributes
-D clippy::allow_attributes_without_reason
-D clippy::disallowed_methods
-D clippy::disallowed_macros
-D clippy::disallowed_types
-D clippy::disallowed_fields
EOF
)

cargo test --workspace --frozen -- --test-threads=1

# Extra Rust source syntax guardrails Clippy alone should not own are enforced
# by Titania's Dylint `FUNC_*` and `HOLZMAN_PANIC_*` rules.
cargo dylint --workspace --all -- --lib --bins --examples

cargo deny check
```

**Post-v1 hardening (not part of the v1 gate).** The following commands are
recorded here so consumers can adopt them voluntarily; they are not v1 gate
steps, no lane invokes them, and `doctor` does not require them. Supply-chain
depth (`cargo audit`, `cargo vet`, `cargo geiger`, `cargo machete`) is
deferred per §2 and §16 (post-v3.0); in v1, `cargo deny check` is the
supply-chain gate. `cargo nextest run --workspace --all-features`, the
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps`
build, and `cargo hack check --workspace --feature-powerset` are candidate
future lanes; until a roadmap item in §16 adopts one, the §4 lane table is
the whole gate.

**Source/test split discipline.** Source-only strictness is enforced by source
Clippy targets plus Titania's Dylint and native lanes. Tests may use `unwrap`,
`expect`, `panic!`, `assert!`, and even unbounded `loop`/`while`/`repeat` for
clarity and behavior coverage; production source may only use bounded
iteration (`for` over finite input, `while let`, finite combinators) and must
cite a named bound for retries. Dylint owns the macro-aware
`HOLZMAN_PANIC_*` and functional `FUNC_*` checks that raw text scans used to
approximate.

**Required tools for step 1.** `cargo-fmt`, `cargo-clippy`, `cargo-dylint`,
`cargo-deny`. `titania-check doctor --scope prepush` (§12) verifies presence
of the scope's required tools and reports missing tools.

### 9.11 Literal max-pain Clippy audit (occasional, not default CI)

The `clippy::restriction` group is intentionally excluded from the default
gate (§9.10) because Clippy's own documentation warns against wholesale
restriction. However, projects that want to turn every alarm into a siren
can run the literal max-pain audit as an occasional check (e.g., quarterly,
or before a major version bump). It is **not** a CI gate.

```bash
cargo clippy \
  --workspace \
  --all-targets \
  --all-features \
  -- \
  -D warnings \
  -D clippy::all \
  -D clippy::cargo \
  -D clippy::pedantic \
  -D clippy::nursery \
  -D clippy::restriction
```

**Caveats.** This audit will produce contradictory or unproductive findings
because the `restriction` group includes lints that conflict with idiomatic
patterns in numeric, graphics, DSP, ML, and SIMD-heavy code. Any new
finding here must be triaged against §9.13 (float-arithmetic policy) and
the project's domain profile. Do not gate `moon ci` on this run.

### 9.12 Nightly zero-slippage variant

*Informative — this section is not a v1 gate and no v1 tooling enforces it.
It records the sanctioned-feature policy for workspaces that pin nightly.*

When the workspace pins `rust-toolchain.toml` to nightly and explicitly
allows only intended nightly features, run the strict-ai gate under
nightly with the allow-list. This is the only sanctioned use of unstable
Rust in the strict-ai profile.

```bash
cargo +nightly fmt --all -- --check

cargo +nightly -Zallow-features=portable_simd,try_blocks check \
  --workspace \
  --all-targets \
  --all-features

cargo +nightly -Zallow-features=portable_simd,try_blocks clippy \
  --workspace \
  --lib \
  --bins \
  --examples \
  --all-features \
  -- \
  -D warnings \
  -D unsafe_code \
  $(cat <<'EOF'
-D clippy::all
-D clippy::cargo
-D clippy::pedantic
-D clippy::nursery
-D clippy::unwrap_used
-D clippy::expect_used
-D clippy::unwrap_in_result
-D clippy::panic
-D clippy::panic_in_result_fn
-D clippy::todo
-D clippy::unimplemented
-D clippy::unreachable
-D clippy::dbg_macro
-D clippy::print_stdout
-D clippy::print_stderr
-D clippy::indexing_slicing
-D clippy::string_slice
-D clippy::get_unwrap
-D clippy::arithmetic_side_effects
-D clippy::as_conversions
-D clippy::integer_division
-D clippy::integer_division_remainder_used
-D clippy::let_underscore_must_use
-D clippy::await_holding_lock
-D clippy::future_not_send
-D clippy::large_futures
-D clippy::allow_attributes
-D clippy::allow_attributes_without_reason
-D clippy::disallowed_methods
-D clippy::disallowed_macros
-D clippy::disallowed_types
-D clippy::disallowed_fields
EOF
)

cargo +nightly test --workspace --frozen -- --test-threads=1

cargo deny check
```

The post-v1 hardening commands listed in §9.10 are equally non-gating under this variant; `cargo mutants` belongs to v1.5 (§16).

The only sanctioned nightly features are `portable_simd` and `try_blocks`.
One standing exception: the `titania-dylint` library crate declares
`#![feature(rustc_private)]`, which the dylint ABI requires; that feature is
sanctioned for that crate only and confers no general unstable-Rust
allowance. Any other nightly feature requires explicit unsafe-waiver
approval (§6.4 of the project's runtime architecture policy) and a row in
`.titania/profiles/strict-ai/exceptions.toml` (§9.8).

### 9.13 Float-arithmetic policy (SIMD/numeric carve-out)

The strict-ai default denies `clippy::float_arithmetic` (§9.1) because
unchecked float arithmetic in safety-critical, embedded, consensus, finance,
or deterministic-replay domains is a real risk. However, blanket prohibition
on floating point is wrong for numeric, graphics, DSP, ML, and SIMD-heavy
crates. The carve-out below is the only sanctioned exception.

**Allowed exception shape.** A project that legitimately needs float
arithmetic must do **all four** of the following:

1. A **scalar oracle** exists for the same operation. The SIMD/vector path
   must produce bit-identical results to the scalar reference on the
   targeted shape, or the deviation must be quantified and accepted.
2. **Target gating or runtime detection** is in place. SIMD intrinsics
   must not be enabled by accident on a target that lacks the feature.
3. **Fallback to scalar** is wired. A `cfg(not(target_feature = "..."))`
   arm must exist and be exercised by the test matrix.
4. **Edge tests, property tests, and benchmarks** are present. Boundary
   inputs (NaN, ±0, ±inf, denormals, subnormals), proptest-driven fuzzing,
   and a benchmark with workload, baseline command, baseline number,
   variance, profiler evidence, change description, new number, delta, and
   regression threshold (§10 of the project's performance doctrine) are
   mandatory before any SIMD/vector commit.

The exception is **scoped**, not global. The default lane for the lint
remains `deny`. Allow the lint locally with an explicit reason:

```rust
#[expect(
    clippy::float_arithmetic,
    reason = "Scalar oracle + portable_simd target gating + property-test edge coverage per v1-spec §9.13"
)]
fn simd_sum(values: &[f32]) -> f32 { /* ... */ }
```

The `#[expect(...)]` (not `#[allow(...)]`) form is required by §9.1's
`allow_attributes = "deny"` and `allow_attributes_without_reason = "deny"`
rules: `expect` produces a warning if the lint does not actually fire,
which is the discipline `allow` cannot provide. The bead `BYPASS_EXPECT_ATTR`
(§6.b) inspects every `#[expect(...)]` site, so the reason text is part of
the typed finding contract, not free-form prose.

For crates that opt into the SIMD carve-out wholesale (e.g., a graphics
shading crate), register a crate-level exception in `exceptions.toml`
(§9.8): `rule_id = "clippy::float_arithmetic"`, `path` set to the crate's
manifest directory, with `owner`, `reason = "v1-spec §9.13 numeric
carve-out"`, `expires_on`, and `review`. There is no second registry: the
`[architecture]` section of `policy.toml` (§9.7) defines core directories
and infrastructure crates only, and every suppression lives in
`exceptions.toml`.

---

## 10. Domain Model

All types are defined here. No external document is needed.

### Core primitives

```rust
/// BLAKE3 content digest, hex-encoded (64 ASCII chars).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Digest(pub String);  // invariant: len == 64, hex-only

impl Digest {
    pub fn from_bytes(data: &[u8]) -> Self {
        Self(blake3::hash(data).to_hex().to_string())
    }
}

/// Rule identifier. Uppercase, namespaced by prefix.
/// Examples: BOUNDED_EXECUTION_UNBOUNDED_LOOP, CLIPPY_UNWRAP_USED, BYPASS_ALLOW_ATTR.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RuleId(pub String);  // invariant: uppercase, ASCII, contains '_'

/// Normalized UTF-8 workspace-relative path.
/// Invariants: no backslashes, no `..`, no leading `/`, non-empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspacePath(pub String);

/// Byte range in a source file, for deterministic patching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextRange {
    pub start_byte: u32,
    pub end_byte: u32,  // invariant: end_byte >= start_byte
}
```

### Report

```rust
pub enum Report {
    Pass {
        receipt: QualityReceipt,
        per_lane: Box<[PerLaneEntry]>,
    },
    Reject {
        // INVARIANT: at least one of code_findings or gate_failures is non-empty.
        // A Reject with both empty is a bug — should be Pass.
        code_findings: Box<[Finding]>,
        gate_failures: Box<[LaneFailure]>,
        per_lane: Box<[PerLaneEntry]>,
    },
    PolicyError {
        diagnostics: Box<[PolicyDiagnostic]>,
    },
    InputError {
        diagnostics: Box<[InputDiagnostic]>,
    },
}

impl Report {
    pub fn reject_kind(&self) -> Option<RejectKind> {
        match self {
            Report::Reject { code_findings, gate_failures, .. } => {
                match (code_findings.is_empty(), gate_failures.is_empty()) {
                    (false, true) => Some(RejectKind::CodeOnly),
                    (true, false) => Some(RejectKind::GateOnly),
                    (false, false) => Some(RejectKind::Mixed),
                    (true, true) => None, // invariant violation
                }
            }
            _ => None,
        }
    }
}

pub enum RejectKind { CodeOnly, GateOnly, Mixed }

pub struct PerLaneEntry {
    pub lane: Lane,
    pub outcome: LaneOutcome,
}
```

### LaneOutcome

```rust
pub enum LaneOutcome {
    Clean { evidence: LaneEvidence },
    Findings(Box<[Finding]>),
    Failed(LaneFailure),
    Skipped(SkipReason),
}

pub enum SkipReason {
    PriorCompilationFailure,
    NotSelectedByScope,
    NotApplicable,
    PolicyDisabled,
    // Future (when Moon integration lands): CacheHit { input_digest: Digest }
}

pub struct LaneEvidence {
    pub command: CommandEvidence,
    pub tool_version: String,
    pub exit_status: ProcessTermination,
    pub parsed_result_digest: Digest,
}

pub struct CommandEvidence {
    pub executable: String,
    pub argv: Box<[String]>,
}
```

### Finding

```rust
pub struct Finding {
    pub lane: Lane,
    pub rule_id: RuleId,
    pub location: Location,
    pub message: String,
    pub repair: RepairHint,
    pub effect: FindingEffect,
}

pub enum FindingEffect {
    Reject,
    Informational,
}

pub enum Location {
    Span { file: WorkspacePath, line_start: u32, col_start: u32, line_end: u32, col_end: u32 },
    Dependency { crate_name: String, version: String },
    Manifest { file: WorkspacePath },
    Workspace,
    Tool { name: String, version: String },
}
```

Line/column: 1-based lines, 0-based columns (Unicode scalar values).

### RepairHint

```rust
pub enum RepairHint {
    Patch { file: String, range: TextRange, replacement: String },
    UseIteratorPipeline { suggestion: String },
    FlattenNesting { suggestion: String },
    UseCheckedArithmetic { op: String },
    RemoveAllowAttribute { attr: String },
    ReplaceDependency { from: String, to: String },
    RequiresHumanReview { note: String },
}
```

### LaneFailure

```rust
pub enum LaneFailure {
    InfraFailure { tool: String, reason: String },
    ToolFailure { tool: String, termination: ProcessTermination },
    ResourceFailure { tool: String, limit: String },
    SuspiciousFailure { tool: String, evidence: String },
}

pub enum ProcessTermination {
    Exited { code: i32 },
    Signaled { signal: i32 },  // Unix: signal number (9 = SIGKILL, covers OOM kill + user kill)
    TimedOut,
    MemoryLimitExceeded,
    SpawnFailed,
}
```

Windows: processes are killed via TerminateProcess which appears as
`Exited { code: 1 }`. There is no signal concept on Windows.

### QualityReceipt

```rust
pub struct QualityReceipt {
    pub schema_version: u16,  // v1 value: 1. Incremented on breaking schema changes.
    pub scope: GateScope,
    pub source_digest: Digest,
    pub cargo_lock_digest: Digest,
    pub policy_digest: Digest,
    pub toolchain_digest: Digest,
    pub lanes: Box<[LaneReceipt]>,
}

pub struct LaneReceipt {
    pub lane: Lane,
    pub evidence_digest: Digest,
    pub clean: bool,
}
```

**schema_version policy:** v1 uses `1`. The version increments when the JSON
shape changes in a way that breaks consumers. Additive changes (new optional
fields) do NOT increment. Removing fields or changing types DOES increment.

### Diagnostics

```rust
pub struct PolicyDiagnostic {
    pub message: String,
    pub file: Option<WorkspacePath>,
    pub severity: DiagnosticSeverity,
}

pub struct InputDiagnostic {
    pub message: String,
    pub tool: Option<String>,
    pub severity: DiagnosticSeverity,
}

pub enum DiagnosticSeverity {
    Error,
    Warning,
}
```

---

## 11. JSON Schemas

### 11.1 Report JSON (schema_version = 1)

Report Pass example:

```json
{
  "variant": "Pass",
  "receipt": {
    "schema_version": 1,
    "scope": "Edit",
    "source_digest": "a1b2c3d4...",
    "cargo_lock_digest": "e5f6g7h8...",
    "policy_digest": "i9j0k1l2...",
    "toolchain_digest": "m3n4o5p6...",
    "lanes": [
      { "lane": "Fmt", "evidence_digest": "q7r8s9t0...", "clean": true },
      { "lane": "Compile", "evidence_digest": "u1v2w3x4...", "clean": true }
    ]
  },
  "per_lane": [
    { "lane": "Fmt", "outcome": { "Clean": { "evidence": { "command": { "executable": "cargo", "argv": ["cargo", "fmt", "--check"] }, "tool_version": "rustfmt 1.84.0", "exit_status": { "Exited": { "code": 0 } }, "parsed_result_digest": "y5z6a7b8..." } } } },
    { "lane": "Compile", "outcome": { "Clean": { "evidence": { "command": { "executable": "cargo", "argv": ["cargo", "check", "--workspace", "--frozen"] }, "tool_version": "cargo 1.84.0", "exit_status": { "Exited": { "code": 0 } }, "parsed_result_digest": "c9d0e1f2..." } } } }
  ]
}
```

Report Reject example:

```json
{
  "variant": "Reject",
  "code_findings": [
    {
      "lane": "AstGrep",
      "rule_id": "BOUNDED_EXECUTION_UNBOUNDED_LOOP",
      "location": { "Span": { "file": "src/parser.rs", "line_start": 42, "col_start": 5, "line_end": 42, "col_end": 30 } },
      "message": "BOUNDED_EXECUTION_UNBOUNDED_LOOP: unbounded retry requires a named bound with cited evidence",
      "repair": { "RequiresHumanReview": { "note": "cite Bound::FiniteInput, Bound::Capped, or Bound::ProtocolTerminal" } },
      "effect": "Reject"
    },
    {
      "lane": "Clippy",
      "rule_id": "CLIPPY_UNWRAP_USED",
      "location": { "Span": { "file": "src/parser.rs", "line_start": 43, "col_start": 15, "line_end": 43, "col_end": 25 } },
      "message": "used `unwrap()` on an Option value",
      "repair": { "RequiresHumanReview": { "note": "Use ? operator, match, or if-let instead of unwrap" } },
      "effect": "Reject"
    }
  ],
  "gate_failures": [],
  "per_lane": [
    { "lane": "AstGrep", "outcome": { "Findings": [ "..." ] } },
    { "lane": "Test", "outcome": { "Failed": { "ToolFailure": { "tool": "cargo-test", "termination": { "Exited": { "code": 1 } } } } } }
  ]
}
```

### 11.2 Lane output JSON (`.titania/out/<scope>/<lane>.json`)

Each lane writes a `LaneOutcome` as JSON to this path. The aggregator reads
all files matching `.titania/out/<scope>/*.json`.

```json
{
  "lane": "AstGrep",
  "outcome": {
    "Findings": [
      {
        "lane": "AstGrep",
        "rule_id": "BOUNDED_EXECUTION_UNBOUNDED_LOOP",
        "location": { "Span": { "file": "src/parser.rs", "line_start": 42, "col_start": 5, "line_end": 42, "col_end": 30 } },
        "message": "BOUNDED_EXECUTION_UNBOUNDED_LOOP: unbounded retry requires a named bound with cited evidence",
        "repair": { "UseIteratorPipeline": { "suggestion": "items.iter().map(|item| ...)" } },
        "effect": "Reject"
      }
    ]
  }
}
```

**Aggregate behavior on missing lane output:** if a lane's output file is
missing when aggregate runs, the lane is recorded as
`LaneOutcome::Failed(LaneFailure::InfraFailure { tool, reason: "output file missing" })`.
This is a gate failure, not a silent skip.

**Atomic writes:** lane runners write to a temp file, then rename to the final
path. This prevents partial reads by the aggregator.

---

## 12. CLI Surface

The block below is the v1.0 command set. Commands and output formats added
after v1.0 are specified in [v1.1 additions](#v11-additions) at the end of
this section.

```
titania-check [--scope edit|prepush|release] [--emit json] [--out <path>]
    Run scoped quality lanes via Moon. Emit report JSON + quality receipt on pass.
    This is the primary command — "titania-check" with no subcommand defaults to check.

titania-check run-lane <lane-name>
    Run a single lane and write findings to .titania/out/<scope>/<lane>.json.
    Invoked by Moon tasks.

titania-check aggregate --scope <scope> [--emit json] [--out <path>]
    Read all lane outputs for the scope, assemble Report, emit JSON.
    Invoked by Moon composite gate tasks.

titania-check doctor [--scope <scope>] [--emit json]
    Report required tools, installed status, and versions for the scope.

titania-check explain <rule-id>
    Print rule description and metadata.

titania-check setup-hermetic
    Create hermetic CARGO_HOME / RUSTUP_HOME symlinks (§9.5).
    Creates <root>/.titania/hermetic/{cargo-home,rustup-home} as symlinks
    to the real homes (resolved via std::fs::canonicalize). Prints
    export lines on stdout for eval. Exit 0 on success, ≥4 on internal error.
    Unix-only (symlink creation). Invoked by the setup-hermetic Moon task.

titania-check verify-production-proofs
    Titania's Linux x86-64 Phase 1 shipping proof; no cached results.
    Exit 0 only after fresh verification of the pinned production receipt predicate.
```

Aggregate considers only `*.json` files in `.titania/out/<scope>/`. A
JSON file that does not identify a lane of the scope's gate — an
unknown filename stem, a lane belonging to a different scope, a
duplicate file for one lane, or a non-UTF-8 filename — is an
InputError (exit 3) and no Report is produced; non-JSON files are
ignored. The output directory is written exclusively by lane tasks, so
any other JSON there means the evidence set was touched outside the
pipeline; aggregation fails closed rather than guess.

### Exit codes

| Code | Meaning |
|---|---|
| 0 | Pass |
| 1 | Reject (code findings and/or gate failures) |
| 2 | PolicyError |
| 3 | InputError |
| ≥4 | Internal error |

### doctor output format (human)

```
titania-check doctor — scope: edit

Tool           Required   Installed   Version        Path
moon           yes        yes         2.6.2          /home/user/.moon/bin/moon
cargo          yes        yes         1.84.0         /home/user/.cargo/bin/cargo
rustfmt        yes        yes         1.84.0         /home/user/.cargo/bin/rustfmt
clippy         yes        yes         0.1.84         /home/user/.cargo/bin/clippy-driver
ast-grep       embedded   —           —              —
dylint         yes        yes         6.6.0          /home/user/.cargo/bin/cargo-dylint
dylint-link    no         yes         —              /home/user/.cargo/bin/dylint-link
dylint-lib     yes        yes         abi:verified   —
cargo-deny     no (edit)  yes         0.18.0         /home/user/.cargo/bin/cargo-deny
sccache        optional   yes         0.8.0          /home/user/.cargo/bin/sccache

Status: OK
```

`moon` is required in every scope: Moon orchestrates all gate tasks (§13),
so its absence is a missing required tool. The dylint family is three rows
because its parts fail independently: the `cargo-dylint` runner (`dylint`),
the linker needed to build the lint library from source (`dylint-link`,
required only when no usable library is present), and the library itself
(`dylint-lib`, whose Version field carries the ABI verdict `abi:verified` /
`abi:unverified` / `abi:mismatch`).

### doctor output format (--emit json)

```json
{
  "scope": "edit",
  "tools": [
    { "name": "cargo", "required": true, "installed": true, "version": "1.84.0", "path": "/home/user/.cargo/bin/cargo" },
    { "name": "sccache", "required": false, "installed": true, "version": "0.8.0", "path": "/home/user/.cargo/bin/sccache" }
  ],
  "missing_required": [],
  "status": "OK"
}
```

If any required tool is missing, exit code is 3 (InputError) and `status` is
`"MissingRequiredTools"`.

### explain output format

```
BOUNDED_EXECUTION_UNBOUNDED_LOOP
  Rejects unbounded retries without a named bound and cited evidence.

  Pattern: loop { ... } / while $COND { ... } (excluding `while let`)
  Effect: Reject
  Repair: RequiresHumanReview — cite Bound::FiniteInput, Bound::Capped, or Bound::ProtocolTerminal

  Example violation:
    for item in items { process(item); }

  Example repair:
    items.iter().for_each(|item| process(item));
```

On unknown rule ID, exit code is 3 (InputError) with message
`"unknown rule ID: <input>"`.

### v1.1 additions

> **Status: v1.1 additions.** The commands and options below shipped after
> the v1.0.0 contract above. They do not change any v1 command, exit code,
> report schema, or receipt. Every exit code uses the §12 table. Unless a
> command says otherwise, an unreadable input file or invalid flag is an
> InputError (exit 3) with an `InputError: ...` line on stderr, and an
> output that cannot be serialized or written is an internal error (exit 4).

#### Report output formats

`titania-check [check]` and `aggregate` accept
`--emit json|sarif|github|junit|markdown|codeclimate|checkstyle|csv|html`
(default `json`). `--out <path>` writes the rendered report to the file and
prints nothing; the exit code still follows the report variant. `json` is
the §11.1 Report JSON. The others are renderings of the same report: SARIF
2.1.0, GitHub Actions `::error`/`::warning` annotation lines (empty for a
Pass), JUnit XML, a Markdown summary, a CodeClimate issue array, Checkstyle
XML, CSV with the header `kind,lane,rule_id,effect,file,line,col,message`,
and a self-contained HTML page. `filter`, `merge`, and `baseline check`
accept the same nine formats.

#### Judge

`titania-check judge --base <commit> [--head <rev>] [--scope <scope>]
[--approve <rule>:<subject>]... [--emit <format>] [--out <path>]` checks a
commit against a trusted commit. `--base` must be a full commit id and an
ancestor of `--head` (default `HEAD`); the scope defaults to `release`.
Uncommitted files are not part of the verdict.

The judge copies both commits into a private directory, refuses a commit that
contains `target`, `.titania/out` or `.titania/hermetic`, and runs every lane
of the scope there itself. Lanes that only read files run before lanes that
build or run the change. Lane outcomes are kept in memory; no artifact is
read. After each lane the tracked files and every `.rs`, `.toml`, `config`
and `rust-toolchain` file must be unchanged, otherwise the lane fails with
`INTEGRITY_SOURCE_MUTATED`. In scopes with the test lane, every test that
runs on `--base` must still run, in the same test program, on `--head`
(`INTEGRITY_TEST_VANISHED`).

The `policy-scan` lane reviews the change with the `INTEGRITY_*` rules
(`list-rules --prefix INTEGRITY_`). Outside the judge the trusted commit is
`TITANIA_BASE`, or the merge base with `origin/HEAD`, `origin/main` or
`origin/master`; without any of them only the rules that need no comparison
run. Exceptions do not apply to `INTEGRITY_*` rules. `--approve` turns the
findings of one rule on one path (or, for `INTEGRITY_TEST_VANISHED`, one
test) into informational findings whose message starts with `approved:`.

The judge does not use Moon, because Moon may answer from its cache. Exit
codes are those of `check`; an unusable `--base`, `--head` or `--approve`
and a refused commit are InputErrors (exit 3).

#### Report inputs

`diff`, `stats`, `filter`, `merge`, `trend`, and `baseline
create|check|ratchet` read Report JSON files written by `aggregate --emit
json` (or by `merge`, `filter`, or `baseline check`). Each input must be a
JSON object whose `variant` is `Pass`, `Reject`, `PolicyError`, or
`InputError` and that carries the fields of its variant:

| Variant | Required | Optional |
|---|---|---|
| `Pass` | `per_lane` | `receipt`, `code_findings`, `gate_failures` |
| `Reject` | `code_findings`, `gate_failures`, `per_lane` | `diagnostics` |
| `PolicyError`, `InputError` | `diagnostics` | `code_findings`, `gate_failures`, `per_lane` |

`code_findings`, `gate_failures`, `per_lane`, and `diagnostics` must be
arrays of objects, `receipt` an object, and `scope` (optional for every
variant) a string. Other fields are kept as they are. Anything else
(invalid JSON, an array, `{}`, an unknown variant, a missing field, a field
of the wrong type) is an InputError (exit 3). The message on stderr names
the file and contains `not a Titania report`; for invalid JSON it also
contains `failed to parse report JSON`. No command treats such a file as an
empty or passing report. `verify-receipt` reads its input differently; see
its section.

#### Profile files

`policy-audit`, `init-exception --write`, and `prune-exceptions` use the
same files as the gate: `.titania/profiles/strict-ai/policy.toml` (§9.7) and
`.titania/profiles/strict-ai/exceptions.toml` (§9.8), relative to the
current directory. `.titania/policy.toml` and `.titania/exceptions.toml`
are not read.

#### list-rules

```
titania-check list-rules [--prefix <id-prefix>] [--source <source>] [--emit human|json]
```

Lists the embedded rule catalog. `--prefix` keeps rule IDs that start with
the value (case-insensitive). `--source` keeps rules whose source equals the
value (case-insensitive); a combined source such as `ast-grep+dylint` also
matches each part, so `--source dylint` includes it. Human output (default)
is tab-separated with the header `RULE_ID SOURCE EFFECT REPAIR DESCRIPTION`.
JSON output is `{"count": N, "rules": [{"rule_id", "source", "effect",
"repair_class", "pattern", "description"}]}`. An empty result is still
exit 0.

#### policy-audit

```
titania-check policy-audit [--warn-days <n>] [--emit human|json]
```

Validates the profile files and reports the policy digest. The digest is
computed exactly as §9.9 from the embedded defaults, the two profile files,
`deny.toml`, and `clippy.toml`, so it equals the `policy_digest` in a Pass
receipt for the same workspace. Missing files count as absent. Exceptions
expiring within `--warn-days` days (default 14) are listed, soonest first.

JSON output: `{"policy_digest", "today", "warn_window_days",
"active_exception_count", "expiring_soon": [{"rule_id", "path", "owner",
"expires_on", "days_remaining"}]}`; human output prints the same facts.
Exit 0 on success. An invalid profile, or an invalid or expired exception,
is exit 2: human output prints `PolicyError: ...` on stdout, JSON output
prints `{"status": "PolicyError", "error": "..."}`.

#### init-exception

```
titania-check init-exception --rule <id> --path <workspace-path> --owner <who>
    --reason <why> --review <ref> [--days <n>] [--write]
```

Prints one validated `[[exceptions]]` table in the §9.8 schema, with
`expires_on` set to today (UTC) plus `--days` (default 30). `--rule`,
`--path`, `--owner`, `--reason`, and `--review` are required; a missing
flag, an empty field, a malformed rule ID, or a path that is not a valid
workspace path (for example one containing `..`) is exit 3. The rule ID
must be well formed; it is not looked up in the catalog. With `--write`,
the entry is appended to `.titania/profiles/strict-ai/exceptions.toml`
(the directory is created if needed) and the command prints
`Appended exception entry to <path>`. Before writing, the existing file and
the file with the entry appended are both validated with the gate's §9.8
exceptions parser (with today's UTC date). If either is invalid, for example
a malformed file, a TOML conflict with the appended table, or an expired
entry, nothing is written and the command prints
`PolicyError: <code>: <detail>` on stdout with exit 2. The new file is
written to a temporary file in the same directory and renamed over the old
one. Exit 0 on success.

#### prune-exceptions

```
titania-check prune-exceptions [--write] [--emit human|json]
```

Reads `.titania/profiles/strict-ai/exceptions.toml` and reports which
entries have `expires_on` before today (UTC). JSON output: `{"today",
"kept_count", "removed_count", "removed": [{"rule_id", "path", "owner",
"expires_on"}], "rendered_toml"}`, where `rendered_toml` is the file with
the expired tables removed. `--write` replaces the file with
`rendered_toml`, through a temporary file in the same directory that is
renamed over the old one. Nothing is written when the file is absent or no
entry expired. A malformed file is exit 2 (`PolicyError: ...`). Exit 0 otherwise.

#### diff

```
titania-check diff <baseline.json> <current.json> [--fail-on-regression]
    [--emit human|json|markdown]
```

Compares two reports. Findings match on rule ID, effect, location, and
message, counted with multiplicity; gate failures match exactly.
`regression` is true when the current report adds a finding or a gate
failure, or when its variant is more severe than the baseline's, in the
order Pass, Reject, PolicyError, InputError (the `merge` order). So a
current PolicyError or InputError is a regression against a Pass or Reject
baseline even when it adds no finding. JSON output: `{"baseline_variant", "current_variant",
"regression", "unchanged_findings", "added_findings", "resolved_findings",
"added_gate_failures", "resolved_gate_failures"}`; each finding entry has
`fingerprint`, `rule_id`, `effect`, `location`, `message`. Human output
(default) and Markdown summarise the same data. Exit 0, or exit 1 when
`--fail-on-regression` is given and `regression` is true.

#### stats

```
titania-check stats <report.json> [--emit human|json]
```

Summarises one report. JSON output: `{"variant", "total_findings",
"rejecting_findings", "informational_findings", "gate_failure_count",
"by_rule", "by_lane", "by_file", "lane_statuses"}`. `lane_statuses` maps
each `per_lane` lane to its outcome name. Exit 0.

#### filter

```
titania-check filter <report.json> [--rule <prefix>] [--lane <lane>]
    [--file <path-prefix>] [--effect <effect>] [--emit <format>] [--out <path>]
```

Keeps the findings that match every given filter, in `code_findings` and
in each `per_lane` `Findings` outcome. `--rule` is a case-insensitive rule
ID prefix, `--lane` and `--effect` are case-insensitive exact matches, and
`--file` is a case-sensitive prefix of the finding's file. Other fields,
including `variant`, are kept as they were. Output defaults to `json`.
Exit 0.

#### merge

```
titania-check merge <report.json>... [--emit <format>] [--out <path>]
```

Merges one or more reports into one report JSON object. The merged
`variant` is the most severe input variant (InputError, then PolicyError,
then Reject, then Pass). Findings are de-duplicated on rule ID, effect,
location, and message; gate failures and diagnostics are de-duplicated on
their exact JSON; `per_lane` entries are concatenated in input order.
`scope` comes from the last input that has one (default `Edit`), and
`merged_report_count` is the number of inputs. The merged report carries
no receipt, so `verify-receipt` rejects it. Output defaults to `json`.
Exit 0.

#### trend

```
titania-check trend <report.json>... [--emit human|json|markdown]
```

Analyses an ordered series of reports, labelled by file name. JSON output:
`{"snapshot_count", "first_findings", "latest_findings", "peak_findings",
"net_delta", "is_monotonically_improving", "points": [{"index", "label",
"variant", "findings", "gate_failures", "delta_findings"}],
"persistent_rules": [{"rule_id", "appearances", "total_hits"}]}`.
`persistent_rules` lists every rule seen in the series, the rules present
in the most snapshots first. `is_monotonically_improving` is true when no
snapshot has more findings than the one before it. Human output is the
default. Exit 0.

#### baseline

```
titania-check baseline create <report.json> [--out <path>]
titania-check baseline check <baseline.json> <report.json> [--fail-on-new]
    [--emit <format>] [--out <path>]
titania-check baseline ratchet <baseline.json> <report.json> [--out <path>]
```

A baseline is `{"schema": "titania-baseline-v1", "digest", "total",
"entries": [{"fingerprint", "rule_id", "lane", "file"}]}`. Each fingerprint
is a BLAKE3 hash of the finding's lane, rule ID, file, start line, and
message, so a finding that moves to another line is a new finding. For a
finding about a dependency or a tool, `file` is `name@version`. `digest`
is a BLAKE3 hash over the sorted entries. `baseline check` and `baseline
ratchet` reject a baseline with another schema or a wrong digest (exit 3).

- `create` writes a baseline of the report's `code_findings`. Exit 0.
- `check` emits the report with only the findings that are not in the
  baseline, plus `baseline_summary: {"new_count", "baselined_count",
  "stale_count", "stale_fingerprints"}`. When no new findings and no gate
  failures remain and no `per_lane` entry has failed, a `Reject` variant is
  rewritten to `Pass`. Output
  defaults to `json`. Without `--fail-on-new` the exit code is 0. With
  `--fail-on-new` the exit code follows the emitted variant (after the
  rewrite): 0 for Pass, 1 for Reject, 2 for PolicyError, 3 for InputError.
  So a Reject that still has gate failures exits 1 even when no finding is
  new, and a `Pass` that still carries a new finding exits 1.
- `ratchet` writes a new baseline with only the entries whose fingerprint
  still occurs in the report. It never adds entries. Exit 0.

#### verify-receipt

```
titania-check verify-receipt <report.json> [--expect-policy-digest <hex>]
    [--expect-source-digest <hex>] [--expect-toolchain-digest <hex>]
    [--emit human|json]
```

Checks the `QualityReceipt` in a Pass report. A receipt is valid only when
all of these hold:

- the report variant is `Pass` and it has a `receipt` object;
- the report carries no `code_findings` and no `gate_failures` (absent or
  empty), and `per_lane` lists exactly the receipt's lanes, each a valid lane
  entry whose outcome is passing (`Clean`, `Skipped`, or only informational
  findings);
- `schema_version` is 1;
- `source_digest`, `policy_digest`, `toolchain_digest`, and
  `cargo_lock_digest` are 64-character lowercase hex, and each matches its
  `--expect-*` value when one is given;
- `scope` is `Edit`, `Prepush`, or `Release`, and the receipt's lanes are
  exactly that scope's lanes (§4), with no lane listed twice;
- every lane has a 64-character lowercase hex `evidence_digest` and
  `clean: true`.

These are structural checks. The command does not recompute any digest
from the workspace. To bind a receipt to a workspace, pass that
workspace's `policy-audit` digest as `--expect-policy-digest`. JSON output:
`{"valid", "scope", "lane_count", "issues": [...]}`; human output prints
`Receipt Verification: VALID|INVALID (...)` and one line per issue. Exit 0
when valid, 1 when invalid. Input that is not JSON is exit 3, with a
message that names the file and contains `not a Titania report` and
`failed to parse report JSON`. JSON that is not a Pass report, including
`{}` and an unknown variant, is not exit 3: it is an invalid receipt
(exit 1) with the issue ``report variant is `<variant>`, expected `Pass` ``
(`Unknown` when there is no string `variant`).

---

## 13. Moon Integration

### .moon/toolchains.yml

```yaml
rust:
  plugin: 'https://github.com/moonrepo/plugins/releases/download/rust_toolchain-v1.0.9/rust_toolchain.wasm'
  version: 'nightly-2026-04-27'
  binstallVersion: '1.27.0'
  bins:
    - 'cargo-deny@0.20.2'
    - 'cargo-dylint@6.6.0'
    - 'dylint-link@6.6.0'
  syncToolchainConfig: true
```

The pinned Rust plugin installs the `cargo-binstall` bootstrap using its
published lockfile, independently of the workspace nightly and lockfile.

The Titania repository's Moon graph fetches the locked Cargo dependencies
before running tasks that use `--frozen`. This fetch is not Moon-cacheable:
restoring a task result cannot populate a fresh Cargo home.

### .moon/tasks/all.yml (titania-check-managed)

```yaml
# Create hermetic CARGO_HOME / RUSTUP_HOME symlinks (§9.5).
# Uses script: (not command:) because the > redirect requires shell syntax.
setup-hermetic:
  script: 'titania-check setup-hermetic > /dev/null'
  toolchains: [rust]
  options: { runInCI: true }
  inputs: ['@globs(sources)']

# Lane runners — each invokes titania-check run-lane
titania-fmt:
  command: 'titania-check run-lane fmt'
  toolchains: [rust]
  options: { runInCI: true }
  inputs: ['@globs(sources)', 'rustfmt.toml', '.titania/**', '!.titania/cache/**', '!.titania/out/**']

titania-compile:
  command: 'titania-check run-lane compile'
  env:
    CARGO_TARGET_DIR: '${workspace.root}/.titania/cache/compile'
  toolchains: [rust]
  options: { runInCI: true }
  inputs: ['@globs(sources)', 'Cargo.toml', 'Cargo.lock', '.cargo/**', 'rust-toolchain.toml']

titania-clippy:
  command: 'titania-check run-lane clippy'
  env:
    CARGO_TARGET_DIR: '${workspace.root}/.titania/cache/clippy'
  toolchains: [rust]
  deps: [':titania-compile']
  options: { runInCI: true }
  inputs: ['@globs(sources)', 'clippy.toml', 'Cargo.toml', '.titania/**', '!.titania/cache/**', '!.titania/out/**']

titania-ast-grep:
  command: 'titania-check run-lane ast-grep'
  options: { cache: false, runInCI: true }
  inputs: ['@globs(sources)']

titania-dylint:
  command: 'titania-check run-lane dylint'
  toolchains: [rust]
  options: { cache: false, runInCI: true }
  inputs: ['@globs(sources)']

titania-panic-scan:
  # Compatibility artifact only; Rust panic rules are Dylint-owned.
  command: 'titania-check run-lane panic-scan'
  options: { runInCI: true }
  inputs: ['@globs(sources)']

titania-policy-scan:
  command: 'titania-check run-lane policy-scan'
  deps: [':setup-hermetic']
  env:
    CARGO_HOME: '${workspace.root}/.titania/hermetic/cargo-home'
    RUSTUP_HOME: '${workspace.root}/.titania/hermetic/rustup-home'
  options: { cache: false, runInCI: true }
  inputs: ['Cargo.toml', '**/Cargo.toml', '.cargo/**', '.titania/**', '!.titania/cache/**', '!.titania/out/**']

titania-test:
  command: 'titania-check run-lane test'
  env:
    CARGO_TARGET_DIR: '${workspace.root}/.titania/cache/test'
  toolchains: [rust]
  deps: [':titania-compile']
  options: { cache: false, runInCI: true }
  inputs: ['@globs(sources)', '@globs(tests)']

titania-deny:
  command: 'titania-check run-lane deny'
  options: { cache: false, runInCI: true }
  inputs: ['Cargo.lock', 'deny.toml']

titania-build:
  command: 'titania-check run-lane build'
  env:
    CARGO_TARGET_DIR: '${workspace.root}/.titania/cache/release'
  toolchains: [rust]
  deps: [':titania-compile']
  options: { cache: false, runInCI: true }
  inputs: ['@globs(sources)']
  outputs: ['.titania/out/release/build.json']

# Composite gates
gate-edit:
  command: 'titania-check aggregate --scope edit'
  deps: [':titania-fmt', ':titania-compile', ':titania-clippy', ':titania-ast-grep', ':titania-dylint', ':titania-panic-scan', ':titania-policy-scan']
  options: { cache: false, runInCI: true }

gate-prepush:
  command: 'titania-check aggregate --scope prepush'
  deps: [':gate-edit', ':titania-test', ':titania-deny']
  options: { cache: false, runInCI: true }

gate-release:
  script: 'titania-check aggregate --scope release && titania-check verify-production-proofs'
  deps: [':gate-prepush', ':titania-build']
  options: { cache: false, runInCI: true }
```

The direct and aggregate `--scope release` commands produce lane reports;
they do not authorize shipping. In Titania's own graph, the uncached `verus`
task always runs under `moon ci`, and `gate-release` invokes the same
production verifier after release aggregation passes. Configure
`TITANIA_VERUS_ROOT` with the pinned official distribution and install the
matching Rustup toolchain. KHI and verifier fixtures are supporting checks,
not substitutes for the receipt proof.

The broad `.titania/**` input keeps every versioned Titania policy/profile
change in Moon's task hash. The adjacent negated globs exclude regenerated
lane cache/output trees so a prior run cannot self-hash stale Cargo or report
artifacts.

### Cache layers

| Layer | Tool | Scope |
|---|---|---|
| 1 | sccache (rustc artifacts) | Global, all Rust projects |
| 2 | bazel-remote (Moon task outputs, AC+CAS) | Per-machine, all Moon projects |
| 3 | Cargo incremental (per-lane `CARGO_TARGET_DIR`) | Per-lane, per-repo |

Per-lane `CARGO_TARGET_DIR` breaks cargo lock contention. sccache recovers
duplicate-compile cost across lanes. Without sccache, expect ~3-4x compile
wall-time vs shared target dir.

---

## 14. Distribution

### Binary installation

```bash
# Primary: cargo-binstall (pre-built binary + dylint library)
cargo binstall titania-check

# Alternative: cargo install (builds from source)
cargo install titania-check
```

Both install the `titania-check` binary AND the co-located `libtitania_dylint`
library (`.so`/`.dylib`/`.dll`).

### Workspace adoption

```bash
cargo generate titania/template
```

The template provides:
- `.moon/workspace.yml`
- `.moon/toolchains.yml`
- `.moon/tasks/all.yml` (from §13)
- `.titania/profiles/strict-ai/policy.toml`
- `.titania/profiles/strict-ai/exceptions.toml`
- `.cargo/config.toml` (sccache wrapper hook, shipped commented as an opt-in — uncomment `rustc-wrapper = "sccache"` on machines with sccache installed; §4 makes sccache strongly recommended, not hard-required, so the template does not activate the wrapper by default)
- `clippy.toml`
- `rustfmt.toml`
- `deny.toml`
- `rust-toolchain.toml` (Moon-managed)
- `Cargo.toml` with `[workspace.lints]` from §9.1
- `.gitignore` excluding regenerated Titania/Moon/Cargo scratch state

### Prerequisites

- Moon v2+ (orchestration)
- Rust toolchain (Moon-managed)
- `cargo-dylint` (for dylint lane)
- sccache (strongly recommended)
- bazel-remote (optional — team cache)

`titania-check doctor --scope <scope>` verifies presence.

---

## 15. Definition of Done

Titania-check v1 is done when:

1. `titania-check --scope edit` runs fmt, compile, clippy, ast-grep, dylint,
   panic-scan, and policy-scan lanes via Moon.
2. `titania-check --scope prepush` adds test and cargo-deny lanes.
3. `titania-check --scope release` adds release build.
4. Each lane writes typed findings to `.titania/out/<scope>/<lane>.json`
   with schema versioning and atomic writes.
5. `titania-check aggregate --scope <scope>` reads lane outputs and produces
   a typed `Report` JSON per §11.1.
6. The report schema is stable (schema_version=1), versioned, machine-readable,
   and separates code findings from gate/tool failures.
7. The `strict-ai` policy forbids first-party unsafe, unwrap/expect, panic
   macros, unchecked indexing, unchecked arithmetic, unapproved lint
   suppressions, imperative loops, excessive nesting, architecture import
   violations, and core `Result<T, String>`.
8. All policy exceptions live in `.titania/profiles/strict-ai/exceptions.toml`
   with owner, reason, expiry, and review.
9. `titania-check doctor --scope <scope>` reports tools and versions per §12.
10. `cargo generate titania/template` produces a working workspace that passes
    `titania-check --scope prepush` out of the box.
11. Titania-check's own repository passes `titania-check --scope release`.
12. The dylint library loads correctly via `[workspace.metadata.dylint]`.
13. Clippy findings are normalized to typed Findings with `CLIPPY_*` rule IDs; rustc lints and compile errors in the same stream use `RUSTC_*` / `RUSTDOC_*`.
14. Cargo-deny findings are normalized to typed Findings with `DENY_*` rule IDs.

### Killer demo

An AI writes Rust with an unbounded `loop` retry and `.unwrap()`:

```rust
loop {
    if done() {
        break;
    }
    let value = next().unwrap();
}
```

`titania-check --scope edit` rejects with two typed findings:
- `BOUNDED_EXECUTION_UNBOUNDED_LOOP` (from ast-grep) with `RepairHint::RequiresHumanReview`
- `CLIPPY_UNWRAP_USED` (from clippy, normalized) with `RepairHint::RequiresHumanReview`

The AI repairs. The gate passes and emits a `QualityReceipt` with
schema_version=1 and source/policy/toolchain digests.

---

## 16. Deferred to v1.5+ (Roadmap)

These items are explicitly out of scope for v1. Listed to prevent scope creep.

### v1.5 — Kani panic-freedom + cargo-mutants

- `GateScope::Full` variant unlocked
- `cargo kani` lane — Kani harnesses on parsing/dispatch/arithmetic
- `cargo mutants` lane — mutation testing with checked-in baseline
- Panic-freedom proofs replace lint heuristics on critical paths
- `PROOF_KANI_*` and `MUTANT_SURVIVED` rule families

**Forward declarations (v1 erratum).** The v1 codebase contains the
type-level surface of this roadmap item ahead of the features themselves:
`Lane` carries `Kani` and `Mutants` variants beyond the ten lanes listed
in §4; `SkipReason` carries a fifth variant, `ToolUnavailable(ToolKind)`;
the repair catalog carries the `PROOF_KANI_*` and `MUTANT_*` rule rows; and
`explain` synthesizes answers for those rule families, including per-harness
`PROOF_KANI_*` identifiers. These are forward declarations, not v1 features.
No v1 scope (`Edit`, `Prepush`, `Release`) selects the `Kani` or `Mutants`
lanes; no v1 gate outcome, report, or receipt can contain them; they execute
only when a lane is invoked individually through `run-lane`. They are
retained so that v1.5 can activate the lanes without a breaking change to
the `Lane` or `SkipReason` types or to the schema_version 1 wire format —
the same forward-compatibility posture §4 takes for future `GateScope`
variants. Their presence in the v1 codebase is intentional and is not a
conformance defect; §4's lane table and skip-reason list remain the
normative description of the v1 gate surface.

### v2.0 — Flux refinement types + architecture crate-graph enforcement

- `cargo flux` lane — Flux annotations on domain newtypes
- guppy-based crate graph enforcement (§6.1 of VISION)
- Type-level invariant proofs
- `PROOF_FLUX_*` rule family

### v2.5 — Verus functional correctness + `deep` scope

- `GateScope::Deep` variant unlocked
- `cargo verus` lane — Verus specs on pure domain logic
- Miri, sanitizers, cargo-fuzz
- `PROOF_VERUS_*` rule family

### v3.0 — Safety-critical profile + release evidence

- `strict-critical-rust` profile (future direction — not specified in v1)
- Ferrocene support
- cargo-auditable, cargo-cyclonedx, Syft, OSV-Scanner
- SBOM + audit trail

### Post-v3.0 — Team scale

- cargo-vet, cargo-geiger, cargo-machete, cargo-audit
- Shuttle/Loom concurrency verification
- Antithesis deterministic simulation
- Anti-circular meta-policy enforcement
- Persistent Receipt ledger (SQLite)
- Multiple policy profiles

---

## 17. Component Map

### Crates (first-party)

| Crate | Responsibility | Depends on |
|---|---|---|
| `titania-check` (bin) | CLI entrypoint, subcommand dispatch | all below |
| `titania-core` | Domain types: Report, Finding, Lane, Receipt, all primitives | (none) |
| `titania-policy` | strict-ai policy loading, validation, digest, exceptions | `titania-core` |
| `titania-lanes` | Lane runner implementations | `titania-core`, `titania-policy` |
| `titania-dylint` | dylint library (loaded by clippy driver) | (none — standalone cdylib) |
| `titania-output` | Report JSON serialization, doctor, explain | `titania-core` |
| `titania-aggregate` | Reads lane outputs, assembles Report, computes Receipt | `titania-core` |

**Note:** `titania-dylint` is a `cdylib` crate (compiles to `.so`/`.dylib`/`.dll`).
It does not depend on `titania-core` because it runs inside the clippy driver
process and communicates via dylint's own types.

### Template repository

| Path | Purpose |
|---|---|
| `titania/template` | `cargo generate` template for workspace adoption |

---

## 18. FAQ / Public Positioning

### What is Titania?

Titania is the highly opinionated Rust QA fairy for AI-assisted development.
It runs locally and in CI, shells out to proven Rust tools, and turns their
results into typed findings, repair hints, policy digests, and reproducible
evidence receipts.

The public promise is simple: AI can write Rust fast; Titania makes it prove it
did not hallucinate the basics.

### Is Titania an AI tool?

Yes, but not a chatbot.

Titania is AI infrastructure. It gives humans and AI coding agents the same
deterministic local feedback loop: run the Moon-powered QA gate, receive stable
machine-readable failures, repair against rule IDs, and prove the final state
with a receipt.

The goal is not to prompt the model harder. The goal is to make bad AI output
mechanically obvious before it leaves the laptop.

### Why Rust only?

See [`WHY_RUST_ONLY.md`](./WHY_RUST_ONLY.md) for the full product argument.

Because Titania is built around one opinion: if teams are going to push AI code
hard, Rust is the best place to extract useful speed without accepting the usual
quality collapse.

Titania is intentionally not polyglot. Polyglot QA sounds broad, but it usually
collapses into the lowest common denominator: lint some files, run some tests,
parse some logs, and hope the dynamic/runtime failures are caught later. Titania
chooses depth over breadth. It targets one language where the compiler, package
manager, linter ecosystem, type system, and verification tools can be composed
into a much sharper local gate.

Rust is uniquely useful for AI-assisted coding because the language turns many
AI mistakes into concrete, repairable failures:

- the compiler rejects ownership, borrowing, lifetime, trait, exhaustiveness,
  and type errors before code runs
- `Result` and `Option` make failure paths explicit instead of relying on
  unchecked exceptions, nulls, or ambient runtime behavior
- `Send`, `Sync`, lifetimes, and ownership rules expose concurrency and aliasing
  mistakes that agents frequently gloss over in looser languages
- enums, pattern matching, and exhaustive state modeling make workflow gaps
  visible to humans and machines
- newtypes, typestates, and domain-specific constructors let teams make illegal
  states unrepresentable instead of asking reviewers to remember every rule
- clippy gives agents a dense stream of idiomatic, machine-actionable feedback
- rustfmt removes formatting bikeshedding from both humans and agents
- cargo metadata gives a uniform workspace/package graph to inspect
- cargo-deny, cargo-audit, cargo-vet, cargo-geiger, cargo-machete, and related
  tools give supply-chain and dependency checks a coherent substrate
- cargo-nextest, Miri, Loom, sanitizers, fuzzing, and property tests give Rust a
  broad testing/analysis ladder beyond normal unit tests
- Kani, Flux, Verus, and related tools provide a credible path from lint gates
  toward actual proof obligations on the same language

That combination matters for AI. LLMs are good at producing plausible code;
they are much weaker at knowing whether the code's hidden assumptions are valid.
Rust gives Titania more surfaces where hidden assumptions become explicit:

- a panic becomes a rule ID, not a surprise runtime faceplant
- an unchecked index becomes a clippy finding, not a latent production bug
- a missing error variant becomes a domain-model review issue
- a sloppy stringly-typed ID becomes a newtype obligation
- a bypass attribute becomes policy evidence, not invisible reviewer debt
- an architectural import leak becomes a deterministic finding
- a dependency or license issue becomes a typed supply-chain failure

This is the shift-left thesis: AI supplies speed; Rust supplies friction in the
right places; Titania packages that friction into a local, deterministic QA
loop. The goal is not to make writing Rust effortless. The goal is to make AI
write better Rust by forcing it through a language and toolchain that refuse to
accept many common hallucinations.

Rust also has enough reach to justify focusing deeply. Teams can use it for
CLIs, backend services, web frontends through WASM/native UI frameworks,
embedded systems, data infrastructure, developer tools, low-level systems, and
performance-critical libraries. A Rust-only QA gate is therefore not a toy niche;
it can cover a large part of a serious software stack while preserving one
coherent quality model.

Titania is not saying every team must rewrite everything in Rust. It is saying
that when a team chooses Rust for AI-assisted development, Titania can be much
more rigorous than a generic language-agnostic CI wrapper because it can lean on
Rust-specific semantics, Cargo metadata, clippy diagnostics, Rust verification
tools, and type-driven design.

Titania may run inside many CI hosts, and it may coexist with non-Rust systems,
but the code it judges is Rust. That boundary keeps the product honest, sharp,
and mechanically enforceable.

### Why Moon CI/CD?

Because Titania is not trying to become a second-rate build system.

Moon is open source, runs locally, is written in Rust, and already provides the
hard CI/CD substrate: task graphs, dependency ordering, caching, affected-file
detection, workspace awareness, local/CI parity, and reporting hooks. Titania
uses Moon as the execution engine so Titania can focus on strict Rust QA policy,
typed findings, exception handling, receipts, and hallucination-resistant
automation.

Moon runs the DAG. Titania brings the wand, the rulebook, and the axe.

### Why not build a custom DAG engine?

Because that is not Titania's unique value in v1.

A custom DAG engine would force Titania to own scheduling, parallelism,
cancellation, cache invalidation, output restoration, affected-file detection,
cross-platform process handling, logs, artifacts, and CI annotations. Moon
already fights that war. Titania v1 is better if it is excellent on top of one
strong CI/CD substrate instead of mediocre across five homegrown abstractions.

### What if I do not like Moon?

Then Titania v1 is probably not for you.

Moon is the v1 orchestration substrate. Titania may expose an internal seam for
future CI engines, but the public v1 contract is Moon-powered on purpose.

### Why these coding rules?

Because Titania is opinionated on purpose.

The default policy targets codebases where reliability, reviewability,
AI-assisted development, and mechanical QA matter more than personal style
preferences. That means strict linting, fewer escape hatches, typed errors,
explicit failure modes, limited panic surfaces, source-shape rules, architecture
boundaries, and structured evidence.

### Can teams change the rules?

Yes, but changes must be explicit.

Titania ships one strict default policy. Teams may declare policy overrides and
exceptions, but Titania records those files, includes them in `policy_digest`,
and makes weakened policy visible in the receipt. If a team weakens the rules,
the evidence must prove that the rules were weakened.

### Why run locally?

Because waiting for remote CI to discover obvious failure is slow, noisy, and
expensive.

Titania treats the developer laptop as the first CI/CD layer. The same Moon
tasks should run locally and remotely, minimizing local/remote drift by making
Moon config, tool versions, policy files, and receipts explicit.

### Why not just GitHub Actions?

GitHub Actions is an execution environment. It is not a Rust QA policy, not a
typed finding model, not a local-first evidence system, and not a deterministic
repair loop for AI agents.

Titania does not use GitHub Actions. Moon and Titania define the quality
contract, and the same Moon tasks run on a developer machine and in CI;
whatever schedules the CI run invokes Moon and retains the Report and lane
artifacts as its evidence.

### Why not just clippy, cargo-deny, cargo-nextest, ast-grep, and friends?

Titania does not replace those tools. It weaponizes them together.

The value is one opinionated policy, one Moon DAG, one normalized report, one
exception model, one receipt, and one public contract for humans and AI agents
to repair against.

### Why shell out to libraries and tools instead of reimplementing everything?

Because the more proven tools Titania can compose safely, the better.

Titania should spend its complexity budget on typed domain modeling, process
evidence, policy digesting, finding normalization, and Moon integration — not on
rewriting cargo-deny, cargo-nextest, clippy, rustfmt, or a task scheduler.

### What does Titania catch?

Titania v1 targets common AI-generated and rushed-human Rust failures:

- unwrap/expect/panic happy-path lies
- unchecked indexing and unchecked arithmetic
- sloppy error modeling such as `Result<T, String>` in core code
- imperative source shapes where typed workflows are expected
- lint suppressions and policy bypasses
- architecture boundary violations
- formatting, compile, clippy, test, build, and supply-chain failures
- non-reproducible local-vs-CI behavior

### Is Titania security tooling?

Titania is QA and evidence tooling, not a security boundary.

It can run supply-chain checks, unsafe-code checks, policy scans, and strict
lint gates, but it does not sandbox malicious code. Cargo commands may execute
repository build scripts and tests. Titania improves quality evidence; it does
not make untrusted code safe to run.

### Is Titania only for AI-generated code?

No.

Titania is useful for human-written Rust too. AI just makes the need obvious:
hallucinated code exploits weak CI boundaries brutally. Titania gives both
humans and agents a stricter boundary with typed failures and receipts.

### What is "verification sprinkles"?

It is the playful wrapper around the serious mechanism.

The fairy dust is Moon tasks, clippy, cargo-deny, ast-grep, dylint,
panic-scan, policy-scan, typed JSON, policy digests, and evidence receipts.
Cute wrapper. Sharp teeth.

### What is explicitly not promised by v1?

v1 does not prove functional correctness, whole-program panic-freedom,
memory-safety beyond Rust's normal guarantees, malicious-code containment, or
safety certification. Those require later verification batches and, for
regulated domains, an external IV&V lifecycle.

---

## 19. References

- [`VISION.md`](./VISION.md) — the grand ambition
- Moon v2 skill — `.agents/skills/moon-v2/SKILL.md`
- Holzman Rust skill — `.agents/skills/holzman-rust/SKILL.md`
- Functional Rust skill — `.agents/skills/functional-rust/SKILL.md`
- ast-grep documentation — https://ast-grep.github.io/
- dylint documentation — https://github.com/trailofbits/dylint
