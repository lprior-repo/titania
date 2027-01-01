# Titania

**A Moonrepo-powered Rust QA gate for AI-assisted code.**

> Moon is non-negotiable. **MOON CI/CD is the absolute foundation for all of this work.**
> AI writes code fast. Titania makes it prove it didn't hallucinate the basics.

Typed evidence. Strict policy. Fewer AI faceplants.

For the product thesis behind the Rust-only scope, see
[`WHY_RUST_ONLY.md`](./WHY_RUST_ONLY.md): **AI made code cheap. Rust makes it
cheaper to trust.**

---

Titania is a **Moonrepo-powered** Rust QA gate that runs locally and in CI.
Moon orchestrates every lane; Titania supplies the typed Rust checks Moon runs.
It shells out to proven tools (`cargo`, `clippy`, `ast-grep`, `dylint`,
`cargo-deny`), normalizes failures into typed findings, and emits
reproducible receipts — so humans and AI agents repair code against
deterministic feedback instead of vague log soup.

## Fast local TigerStyle check

```sh
titania-check tiger src/lib.rs src/model.rs
titania-check tiger --staged
```

The first command parses the named Rust files in the native executable. It
needs neither Git nor Cargo. The second checks the Git index, not the working
tree. It reads the exact old and staged object IDs with one diff and one
batched blob reader. Neither command compiles project code, invokes Moon,
needs a hosted runner or fetches dependencies. Exit codes: **0** clean,
**1** findings, **3** invalid input or unavailable Git. The input limit is
8 MiB per source blob. Use a release build of `titania-check`.

The file check reports existing problems. In staged mode an old syntax
finding can cover only one matching occurrence in the same file and scope.
Line shifts alone do not reset the baseline. Staged checks also protect
policy files, Cargo settings and existing tests, and check new tests. A
deliberate policy or existing-test edit needs owner review. For an immediate
commit check, call `exec /absolute/path/to/titania-check tiger --staged`
from your local pre-commit hook after any other required checks.

The fast pass looks for syntax including unwraps, explicit clones and selected
copy substitutes, panic macros, casts, indexing, lint suppression and functions
over 70 lines. It rejects `loop`, plain `while` and directly open ranges,
but permits `while let` and capped ranges. In core files it also checks
direct self-calls and compound assertion predicates, not assertion messages.
This is a fast rejection filter, not a compiler receipt. Same-named methods
can be flagged, and aliases, generated code or indirect effects can require
type resolution. Retain the compiler and change-review lanes below. A person
or agent with control of local Git hooks or the binary can bypass them.

Use `titania-check run-lane dylint` in the target crate for resolved calls and
multi-function cycles. Check the exit status and `.titania/out/edit/dylint.json`.
The installed plugin must match the target's Rust compiler. A mismatch is an
infrastructure failure, **not** a clean scan. The fast check needs no plugin.
To reproduce the hook acceptance suite in this repository on Unix, run
`cargo test --locked -p titania-check --test tiger_commits`. The tests make
real commits in temporary repositories without touching your index.

### Local compiler lane for Rust 1.100 projects

The fast staged check stays independent of Cargo and rustup. For projects
requiring Rust 1.100, install this optional companion alongside the ordinary
plugin. This leaves the project's stable pin intact. The Linux example assumes
cargo-dylint is installed and `titania-check` from the same revision is in
`$HOME/.local/bin`. From the Titania checkout:

```bash
pin=nightly-2026-08-21
rustup toolchain install "$pin" --profile minimal --component rustc-dev,rust-src,llvm-tools-preview
host=$(rustup run "$pin" rustc -vV | sed -n 's/^host: //p')
rustup run "$pin" cargo build --locked --release --lib -p titania-dylint --target-dir target/paired
install -m755 target/paired/release/libtitania_dylint.so \
  "$HOME/.local/bin/libtitania_dylint@$pin-$host.so"
```

