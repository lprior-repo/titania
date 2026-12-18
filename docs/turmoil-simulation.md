# Deterministic simulation for Tokio crates

Titania's `policy-scan` lane requires every crate that runs on Tokio to ship a
deterministic simulation test written with
[turmoil](https://github.com/tokio-rs/turmoil). The check is static: it reads
`Cargo.toml` files and source text, compiles nothing and runs nothing, so it adds
milliseconds to `moon run titania:gate-edit` and fails before any test lane
starts.

## The rule

For each `[package]` manifest the policy scan visits:

| Manifest and sources | Result |
|---|---|
| No `tokio` in `[dependencies]` or `[target.*.dependencies]` | Not applicable |
| `tokio` only in `[dev-dependencies]` | Not applicable (test-only runtime) |
| `tokio` without `turmoil` in `[dev-dependencies]` or `[dependencies]` | `ASYNC_TOKIO_WITHOUT_TURMOIL` |
| `tokio` and `turmoil`, but no `.rs` file in the crate runs a simulation | `ASYNC_TURMOIL_SIM_MISSING` |
| `tokio`, `turmoil`, and a simulation test | Pass |

Tokio counts however it is declared: a plain version, an inline table,
`tokio.workspace = true`, a rename such as `rt = { package = "tokio" }`, or a
target-specific table. The finding points at the `tokio` line of the manifest.

A source file "runs a simulation" when its syntax tree shows both of these:

- a call to `turmoil::Builder::new()`, or to `Builder::new()` in a file that
  imports `Builder` from `turmoil` (`tokio::runtime::Builder::new_current_thread`
  or another crate's `Builder` does not count), and
- a `#[test]` function, not marked `#[ignore]`, that calls `.run()`, so the
  simulation actually runs under `cargo test`.

The file is parsed with the same tree-sitter grammar as the `ast-grep` lane, so
text in comments and strings never counts. A simulation whose result is thrown
away with `let _ =` is already rejected by the `let_underscore_must_use` lint
that the policy scan requires. A manifest that is not valid TOML but mentions
`tokio` fails closed with `ASYNC_TURMOIL_SIM_MISSING`. The crate's sources are
walked with the same bounded walker the other lanes use (nested workspaces
skipped, files over 1 MiB ignored), and only crates that declare Tokio are
walked at all.

Both rules are `Reject` findings, so they block every gate scope. A crate that
truly cannot be simulated takes a dated exception in
`.titania/profiles/strict-ai/exceptions.toml`, like any other rule:

```toml
[[exceptions]]
rule_id = "ASYNC_TOKIO_WITHOUT_TURMOIL"
path = "crates/cli/Cargo.toml"
owner = "your-team"
reason = "Uses tokio only for a single blocking-to-async bridge with no network or timers."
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
