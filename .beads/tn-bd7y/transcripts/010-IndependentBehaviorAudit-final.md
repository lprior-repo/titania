# Control-plane result from IndependentBehaviorAudit

Source: agent://IndependentBehaviorAudit; full invocation history: history://IndependentBehaviorAudit. Captured after reviewer completion.

**Plan: APPROVED as amended in the handoff. Suite: APPROVED for the repaired snapshot.** All three findings are fixed with evidence; no remaining behavior blocker in this recheck. Confidence: 0.99.

- **Late drift and freshness:** `late-drift-cbdeodma` records five genuine Verus executions, each exiting 0 with three obligations verified. The CLI nevertheless denied late policy, `version.json`, and Rust identity drift with the expected durable reasons. After restoration, a distinct native execution produced a new PASS; the driver checked that the original PASS remained unchanged through all three denials.
- **Process-status precedence:** The gate now calls the same adjudicator exercised by the worker regression. A frame that decodes successfully on its own produces exactly `Failed` on exit 17 and `TimedOut` on timeout. The scoped log records all three worker tests passing.
- **Wrong registry role:** The CLI test changes only the selected receipt row and asserts the exact missing-production-obligation reason and path. All 25 CLI tests passed.

The on-disk planned-obligation rows I read still point to the CLI target alone; the plan approval is for the explicit amended mapping, not those stale references. No edits or reruns.
