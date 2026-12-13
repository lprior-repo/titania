use serde_json::Value;
use thiserror::Error;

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
}

pub fn check_report_shape(value: &Value) -> Result<(), ReportShapeError> {
    let Some(object) = value.as_object() else {
        return Err(ReportShapeError::NotAnObject { found: json_kind(value) });
    };
    let Some(variant) = object.get("variant").and_then(Value::as_str) else {
        return Err(ReportShapeError::MissingVariant);
    };
    if REPORT_VARIANTS.contains(&variant) {
        return Ok(());
    }
    Err(ReportShapeError::UnknownVariant { variant: variant.to_owned() })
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

    use super::{REPORT_VARIANTS, ReportShapeError, check_report_shape};

    #[test]
    fn every_report_variant_is_accepted() {
        let results: Vec<_> = REPORT_VARIANTS
            .iter()
            .map(|variant| check_report_shape(&json!({ "variant": variant })))
            .collect();
        assert_eq!(results, vec![Ok(()), Ok(()), Ok(()), Ok(())]);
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
}