From the target workspace with a current Cargo.lock:

```bash
TITANIA_DYLINT_NIGHTLY=nightly-2026-08-21 titania-check run-lane dylint
```

The lane validates rustc's commit and the sibling library's compiler stamp,
then lists all 40 expected rules and requires each exactly once at `forbid`.
The locked check covers workspace libraries, binaries and examples with default
features. Missing rules, weaker registries, conflicting `TITANIA_DYLINT_LIB`,
unknown selectors and incomplete clean runs are infrastructure failures, not
passes. Drivers are cached separately per compiler. Tested with cargo-dylint
6.2.0 and dylint_driver 6.8.0. This assumes trusted local executables, plugins
and configuration. It does not prove arbitrary program behavior, check every
feature combination or protect against replacement of the checker itself.

## What Titania Is

A **deterministic CLI and CI/CD gate first**. Agents and IDEs can invoke
it, but Titania itself is not a background copilot.

The goal is not to make AI "smarter" by prompting harder. The goal is to
make bad AI output **mechanically obvious** — every panic surface, every
`unwrap()` on a happy-path lie, every unchecked index, every stringly-typed
error becomes a typed finding with an exact file:line and a deterministic
policy citation.

No prompt magic. No "the linter didn't complain." Just structured evidence
your team can review, gate on, and accumulate over time.

## Release safety and deterministic cores

Set `overflow-checks = true` under `[profile.release]` in the workspace root.
Package overrides must not disable it. Use checked arithmetic and return a
domain error for invalid input rather than relying on an overflow trap.

Titania recognizes `src/core.rs`, `src/domain.rs`, `src/core/`, `src/domain/`, `crates/core/src/` and the
source trees of `*-core` and `*-flow` crates. The compiler checks these properties there:

- `TIGERSTYLE_ASSERTION_DENSITY` requires two checks in a function with at
  least ten lines and four top-level statements. Prefer separate guards of
  the form `if invalid { return Err(...); }`. `debug_assert!`, nested items,
  deferred closures and inline constants do not discharge that obligation.
  The separate production panic policy still applies. A count does not prove
  that predicates are independent or that every path executes them.
- `TIGERSTYLE_NONDETERMINISM` checks resolved standard library paths, including
  aliases, for direct clock reads, environment mutation, thread spawning and
  selected random-state hash constructors. Pass time and deterministic inputs
  from the I/O layer instead. This is not transitive effect analysis. Exercise
  the same seeded inputs twice and compare ordered outcomes as well.

- `TIGERSTYLE_CONST_INVARIANT` requires a compile-time invariant in modules
  declaring limit or size constants.
- `TIGERSTYLE_COMPOUND_ASSERT` and `TIGERSTYLE_DEBUG_ASSERT` reject combined
  boolean assertion conditions and debug-only checks. Keep each condition
  independently actionable. Use typed rejection for invalid external input.
- `TIGERSTYLE_RECURSION` walks the resolved local core call graph iteratively
  and reports a call that closes a cycle, including mutual recursion and local
  closure edges. `TIGERSTYLE_INDIRECT_CALL` rejects opaque function-pointer
  and dynamic calls in core. Cross-crate cycles can still escape local analysis.
- `TIGERSTYLE_UNBOUNDED_CHANNEL` rejects recognized unbounded production
  channels. Choose a bounded queue and handle backpressure explicitly.
- `TIGERSTYLE_UNBOUNDED_ITERATION` detects consumption of known open iterators
  through common adapters. Use finite ranges or enforce a cap with `take`.
  A custom iterator or a variable cap still needs a termination argument.
- `TIGERSTYLE_DEFAULTS` rejects implicit defaults, including qualified and
  aliased trait calls. Supply explicit settings from the application boundary.
- `TIGERSTYLE_NATIVE_WIDTH_FIELD` rejects native-width integers in domain
  fields. Keep the protocol width explicit and convert at slice boundaries.
