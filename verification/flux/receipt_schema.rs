#[path = "../../crates/titania-core/src/receipt/schema.rs"]
mod production;

#[flux_rs::attrs::spec(fn(schema_version: u32) -> bool[schema_version == 2])]
pub fn schema_version_matches_wire(schema_version: u32) -> bool {
    production::is_supported_receipt_schema_version(schema_version)
}
