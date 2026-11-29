# Workflow

Select and validate inventory → bind production scope and identify inputs → execute pinned verifier under a bounded timeout → retain raw evidence and recheck input identity → pass only on successful verified production result. Missing/mismatched inputs, interrupted/verifier-failed results, and failed evidence writes are terminal rejection. Release must not be cacheable as a substitute for a fresh successful check.
