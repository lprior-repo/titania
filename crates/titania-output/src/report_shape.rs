use serde_json::Value;
use thiserror::Error;
use titania_core::ReportKind;

pub const REPORT_VARIANTS: [&str; 4] = ["Pass", "Reject", "PolicyError", "InputError"];

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReportShapeError {
    #[error("input is not a Titania report: expected a JSON object, found {found}")]
    NotAnObject { found: &'static str },
    #[error("input is not a Titania report: missing string field `variant`")]
    MissingVariant,
    #[error(
        "input is not a Titania report: unknown variant `{variant}`; expected one of Pass, Reject, PolicyError, InputError"
    )]
    UnknownVariant { variant: String },
    #[error("input is not a Titania report: {variant} report is missing required field `{field}`")]
    MissingField { variant: &'static str, field: &'static str },
    #[error("input is not a Titania report: field `{field}` must be {expected}, found {found}")]
    WrongFieldType { field: &'static str, expected: &'static str, found: &'static str },
    #[error("input is not a Titania report: `{field}[{index}]` must be an object, found {found}")]
    WrongElementType { field: &'static str, index: usize, found: &'static str },
}

#[derive(Debug, Error)]
pub enum ReportInputError {
    #[error("input is not a Titania report: failed to parse report JSON: {0}")]
    InvalidJson(#[source] serde_json::Error),
    #[error(transparent)]
    Shape(Box<ReportShapeError>),
}

impl From<ReportShapeError> for ReportInputError {
    fn from(error: ReportShapeError) -> Self {
        Self::Shape(Box::new(error))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    ObjectArray,
    Object,
    String,
}

impl FieldKind {
    const fn expected(self) -> &'static str {
        match self {
            Self::ObjectArray => "an array of objects",
            Self::Object => "an object",
            Self::String => "a string",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct FieldRule {
    name: &'static str,
    kind: FieldKind,
    required: bool,
}

const fn required(name: &'static str) -> FieldRule {
    FieldRule { name, kind: FieldKind::ObjectArray, required: true }
}

const fn optional(name: &'static str, kind: FieldKind) -> FieldRule {
    FieldRule { name, kind, required: false }
}

const SCOPE: FieldRule = optional("scope", FieldKind::String);

const PASS_FIELDS: [FieldRule; 5] = [
    required("per_lane"),
    optional("receipt", FieldKind::Object),
    optional("code_findings", FieldKind::ObjectArray),
    optional("gate_failures", FieldKind::ObjectArray),
    SCOPE,
];

const REJECT_FIELDS: [FieldRule; 5] = [
    required("code_findings"),
    required("gate_failures"),
    required("per_lane"),
    optional("diagnostics", FieldKind::ObjectArray),
    SCOPE,
];

const DIAGNOSTIC_FIELDS: [FieldRule; 5] = [
    required("diagnostics"),
    optional("code_findings", FieldKind::ObjectArray),
    optional("gate_failures", FieldKind::ObjectArray),
    optional("per_lane", FieldKind::ObjectArray),
    SCOPE,
];

pub fn parse_json_input(raw: &str) -> Result<Value, ReportInputError> {
    serde_json::from_str(raw).map_err(ReportInputError::InvalidJson)
}

pub fn parse_report_json(raw: &str) -> Result<Value, ReportInputError> {
    let value = parse_json_input(raw)?;
    check_report_shape(&value)?;
    Ok(value)
}

pub fn check_report_shape(value: &Value) -> Result<(), ReportShapeError> {
    let kind = report_kind_of(value)?;
    fields_for(kind).iter().try_for_each(|rule| check_field(value, kind, *rule))
}

#[must_use]
pub fn shape_defect(value: &Value) -> Option<ReportShapeError> {
    match report_kind_of(value) {
        Err(error) => Some(error),
        Ok(kind) => fields_for(kind)
            .iter()
            .filter(|rule| value.get(rule.name).is_some())
            .find_map(|rule| check_field(value, kind, *rule).err()),
    }
}

pub fn report_kind_of(value: &Value) -> Result<ReportKind, ReportShapeError> {
    let Some(object) = value.as_object() else {
        return Err(ReportShapeError::NotAnObject { found: json_kind(value) });
    };
    let Some(variant) = object.get("variant").and_then(Value::as_str) else {
        return Err(ReportShapeError::MissingVariant);
    };
    report_kind_from_name(variant)
        .ok_or_else(|| ReportShapeError::UnknownVariant { variant: variant.to_owned() })
}

#[must_use]
pub fn report_kind_from_name(name: &str) -> Option<ReportKind> {
    match name {
        "Pass" => Some(ReportKind::Pass),
        "Reject" => Some(ReportKind::Reject),
        "PolicyError" => Some(ReportKind::PolicyError),
        "InputError" => Some(ReportKind::InputError),
        _ => None,
    }
}

#[must_use]
pub const fn report_kind_name(kind: ReportKind) -> &'static str {
    match kind {
        ReportKind::Pass => "Pass",
        ReportKind::Reject => "Reject",
        ReportKind::PolicyError => "PolicyError",
        ReportKind::InputError => "InputError",
    }
}

#[must_use]
pub const fn report_kind_severity(kind: ReportKind) -> u8 {
    match kind {
        ReportKind::Pass => 0,
        ReportKind::Reject => 1,
        ReportKind::PolicyError => 2,
        ReportKind::InputError => 3,
    }
}

const fn fields_for(kind: ReportKind) -> &'static [FieldRule] {
    match kind {
        ReportKind::Pass => &PASS_FIELDS,
        ReportKind::Reject => &REJECT_FIELDS,
        ReportKind::PolicyError | ReportKind::InputError => &DIAGNOSTIC_FIELDS,
    }
}

fn check_field(report: &Value, kind: ReportKind, rule: FieldRule) -> Result<(), ReportShapeError> {
    match report.get(rule.name) {
        Some(field) => check_field_value(rule, field),
        None if rule.required => Err(ReportShapeError::MissingField {
            variant: report_kind_name(kind),
            field: rule.name,
        }),
        None => Ok(()),
    }
}

fn check_field_value(rule: FieldRule, field: &Value) -> Result<(), ReportShapeError> {
    let wrong_type = || ReportShapeError::WrongFieldType {
        field: rule.name,
        expected: rule.kind.expected(),
        found: json_kind(field),
    };
    match rule.kind {
        FieldKind::ObjectArray => {
            field.as_array().map_or_else(|| Err(wrong_type()), |items| check_elements(rule, items))
        }
        FieldKind::Object => field.as_object().map(|_| ()).ok_or_else(wrong_type),
        FieldKind::String => field.as_str().map(|_| ()).ok_or_else(wrong_type),
    }
}

fn check_elements(rule: FieldRule, items: &[Value]) -> Result<(), ReportShapeError> {
    items.iter().enumerate().find(|(_, item)| !item.is_object()).map_or(Ok(()), |(index, item)| {
        Err(ReportShapeError::WrongElementType { field: rule.name, index, found: json_kind(item) })
    })
}

const fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use titania_core::ReportKind;

