use vstd::prelude::*;

#[path = "../../crates/titania-core/src/receipt/schema.rs"]
mod production;

verus! {

fn schema_version_matches_wire(schema_version: u32) -> (supported: bool)
    ensures
        supported == (schema_version == 2),
{
    production::is_supported_receipt_schema_version(schema_version)
}

}

fn main() {}
