# Deterministic simulation for Tokio crates

Titania's `policy-scan` lane requires every crate that runs on Tokio to prove
its timing behaviour deterministically. A crate that talks to the network gets
a [turmoil](https://github.com/tokio-rs/turmoil) simulation test; a crate that
only uses Tokio's clock gets a test on a paused clock. The check is static: it
reads `Cargo.toml` files and source syntax trees, compiles nothing and runs
nothing, so it adds milliseconds to `moon run titania:gate-edit` and fails
before any test lane starts.

## The rule

For each `[package]` manifest with `tokio` in `[dependencies]` or
`[target.*.dependencies]`, the scan reads the crate's runtime sources (files
under `src/`, minus test-only modules) and sorts the crate by what they do:

| Runtime sources | Needs | Rule when missing |
|---|---|---|
| Network I/O: `TcpStream`, `TcpListener`, `UdpSocket`, `Unix*` sockets, `tokio::net`, or `hyper`, `hyper_util`, `reqwest`, `tonic`, `h2`, `quinn`, `axum` | `turmoil` in `[dev-dependencies]` and a live turmoil simulation test | `ASYNC_TOKIO_WITHOUT_TURMOIL`, then `ASYNC_TURMOIL_SIM_MISSING` |
| `tokio::time` and no network I/O | a live test on a paused clock, or a turmoil simulation | `ASYNC_TOKIO_CLOCK_NOT_PAUSED` |
| Neither (tasks, channels, locks, files only) | nothing | Pass |

`tokio` only in `[dev-dependencies]` is not applicable (a test-only runtime).
Tokio counts however it is declared: a plain version, an inline table,
`tokio.workspace = true`, a rename such as `rt = { package = "tokio" }`, or a
target-specific table. The finding points at the `tokio` line of the crate's
own `[dependencies]` table, not at a `[workspace.dependencies]` entry above it.

Test-only code never decides the category. Skipped: anything under `tests/`,
`benches/` or `examples/`; items marked `#[test]` or `#[tokio::test]`; items and
modules under `#[cfg(test)]` or `#[cfg(any(test, ...))]` (so
`feature = "test-support"` helpers stay out); and the files those
`#[cfg(test)] mod name;` declarations pull in, with everything below them.
`#[cfg(not(test))]` code still counts.

A source file "runs a simulation" when its syntax tree shows both of these:

- a call to `turmoil::Builder::new()`, or to `Builder::new()` in a file that
  imports `Builder` from `turmoil` (`tokio::runtime::Builder::new_current_thread`
  or another crate's `Builder` does not count), and
- a `#[test]` function, not marked `#[ignore]`, that calls `.run()`, so the
  simulation actually runs under `cargo test`.

A test "runs on a paused clock" when it is a live `#[test]` or `#[tokio::test]`
function that either is `#[tokio::test(start_paused = true)]` or calls
`tokio::time::pause()`.

Files are parsed with the same tree-sitter grammar as the `ast-grep` lane, so
text in comments and strings never counts. A simulation whose result is thrown
away with `let _ =` is already rejected by the `let_underscore_must_use` lint
that the policy scan requires. A manifest that is not valid TOML but mentions
`tokio`, or a runtime source file that is unreadable or over 1 MiB, fails
closed with `ASYNC_TURMOIL_SIM_MISSING`. Sources are walked with the same
bounded walker the other lanes use (nested workspaces skipped), and only crates
that declare Tokio are walked at all.

All three rules are `Reject` findings, so they block every gate scope. A crate that
truly cannot be simulated takes a dated exception in
`.titania/profiles/strict-ai/exceptions.toml`, like any other rule:

```toml
[[exceptions]]
rule_id = "ASYNC_TOKIO_WITHOUT_TURMOIL"
path = "crates/cli/Cargo.toml"
owner = "your-team"
reason = "Thin CLI shim around crates/transport, whose sockets are covered by its own turmoil simulation."
expires_on = "2027-06-30"
review = "tn-xxxx"
```

`titania-check explain ASYNC_TOKIO_WITHOUT_TURMOIL` prints the catalog entry.

## Writing the simulation

Keep protocol logic generic over Tokio's I/O traits, and let the test inject
turmoil's simulated network. The working example in
[`examples/turmoil-echo`](../examples/turmoil-echo) does exactly this:

- `src/lib.rs` exposes `echo_line<S: AsyncRead + AsyncWrite + Unpin>`, which
  knows nothing about sockets.
- `tests/echo_sim.rs` builds a seeded `turmoil::Builder`, adds a `server` host
  bound to `turmoil::net::TcpListener`, and drives it from a client. It covers
  a seeded run, a sweep over 16 seeds, and a network partition that is repaired
  mid-test.

Run it with:

    moon run titania:sim-example

## Why turmoil and not madsim

Both are good deterministic simulators. Titania defaults to turmoil because it
fits the gate's own rules:

- **No build flags.** madsim swaps Tokio for its own runtime when the crate is
  built with `--cfg madsim`, set through `RUSTFLAGS` or `.cargo/config.toml`.
  Titania's policy scan rejects exactly those bypasses
  (`BYPASS_ENV_RUSTFLAGS`, `BYPASS_CARGO_CONFIG_FLAGS`), so madsim would need
  standing exceptions to the gate's anti-bypass rules.
- **Plain dev-dependency.** turmoil is an ordinary `[dev-dependencies]` entry
  from the tokio-rs organisation that runs on the real Tokio runtime. There is
  no `[patch]` of `tokio`, so `Cargo.lock`, `cargo deny` and `cargo vet` see one
  Tokio, and `clippy::multiple_crate_versions` stays quiet.
- **Ordinary tests.** Simulations are `#[test]` functions run by
  `titania-check --scope prepush` like any other test, with no second build.

madsim simulates more of the process (it also intercepts `std` time and
randomness). A crate that needs that level of control can use madsim and take a
dated exception for the two rules above.