    use super::{
        REPORT_VARIANTS, ReportInputError, ReportShapeError, check_report_shape, parse_report_json,
        report_kind_from_name, report_kind_name, report_kind_severity, shape_defect,
    };

    fn minimal(variant: &str) -> serde_json::Value {
        match variant {
            "Pass" => json!({ "variant": "Pass", "per_lane": [] }),
            "Reject" => json!({
                "variant": "Reject",
                "code_findings": [],
                "gate_failures": [],
                "per_lane": []
            }),
            other => json!({ "variant": other, "diagnostics": [] }),
        }
    }

    #[test]
    fn every_report_variant_with_its_fields_is_accepted() {
        let results: Vec<_> =
            REPORT_VARIANTS.iter().map(|variant| check_report_shape(&minimal(variant))).collect();
        assert_eq!(results, vec![Ok(()), Ok(()), Ok(()), Ok(())]);
    }

    #[test]
    fn a_shape_defect_is_a_wrong_field_and_not_a_missing_one() {
        assert_eq!(shape_defect(&json!({ "variant": "Reject", "code_findings": [] })), None);
        assert_eq!(
            shape_defect(&json!({ "variant": "Reject", "per_lane": {} })),
            Some(ReportShapeError::WrongFieldType {
                field: "per_lane",
                expected: "an array of objects",
                found: "an object"
            })
        );
        assert_eq!(shape_defect(&json!({})), Some(ReportShapeError::MissingVariant));
    }

    #[test]
    fn non_object_input_is_rejected_with_its_kind() {
        assert_eq!(
            check_report_shape(&json!([1, 2])),
            Err(ReportShapeError::NotAnObject { found: "an array" })
        );
        assert_eq!(
            check_report_shape(&json!(null)),
            Err(ReportShapeError::NotAnObject { found: "null" })
        );
    }