- `TIGERSTYLE_RUNTIME_ALLOCATION` reports selected resolved allocation,
  capacity and collection-growth APIs. It is not a global allocator trace. Measure allocation through
  dependencies and verify capacity exhaustion and recovery on each hot path.

Use `titania-check explain TIGERSTYLE_RECURSION` to inspect a repair. The
Dylint fixture suite runs both accepted and rejected examples through rustc.
Names, layout intent, benchmark representativeness, adequate assertion coverage
and the relevance of failure simulations still need engineering review.

### Production ownership and error handling

The Dylint lane checks libraries, binaries and examples, not just deterministic
cores. It resolves Rust definitions rather than searching for method names.
Renaming an import, passing a function as a callback or moving a clone out of
an inner loop does not make the operation acceptable. Required TigerStyle
rules cannot be silenced with `allow`, `warn` or `expect`, including on
private items or through a macro.

- `OWNERSHIP_EXPLICIT_CLONE` rejects explicit standard cloning, including
  `Arc::clone`, `clone_from`, `cloned`, `to_owned`, `to_vec`, slice cloning
  and vector extension from a slice. It also recognizes string-to-string
  `to_string` and borrowed text or slice conversions to `String` or `Vec`.
  Pass a view to readers or move the owner to its last consumer. The existing
  loop and `Copy` diagnostics take precedence when applicable.
- `OWNERSHIP_RESOURCE_LEAK` rejects explicit `forget` and standard `leak`
  calls. Return the owner or release it at a defined boundary.
- `FUNC_UNWRAP_USED` covers unchecked variants too. `expect`, unwrap fallbacks
  and discarding errors via `Result::ok` have separate rules. A bare discarded
  `Result` or `drop(result)` triggers `AI_SILENT_RESULT_DROP`. Use `?` or
  handle the failure explicitly.

Compiler-generated derives and actual test modules are not explicit production
clone sites. The rules do not prove zero copying or allocation inside arbitrary
third-party calls. Test and measure those paths separately.

### Reading verification evidence

The CLI Kani harnesses bound symbolic ASCII inputs to keep model checking
tractable. Decimal exactness covers one to four digits. A separate check
covers `4294967296` through `4294967299`, just above `u32::MAX`. The
unknown-command harness checks the echoed input for heads of up to three
ASCII bytes without a leading dash. These bounds are not an unbounded proof.

For binary mutations named `replace <from> with <to>`, the original operator
identifies the family. The live lane rejects unknown operators. The outcome
reader retains its arithmetic fallback for unrecognized historical records.

## What Titania Is Not

- **Not a linter.** It's an aggregator over `clippy`, embedded `ast-grep`,
  Dylint, and native policy lanes, with typed findings and policy enforcement. The lints
  live upstream; Titania owns the opinion layer and the evidence shape.
- **Not configurable.** `strict-ai` is the policy. Opt out per-line with
  owner + reason + expiry, not by negotiating config.
- **Not a background agent.** It does not watch your IDE, your files, or
  your prompts. It runs on demand and emits a typed artifact you can
  review, gate on, and accumulate. A future `titania watch` is sugar, not
  v1 core.
- **Not a CI replacement.** It runs **inside** Moon, which is the
  orchestrator. CI systems call Moon, which calls `titania`.
- **Not a YAML pipeline.** It replaces bash-in-YAML with typed Rust
  lanes that emit structured JSON, run in a DAG, and cache by content
  hash.

## Quick Start

```bash
# Generate a new Titania workspace
cargo generate titania/template

# Verify the install
titania-check doctor

# Edit-time feedback (~seconds, the inner loop)
titania-check --scope edit

# Pre-push gate (~minutes, the PR expectation)
titania-check --scope prepush

# Titania's own Phase 1 shipping gate (from this repository)
moon run :gate-release

# Diagnose a finding
titania-check --help
```

