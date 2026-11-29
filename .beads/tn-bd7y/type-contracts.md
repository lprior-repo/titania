# Type contracts

Inventory, input snapshot, verifier outcome and eligibility remain separate. A path match or exit code is not an eligibility constructor. Do not deserialize an eligibility token from the run log. Keep selection immutable once verification starts; detect mutation through the end of the attempt.