    #[test]
    fn missing_or_non_string_variant_is_rejected() {
        assert_eq!(check_report_shape(&json!({})), Err(ReportShapeError::MissingVariant));
        assert_eq!(
            check_report_shape(&json!({ "variant": 1 })),
            Err(ReportShapeError::MissingVariant)
        );
    }

    #[test]
    fn unknown_variant_is_rejected_by_name() {
        assert_eq!(
            check_report_shape(&json!({ "variant": "pass" })),
            Err(ReportShapeError::UnknownVariant { variant: String::from("pass") })
        );
    }

    #[test]
    fn each_variant_requires_its_own_fields() {
        let cases = [
            (json!({ "variant": "Pass" }), "Pass", "per_lane"),
            (json!({ "variant": "Reject" }), "Reject", "code_findings"),
            (
                json!({ "variant": "Reject", "code_findings": [], "per_lane": [] }),
                "Reject",
                "gate_failures",
            ),
            (
                json!({ "variant": "Reject", "code_findings": [], "gate_failures": [] }),
                "Reject",
                "per_lane",
            ),
            (json!({ "variant": "PolicyError" }), "PolicyError", "diagnostics"),
            (json!({ "variant": "InputError", "per_lane": [] }), "InputError", "diagnostics"),
        ];
        cases.iter().for_each(|(report, variant, field)| {
            assert_eq!(
                check_report_shape(report),
                Err(ReportShapeError::MissingField { variant, field }),
                "{report}"
            );
        });
    }

    #[test]
    fn wrong_typed_fields_are_rejected_with_the_found_kind() {
        let cases = [
            (
                json!({ "variant": "Reject", "code_findings": null, "gate_failures": [], "per_lane": [] }),
                "code_findings",
                "an array of objects",
                "null",
            ),
            (
                json!({ "variant": "Reject", "code_findings": [], "gate_failures": "compile failed", "per_lane": [] }),
                "gate_failures",
                "an array of objects",
                "a string",
            ),
            (
                json!({ "variant": "Pass", "per_lane": {} }),
                "per_lane",
                "an array of objects",
                "an object",
            ),
            (
                json!({ "variant": "Pass", "per_lane": [], "receipt": [] }),
                "receipt",
                "an object",
                "an array",
            ),
            (
                json!({ "variant": "PolicyError", "diagnostics": 3 }),
                "diagnostics",
                "an array of objects",
                "a number",
            ),
            (
                json!({ "variant": "InputError", "diagnostics": [], "scope": 1 }),
                "scope",
                "a string",
                "a number",
            ),
        ];
        cases.iter().for_each(|(report, field, expected, found)| {
            assert_eq!(
                check_report_shape(report),
                Err(ReportShapeError::WrongFieldType { field, expected, found }),
                "{report}"
            );
        });
    }

    #[test]
    fn non_object_array_elements_are_rejected_by_index() {
        let report = json!({
            "variant": "Reject",
            "code_findings": [{}, "x"],
            "gate_failures": [],
            "per_lane": []
        });
        assert_eq!(
            check_report_shape(&report),
            Err(ReportShapeError::WrongElementType {
                field: "code_findings",
                index: 1,
                found: "a string"
            })
        );
    }

    #[test]
    fn invalid_json_message_names_both_the_contract_and_the_parse_failure() {
        let error = parse_report_json("{\"variant\":").expect_err("truncated JSON must not parse");
        assert!(matches!(error, ReportInputError::InvalidJson(_)));
        let message = error.to_string();
        assert!(message.starts_with("input is not a Titania report: "), "{message}");
        assert!(message.contains("failed to parse report JSON"), "{message}");
    }

    #[test]
    fn shape_errors_surface_through_parse_report_json() {
        let error = parse_report_json("{\"variant\":\"Reject\"}").expect_err("bare Reject");
        assert_eq!(
            error.to_string(),
            "input is not a Titania report: Reject report is missing required field `code_findings`"
        );
    }

    #[test]
    fn kind_names_round_trip_and_severity_follows_merge_order() {
        let kinds =
            [ReportKind::Pass, ReportKind::Reject, ReportKind::PolicyError, ReportKind::InputError];
        let names: Vec<_> = kinds.iter().map(|kind| report_kind_name(*kind)).collect();
        assert_eq!(names, REPORT_VARIANTS.to_vec());
        let round_trip: Vec<_> =
            names.iter().filter_map(|name| report_kind_from_name(name)).collect();
        assert_eq!(round_trip, kinds.to_vec());
        let severities: Vec<_> = kinds.iter().map(|kind| report_kind_severity(*kind)).collect();
        assert_eq!(severities, vec![0, 1, 2, 3]);
    }
}
