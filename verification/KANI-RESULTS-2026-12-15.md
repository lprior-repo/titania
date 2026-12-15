# Kani lane results, 2026-12-15

Kani 0.68.0 (CBMC 6.11.0), 4 cores and 15 GB of memory, each harness run alone
with a 7-minute limit.

## New harnesses: titania-check argument parsing and dispatch

File: crates/titania-check/src/args/parse.rs, module `kani_proofs` (cfg(kani)).

| Harness | Result | Time |
|---|---|---|
| parse_lane_accepts_every_file_stem | pass | 4 s |
| parse_lane_rejects_short_unknown_input_exactly | pass | 26 s |
| parse_scope_is_exact | pass | 57 s |
| parse_emit_is_exact | pass | 24 s |
| parse_warn_days_matches_decimal_value | pass | 14 s |
| parse_warn_days_rejects_overflow | pass | 20 s |
| parse_subcommand_unknown_head_is_rejected | pass | 260 s |

Symbolic strings are kept on the stack (`from_utf8` over a fixed array);
building them with `String::push` ran this machine out of memory.

## Existing harnesses: titania-core

Pass (11): receipt_schema_is_exact, lane_name_rejects_empty_string,
lane_name_rejects_nul_byte, lane_digest_rejects_passed_greater_than_scanned,
lane_digest_accepts_passed_not_greater_than_scanned,
recorded_target_root_rejects_empty_string,
recorded_target_root_rejects_relative_path,
recorded_target_root_rejects_nul_byte,
recorded_target_root_accepts_absolute_path, kani_harness_id_invalid_first
(116 s), kani_kani_lane_name_roundtrip (132 s).

No verdict within 7 minutes (7): kani_harness_id_valid_bounded,
kani_harness_id_invalid_body_and_fixed, kani_mutants_diff_first_half,
kani_mutants_diff_second_half, kani_mutants_diff_all_active_fixed,
kani_mutants_diff_mixed_boundary_fixed, outcome_wire_serialise_bounded.
None failed; they need a bigger machine (the lane allows 24 GB) or tighter
bounds. Note the lane's per-package limit is 600 s, so a whole-package run of
titania-core will not finish inside it as the harnesses stand.
