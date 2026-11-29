# Executed proof evidence

| Scope | Raw evidence | Observed result |
|---|---|---|
| R2 Verus native and body inversion | evidence/verus-receipt-{native,mutated}-traced.{stdout,stderr,status} | 0: 3 verified; 1: production postcondition rejected |
| R2 Flux native and body inversion | evidence/flux-receipt-{native,mutated}-traced.{stdout,stderr,status} | 0: 2 checked with no trust exemptions; 1: production refinement rejected |
| R1 Kani selector | evidence/kani-required_receipt_has_exact_production_authority-final.{txt,status} | 0; exact/one changed ASCII byte, both roles; unwind 39 |
| R2 Kani predicate | evidence/kani-receipt.{txt,status} | 0; all u32, 2 reachability covers |
| R4 Kani decision | evidence/kani-verifier_success_requires_complete_positive_result-native-assert.{txt,status} | 0; typed result, not parsing or OS execution |
| R1 registry ASan | evidence/fuzz_proof_registry-verified.{txt,status} | 0; 1,994,754 executions; 5s request, 4096 bytes |
| R4 verdict ASan | evidence/fuzz_verifier_verdict-verified.{txt,status} | 0; 752,557 executions; 5s request, 4096 bytes |
| R2 production serde | evidence/receipt-{property,v2}.txt | One matched behavior test in each command, exit 0 |
| R1/R3/R4 operator behavior | evidence/final-enforcement.{txt,status}; evidence/final-ci/{inputs.json,status.json,verus.stdout,verus.stderr,verdict.json}; evidence/moon-proof-missing-tool.{txt,status} | Production CLI, actual Moon release after passing aggregation, output cap, process timeout, three late input changes denied, exact final CI input identity |