Git hooks and CI use the same lane reports. For Titania itself, `moon ci`
always runs the uncached production receipt proof, and `moon run :gate-release`
requires a fresh proof after successful release aggregation. Neither
`titania-check --scope release` nor `aggregate --scope release` authorizes
shipping. On Linux x86-64, set `TITANIA_VERUS_ROOT` to the extracted
[official Verus 0.2026.05.05.d03e906 distribution](https://github.com/verus-lang/verus/releases/tag/release/0.2026.05.05.d03e906)
and install Rust `1.95.0-x86_64-unknown-linux-gnu` through Rustup.
Each attempt writes evidence under `.titania/out/production-proof/`. A pass
identifies the exact input manifest it verified; it does not authorize a later
build from changed inputs. Run the release gate again after any input change.
The optional KHI and verifier smoke checks run separately via
`moon run :verus-supporting` on a trusted development worker.

## CLI Reference

`titania-check --help` prints the full usage. Every command uses the same
exit codes: `0` Pass, `1` Reject, `2` PolicyError, `3` InputError, `4` or
higher for internal errors. The exact contract for each command is in
[`v1-spec.md` §12](./v1-spec.md#12-cli-surface), including the
[v1.1 additions](./v1-spec.md#v11-additions).

### Gate

| Command | What it does |
|---|---|
| `titania-check [check] [--scope edit\|prepush\|release]` | Run the scope's lanes via Moon, then aggregate. |
| `titania-check judge --base <commit>` | Check a commit in a private copy against a trusted commit. Use this for the final verdict on code an AI wrote. |
| `titania-check run-lane <lane>` | Run one lane and write its findings artifact under `.titania/out/`. |
| `titania-check aggregate --scope <scope>` | Build the Report (and the receipt on Pass) from existing lane artifacts. |
| `titania-check doctor [--scope <scope>]` | Show required tools, installed versions and paths. |
| `titania-check explain <rule-id>` | Show a rule's description, pattern, effect and repair. |
| `titania-check setup-hermetic` | Create the hermetic `CARGO_HOME` / `RUSTUP_HOME` symlinks. |

`check` and `aggregate` take `--emit json|sarif|github|junit|markdown|codeclimate|checkstyle|csv|html`
(default `json`) and `--out <path>`:

```bash
titania-check --scope edit --emit sarif --out titania.sarif   # code scanning upload
titania-check --scope prepush --emit github                   # inline PR annotations
titania-check aggregate --scope edit --emit junit --out junit.xml
```

### Rules and policy

The policy commands read the same files as the gate:
`.titania/profiles/strict-ai/policy.toml` and
`.titania/profiles/strict-ai/exceptions.toml`.

| Command | What it does |
|---|---|
| `list-rules [--prefix <id>] [--source <tool>]` | List the rule catalog. A combined source such as `ast-grep+dylint` matches either part. |
| `policy-audit [--warn-days <n>]` | Print the policy digest (equal to the receipt's `policy_digest`) and exceptions expiring within `n` days (default 14). Exit 2 on an invalid or expired entry. |
| `init-exception --rule <id> --path <p> --owner <o> --reason <r> --review <ref> [--days <n>] [--write]` | Print a validated `[[exceptions]]` entry expiring in `n` days (default 30); `--write` appends it to the exceptions file, atomically, only if the resulting file passes the gate's exceptions check (exit 2 otherwise, file unchanged). |
| `prune-exceptions [--write]` | List expired exceptions; `--write` removes them from the exceptions file atomically. |

```bash
titania-check init-exception --rule BYPASS_ALLOW_ATTR --path src/ffi.rs \
  --owner platform --reason "FFI shim until bindgen 0.71" --review PR-118 --days 30 --write
titania-check policy-audit --warn-days 30
```

### Working with reports

These commands read Report JSON written by `aggregate --emit json` (or by
`merge`, `filter` or `baseline check`). Each input to `diff`, `stats`,
`filter`, `merge`, `trend` and `baseline` must be a Titania report: an
object with a `Pass`, `Reject`, `PolicyError` or `InputError` variant and
that variant's fields (`per_lane` for Pass; `code_findings`,
`gate_failures` and `per_lane` for Reject; `diagnostics` for the error
variants), each with the right JSON type. Anything else, invalid JSON
included, is exit 3 with a `not a Titania report` message that names the
file. `verify-receipt` differs: input that is not JSON is exit 3, but JSON
that is not a Pass report (such as `{}`) is an invalid receipt, exit 1.

| Command | What it does |
|---|---|
| `diff <base.json> <curr.json> [--fail-on-regression]` | Added, resolved and unchanged findings and gate failures. A new finding, a new gate failure or a more severe variant (Pass, Reject, PolicyError, InputError) is a regression. Exit 1 on a regression when `--fail-on-regression` is set. |
| `stats <report.json>` | Finding counts by rule, lane and file, plus each lane's status. |
| `filter <report.json> [--rule <prefix>] [--lane <lane>] [--file <prefix>] [--effect <effect>]` | Keep only matching findings. |
| `merge <report.json>...` | Combine shard or multi-workspace reports; the most severe variant wins and duplicate findings collapse. |
| `trend <report.json>...` | Finding counts across an ordered series, with deltas and recurring rules. |
| `baseline create <report.json>` | Write a digest-sealed baseline of the current findings. |
| `baseline check <baseline.json> <report.json> [--fail-on-new]` | Report only findings that are not in the baseline. With `--fail-on-new`, exit by the emitted variant: 1 for a Reject (new findings or remaining gate failures), 2 for PolicyError, 3 for InputError. |
| `baseline ratchet <baseline.json> <report.json>` | Drop baseline entries that are fixed. A ratchet never adds entries. |
| `verify-receipt <report.json> [--expect-policy-digest <hex>] [--expect-source-digest <hex>] [--expect-toolchain-digest <hex>]` | Check a Pass receipt's structure, digests, clean lanes and lane coverage for its scope, and that the report carries no findings, gate failures or failing `per_lane` outcomes. Exit 1 when invalid, including JSON that is not a Pass report; exit 3 when the input is not JSON. |

`diff` and `trend` emit `human` (default), `json` or `markdown`. `stats`,
`list-rules`, `policy-audit`, `prune-exceptions`, `verify-receipt` and
`doctor` emit `human` (default) or `json`. `filter`, `merge` and
`baseline check` take any of the nine report formats (default `json`) and
`--out <path>`.

```bash
titania-check baseline create main.json --out .titania/baseline.json
titania-check baseline check .titania/baseline.json pr.json --fail-on-new --emit github
titania-check diff main.json pr.json --fail-on-regression --emit markdown
titania-check verify-receipt pass.json \
  --expect-policy-digest "$(titania-check policy-audit --emit json | jq -r .policy_digest)"
```

`verify-receipt` checks structure only. It does not recompute digests from
the workspace. Pin the digests you trust with the `--expect-*` flags.

## What Titania Catches

The boring, high-leverage things LLMs get wrong in Rust:

| LLM tell-tale | How Titania catches it |
|---|---|
| `unwrap()` / `expect()` / `unwrap_or*()` in production paths | `dylint` lane: `FUNC_*` Rust lints over typed syntax, backed by strict Clippy |
| production `assert!` / `panic!` / `todo!` / `dbg!` macros | `dylint` lane: `HOLZMAN_PANIC_*` Rust lints; `panic-scan` remains only as a clean compatibility artifact |
| Unchecked indexing (`x[i]`, `&s[0..n]`) | `clippy::indexing_slicing` + `clippy::string_slice` denied at source level |
| `Result<T, String>` (stringly-typed errors) | Domain policy rejects; only `thiserror`-typed errors allowed |
| Lossy `as` casts and arithmetic side effects | `clippy::as_conversions` + `clippy::arithmetic_side_effects` denied |
| Hidden I/O in pure functions | Layered architecture enforcement: core crate has zero async deps, I/O behind traits |
| First-party `unsafe` | `forbid(unsafe_code)` workspace-wide; `cargo geiger` blocks CI on detection |
| Unaudited dependencies | `cargo deny` (licenses, bans, advisories, sources, dupes) + `cargo vet` |
| Silent feature drift | `cargo hack check --feature-powerset` builds every combination |
| Architectural drift | `ast-grep` structural rules + `dylint` type-aware context for crate/import boundaries |
| Policy bypasses | `policy-scan` rejects `.cargo/config.toml` overrides, `[lints]` weakening, env violations |
| Async code with no deterministic tests | `policy-scan` rejects a `tokio` crate that does network I/O without a test running a `turmoil` simulation (`ASYNC_TOKIO_WITHOUT_TURMOIL`, `ASYNC_TURMOIL_SIM_MISSING`), and one that uses `tokio::time` without a paused-clock test (`ASYNC_TOKIO_CLOCK_NOT_PAUSED`); see [docs/turmoil-simulation.md](docs/turmoil-simulation.md) |

Every finding is a typed `Report → Finding → { file, line, rule, severity }`
record, not a stdout line. Aggregable, diffable, gateable.

## Judging Code You Do Not Trust

`check` is for fast local feedback: whoever wrote the code can also edit the
policy files and the results it reads. `judge` is for the final verdict:

```bash
titania-check judge --base 2806157d399e9e09f8e0d04cbfe084d69fdf0431
```

It copies the commit into a private folder, runs every lane there itself, and
compares the change with `--base`. It takes no result from a file. Run it
from a trusted place (a protected CI job, or a verifier the author cannot
reach), with a `titania-check` binary built from trusted source.

| The change | Verdict |
|---|---|
| edits, removes, ignores or loosens a test, proof, contract or expected data that already existed | rejected |
| adds a test that checks nothing, is always true, or can end the run early | rejected |
| makes a test that ran before stop running, for any reason | rejected |
| repeats the answers its tests expect in production code | rejected |
| hides code from Clippy, the tests or a reviewer | rejected |
| edits lint, dependency, toolchain, Moon or exception policy, or weakens `Cargo.toml` | rejected |
| adds a build script, a link or a proof escape hatch | rejected |
| rewrites the source while the checks run | rejected |

A person can approve one finding at a time. Approved findings stay in the
report, marked `approved:`.

```bash
titania-check judge --base <commit> --approve INTEGRITY_PROTECTED_FILE:clippy.toml
```

`exceptions.toml` cannot silence `INTEGRITY_*` rules. Problems that were
already in the base commit are not reported again.

What `judge` does not do:

- **It is not a sandbox.** Builds and tests run as your user. A test that
  attacks the judge's own process, or reads your credentials, is not stopped.
  Run the judge in a throwaway container without secrets or network.
- **It cannot tell that a contract or a test is wrong**, only that it did not
  change. Someone still has to read new contracts.
- **It cannot prove that a new test is good.** Use the `mutants` lane for that.
- **Its source checks recognise patterns, so a new trick can get past them.**
  Gaps we know of: a program's own `main.rs` can add an exit that its own tests
  call; exits that already existed or sit in a dependency are trusted; answers
  hardcoded by length, hash or range look like honest code; and `test` and
  `build` run with default features only, so code behind other features is
  linted but not tested.

## The Doctrine: `strict-ai`

Titania is **opinionated, not configurable**. The `strict-ai` policy is
the default and only profile. There is no `titania.toml` to negotiate.
You don't write your own rules; you opt in to the opinion.

> If you don't want strict Rust, don't use Titania.

- No `unwrap` / `expect` / `panic` / `todo` / `unimplemented` in production
- No first-party `unsafe` (workspace `forbid(unsafe_code)`)
- No unchecked indexing, slicing, casts, arithmetic
- No `Result<T, String>` — typed errors only
- No ambient global state, no I/O in core, no async in core
- No untested async — every `tokio` crate that touches the network ships `turmoil` simulation tests, and every one that uses Tokio's clock tests it paused
- No architectural drift — crate/import/capability boundaries enforced
- No dependency drift — lockfile pinned, supply chain scanned
- No unowned exceptions — every suppression needs owner + reason + expiry
- No warnings — zero from compiler AND static analysis

`strict-critical-rust` (medical / aerospace profile) is a **future direction
for v3.0+**, not specified yet.

## How It Runs (Moon, Not YAML)

Titania lives inside **[Moonrepo](https://moonrepo.dev)** — the polyglot
build-system and task orchestrator, not the celestial body. We are not
invoking moonbeams; we are using a deterministic build graph to make QA
evidence reproducible, cacheable, and reviewable.

**Moon** runs the DAG. **Titania** owns the Rust policy, typed findings,
and evidence receipts.

Rust CI in 2026 is still mostly:

```yaml
- run: cargo fmt --check
- run: cargo clippy -- -D warnings
- run: cargo test
- run: cargo audit
```

Six structural failures:

1. **Untyped contracts.** Exit codes and stdout. No structured findings.
2. **No verification beyond "the linter didn't complain."**
3. **No batched evidence strategy.** Green or red, nothing in between.
4. **No reproducibility.** A checkmark, not a structured record.
5. **No strict-opinion layer.** No canonical "strict Rust" policy.
6. **No architectural enforcement.** No crate/import/capability rules.

Titania replaces each:

| bash-in-YAML | Titania lane | Output |
|---|---|---|
| `cargo fmt --check` | `fmt` | `FmtFinding[]` per file |
| `cargo clippy` | `clippy` (with strict policy) | `ClippyFinding[]` per file:line |
| `cargo test` | `test` | `TestReport` per binary |
| `cargo audit` | `cargo-deny` | `AdvisoryFinding[]` |
| retired panic-scan lane | `panic-scan` | Clean compatibility artifact; Rust panic findings are emitted by `dylint` |
| (none) | `policy-scan` | `PolicyViolation[]` per file:line |
| (none) | `ast-grep` | `StructuralFinding[]` per file:line |
| (none) | `dylint` | `TypeAwareFinding[]` for bypass, functional, and panic-surface Rust policy |
| (none) | `aggregate` | `Report` + `QualityReceipt` (4 digests) |

The lanes are **Moon tasks**, declared in `.moon/tasks/all.yml`. They run
in a fixed DAG. They cache by content hash. They emit typed artifacts.
The aggregator walks the DAG, collects findings, hashes them, and writes
the receipt. A `moon ci` rerun is byte-identical to a previous green
because the input hash is in the receipt.

## Verification Batches

Titania is structured so that **batches of evidence** accumulate over
releases, not as binary gates. v1 ships structural/style evidence;
later versions add deeper layers without breaking earlier ones.

| Scope | Stages | Time | When |
|---|---|---|---|
| `edit` (v1) | shape, style, structure, architecture imports | seconds | every save |
| `prepush` (v1) | + tests, supply chain | minutes | before push / in CI |
| `release` (v1) | + reproducible build | tens of minutes | on tag |
| `full` (v1.5) | + Kani, cargo-mutants, coverage, API drift, MSRV | tens of minutes | on PR |
| `deep` (v2.5) | + Miri, sanitizers, cargo-fuzz, Verus, Loom | hours | nightly / merge |

**v1 ships `edit`, `prepush`, `release`.** `full` and `deep` are
sequenced for later releases; they require stable, scoped evidence
contracts before they can ship as gates.

## FAQ

### Is Titania a CLI, CI tool, or background agent?

Titania is a **CLI-first QA gate** that runs locally and in CI.

Developers and AI agents run it directly before commits. CI runs the
same gate remotely. Titania does not need to watch your editor or act
as a background copilot to be useful. The core value is **deterministic
feedback**: same policy, same Moon task graph, same typed findings, same
evidence receipts.

Background watching may come later (`titania watch`), but v1 is explicit,
reproducible, and scriptable.

### Why Moonrepo and not "just Cargo"?

Cargo runs builds. Moonrepo runs a **typed task graph** with content
hashing, remote caching, and DAG-aware parallel execution. Titania
needs:

- Reproducible receipts (the input hash must be in the output).
- Affected-only execution (only re-run the lanes the change touched).
- A single execution surface for local + CI (same code path, same result).

Cargo aliases can't do any of that. Moon can.

### Why not just `cargo clippy -- -D warnings`?

You can. Titania is what you get when you want **typed, evidence-bearing,
policy-cited** failures instead of exit codes, and you want the same
gate to run locally, in pre-commit, in pre-push, in CI, and in your
AI agent's tool harness.

### Is Titania for individual developers or teams?

Both. Individual devs use `titania-check --scope edit` in the inner loop.
Teams use `--scope prepush` for lane reports and Moon's release gate for
Titania's shipping decision.

## Install

Titania 1.0 ships as release binaries built by Moon on the pinned Rust
toolchain. Download the archive for your target from the
[releases page](https://github.com/lprior-repo/titania/releases), extract it,
and put `titania-check` on your `PATH`:

```bash
curl -LO https://github.com/lprior-repo/titania/releases/download/v1.0.0/titania-check-<target>.tgz
tar xzf titania-check-<target>.tgz
./titania-check doctor
```

To build from source you need the pinned toolchain
(`nightly-2026-04-27` with `rustfmt`, `clippy`, `rust-src`,
`llvm-tools-preview`, `rustc-dev` — see `rust-toolchain.toml`) and
[Moon 2.x](https://moonrepo.dev). From a checkout:

```bash
cargo install titania-check   # or: moon run :titania-build
```

The release archive co-locates the `titania-dylint` cdylib
(`libtitania_dylint.so` / `libtitania_dylint.dylib` / `titania_dylint.dll`)
with the `titania-check` binary; the clippy driver loads it for the
type-aware lanes, so no separate install step is needed.

For pre-v1 development, see [`v1-spec.md`](./v1-spec.md) for the buildable
contract and `cargo generate titania/template` for workspace adoption.

## Crate Layout

```
titania-check    CLI binary (gate, run-lane, aggregate, policy and report commands, production-proof)
titania-core     Domain types: Report, Finding, Lane, Receipt, primitives
titania-policy   strict-ai policy loading, validation, digest, exceptions
titania-lanes    Lane runner implementations
titania-dylint   dylint library (loaded by clippy driver, type-aware context)
titania-output   Report renderers (SARIF, JUnit, ...), diff/merge/baseline/receipt checks, doctor, explain
titania-aggregate Reads lane outputs, assembles Report, computes Receipt
```

`titania-dylint` is a `cdylib` (compiles to `.so`/`.dylib`/`.dll`); it
runs inside the clippy driver and adds type-aware context to the
`ast-grep` findings. The other crates are normal `rlib`s.

## Companion Docs

- [`VISION.md`](./VISION.md) — the grand ambition: JPL Power of Ten +
  Haskell + Gleam, expressed as Rust.
- [`v1-spec.md`](./v1-spec.md) — the concrete, buildable v1 contract.
- [`AGENTS.md`](./AGENTS.md) — agent workflow and skill routing.
- [`docs/turmoil-simulation.md`](./docs/turmoil-simulation.md) — the Tokio simulation-test rule and its turmoil example.

## License

Dual MIT / Apache 2.0.
