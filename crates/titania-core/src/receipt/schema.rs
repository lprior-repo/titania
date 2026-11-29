#[cfg(verus_keep_ghost)]
use vstd::prelude::verus_spec;

#[cfg_attr(verus_keep_ghost, vstd::prelude::verus_verify)]
pub const RECEIPT_ENVELOPE_SCHEMA_VERSION: u32 = 2;

#[must_use]
#[cfg_attr(
    verus_keep_ghost,
    vstd::prelude::verus_spec(supported =>
        ensures supported == (schema_version == 2),
    )
)]
#[cfg_attr(flux, flux_rs::attrs::spec(fn(schema_version: u32) -> bool[schema_version == 2]))]
pub(super) const fn is_supported_receipt_schema_version(schema_version: u32) -> bool {
    schema_version == RECEIPT_ENVELOPE_SCHEMA_VERSION
}

#[cfg(kani)]
mod kani_proofs {
    use super::is_supported_receipt_schema_version;

    #[kani::proof]
    fn receipt_schema_is_exact() {
        let version: u32 = kani::any();
        let supported = is_supported_receipt_schema_version(version);
        kani::cover!(version == 2, "Version 2 is reachable");
        kani::cover!(version != 2, "unsupported versions are reachable");
        kani::assert(supported == (version == 2), "only receipt schema 2 is supported");
    }
}
