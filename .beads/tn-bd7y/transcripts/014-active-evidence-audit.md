# Active-context evidence audit

The active session ran the byte, exit, manifest and evidence-pointer audit. Output:

```text
15 required proof rows and 15 distinct refinement rows; all 30 evidence pointers open; archived logs matched original bytes
final-enforcement: exit 0
verus-receipt-native-traced: exit 0
verus-receipt-mutated-traced: exit 1
flux-receipt-native-traced: exit 0
flux-receipt-mutated-traced: exit 1
kani-receipt: exit 0
kani-required_receipt_has_exact_production_authority-final: exit 0
kani-verifier_success_requires_complete_positive_result-native-assert: exit 0
fuzz_proof_registry-verified: exit 0
fuzz_verifier_verdict-verified: exit 0
moon-proof-missing-tool: exit 1
initial-authentic-pass: native exit 0; gate exit 0; verdict pass
late-policy-drift: native exit 0; gate exit 1; verdict deny
late-payload-drift: native exit 0; gate exit 1; verdict deny
late-rust-drift: native exit 0; gate exit 1; verdict deny
fresh-pass-after-restoring-inputs: native exit 0; gate exit 0; verdict pass
```
