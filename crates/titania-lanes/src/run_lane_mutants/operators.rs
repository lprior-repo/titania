use titania_core::MutantOperator;

use super::error::MutantsLaneError;

pub(super) fn operator_for_raw(
    genre: &str,
    name: &str,
    replacement: &str,
) -> Result<MutantOperator, MutantsLaneError> {
    match genre {
        "BinaryOperator" => binary_operator(name),
        "UnaryOperator" => unary_operator(name),
        "FnValue" => Ok(fn_value_operator(replacement)),
        "MatchArm" => Ok(MutantOperator::MatchArmDelete),
        "MatchArmGuard" => Ok(MutantOperator::MatchGuardReplace),
        "StructField" => Ok(MutantOperator::StructFieldDelete),
        _ => Err(MutantsLaneError::UnknownOperator {
            name: Box::from(name),
            genre: Box::from(genre),
            raw: Box::from(name),
        }),
    }
}

const BINARY_OPERATOR_PATTERNS: &[(&str, MutantOperator)] = &[
    ("replace == with !=", MutantOperator::EqualReplace),
    ("replace != with ==", MutantOperator::NotInserted),
    ("replace && with ||", MutantOperator::AndOr),
    ("replace || with &&", MutantOperator::AndOr),
];

/// Classifies a binary-operator mutant by the operator cargo-mutants
/// replaced, read from `replace <from> with <to>` in its name.
fn binary_operator(name: &str) -> Result<MutantOperator, MutantsLaneError> {
    if let Some((_, operator)) =
        BINARY_OPERATOR_PATTERNS.iter().find(|(pattern, _)| name.contains(pattern))
    {
        return Ok(*operator);
    }
    replaced_binary_operator(name).and_then(binary_operator_family).ok_or_else(|| {
        MutantsLaneError::UnknownOperator {
            name: Box::from(name),
            genre: Box::from("BinaryOperator"),
            raw: Box::from(name),
        }
    })
}

fn replaced_binary_operator(name: &str) -> Option<&str> {
    let (_, after) = name.split_once("replace ")?;
    let (from, _) = after.split_once(" with ")?;
    Some(from)
}

fn binary_operator_family(from: &str) -> Option<MutantOperator> {
    match from {
        "==" => Some(MutantOperator::EqualReplace),
        "!=" => Some(MutantOperator::NotInserted),
        "&&" | "||" => Some(MutantOperator::AndOr),
        "<" | ">" | "<=" | ">=" => Some(MutantOperator::RelationalReplace),
        "+" | "-" | "*" | "/" | "%" | "+=" | "-=" | "*=" | "/=" | "%=" => {
            Some(MutantOperator::ArithmeticOpFlip)
        }
        "&" | "|" | "^" | "<<" | ">>" | "&=" | "|=" | "^=" | "<<=" | ">>=" => {
            Some(MutantOperator::BitwiseOpFlip)
        }
        _ => None,
    }
}

fn unary_operator(name: &str) -> Result<MutantOperator, MutantsLaneError> {
    if name.contains("delete !") || name.contains("delete -") {
        Ok(MutantOperator::RemoveNegation)
    } else {
        Err(MutantsLaneError::UnknownOperator {
            name: Box::from(name),
            genre: Box::from("UnaryOperator"),
            raw: Box::from(name),
        })
    }
}

fn fn_value_operator(replacement: &str) -> MutantOperator {
    if replacement == "1" {
        MutantOperator::IntegerPlusOne
    } else if replacement == "-1" {
        MutantOperator::IntegerMinusOne
    } else {
        MutantOperator::DefaultReplace
    }
}

pub(super) fn relative_mutant_path<'a>(
    package: &str,
    file: &'a str,
) -> Result<&'a str, MutantsLaneError> {
    titania_core::relative_mutant_path(package, file).ok_or_else(|| {
        MutantsLaneError::PathOutsidePackage {
            name: Box::from(""),
            file: Box::from(file),
            package: Box::from(package),
        }
    })
}

#[cfg(test)]
mod tests {
    use titania_core::MutantOperator;

    use super::{
        binary_operator, binary_operator_family, fn_value_operator, operator_for_raw,
        relative_mutant_path, unary_operator,
    };

    #[test]
    fn binary_operator_classifies_known_patterns() {
        assert_eq!(
            binary_operator("replace == with != in foo")
                .unwrap_or_else(|error| panic!("known pattern must succeed: {error}")),
            MutantOperator::EqualReplace
        );
        assert_eq!(
            binary_operator("replace != with == in bar")
                .unwrap_or_else(|error| panic!("known pattern must succeed: {error}")),
            MutantOperator::NotInserted
        );
        assert_eq!(
            binary_operator("replace && with || in baz")
                .unwrap_or_else(|error| panic!("known pattern must succeed: {error}")),
            MutantOperator::AndOr
        );
        assert_eq!(
            binary_operator("replace || with && in qux")
                .unwrap_or_else(|error| panic!("known pattern must succeed: {error}")),
            MutantOperator::AndOr
        );
        assert_eq!(
            binary_operator("replace + with - in add")
                .unwrap_or_else(|error| panic!("known pattern must succeed: {error}")),
            MutantOperator::ArithmeticOpFlip
        );
        assert_eq!(
            binary_operator("replace * with / in mul")
                .unwrap_or_else(|error| panic!("known pattern must succeed: {error}")),
            MutantOperator::ArithmeticOpFlip
        );
    }

    #[test]
    fn binary_operator_unknown_pattern_fails_typed_infra() {
        let result = binary_operator("replace is_cargo_package_char -> bool with true");
        assert!(result.is_err(), "unknown binary pattern must surface typed error, not coerce");
    }

    #[test]
    fn binary_operator_does_not_coerce_unknown_to_arithmetic_op_flip() {
        let result = binary_operator("replace Foo with Bar");
        let Err(error) = result else {
            panic!("unknown binary pattern must fail closed");
        };
        let debug = format!("{error:?}");
        assert!(debug.contains("UnknownOperator"), "{debug}");
    }

    #[test]
    fn unary_operator_classifies_delete_negation() {
        assert_eq!(
            unary_operator("delete ! in is_foo")
                .unwrap_or_else(|error| panic!("known pattern must succeed: {error}")),
            MutantOperator::RemoveNegation
        );
    }

    #[test]
    fn unary_operator_unknown_fails_typed_infra() {
        assert!(unary_operator("delete == in foo").is_err());
    }

    #[test]
    fn fn_value_classifies_integer_literal_replacements() {
        assert_eq!(fn_value_operator("1"), MutantOperator::IntegerPlusOne);
        assert_eq!(fn_value_operator("-1"), MutantOperator::IntegerMinusOne);
        assert_eq!(fn_value_operator("0"), MutantOperator::DefaultReplace);
        assert_eq!(fn_value_operator("true"), MutantOperator::DefaultReplace);
        assert_eq!(fn_value_operator("Default::default()"), MutantOperator::DefaultReplace);
    }

    #[test]
    fn operator_for_raw_routes_genre_to_classifier() {
        assert_eq!(
            operator_for_raw("BinaryOperator", "replace == with !=", "true")
                .unwrap_or_else(|error| panic!("classified binary must succeed: {error}")),
            MutantOperator::EqualReplace
        );
        assert_eq!(
            operator_for_raw("UnaryOperator", "delete ! in flag", "true")
                .unwrap_or_else(|error| panic!("classified unary must succeed: {error}")),
            MutantOperator::RemoveNegation
        );
        assert_eq!(
            operator_for_raw("FnValue", "replace foo -> i32 with 1", "1")
                .unwrap_or_else(|error| panic!("classified FnValue must succeed: {error}")),
            MutantOperator::IntegerPlusOne
        );
    }

    #[test]
    fn operator_for_raw_unknown_genre_fails_typed_infra() {
        let result = operator_for_raw("FutureGenre", "replace guard", "true");
        assert!(result.is_err(), "unknown genre must surface typed error");
    }

    #[test]
    fn operator_for_raw_classifies_cargo_mutants_27_genres() {
        let cases = [
            (
                "MatchArm",
                "src/a.rs:1:1: delete match arm \"x\" in f",
                MutantOperator::MatchArmDelete,
            ),
            (
                "MatchArmGuard",
                "src/a.rs:1:1: replace match guard x > 1 with true in f",
                MutantOperator::MatchGuardReplace,
            ),
            (
                "StructField",
                "src/a.rs:1:1: delete field days from struct Draft expression in f",
                MutantOperator::StructFieldDelete,
            ),
            (
                "BinaryOperator",
                "src/a.rs:1:1: replace > with >= in f",
                MutantOperator::RelationalReplace,
            ),
            (
                "BinaryOperator",
                "src/a.rs:1:1: replace <= with > in f",
                MutantOperator::RelationalReplace,
            ),
            (
                "BinaryOperator",
                "src/a.rs:1:1: replace % with / in f",
                MutantOperator::ArithmeticOpFlip,
            ),
            (
                "BinaryOperator",
                "src/a.rs:1:1: replace + with * in f",
                MutantOperator::ArithmeticOpFlip,
            ),
            (
                "BinaryOperator",
                "src/a.rs:1:1: replace | with ^ in f",
                MutantOperator::BitwiseOpFlip,
            ),
            (
                "BinaryOperator",
                "src/a.rs:1:1: replace &= with |= in f",
                MutantOperator::BitwiseOpFlip,
            ),
            ("UnaryOperator", "src/a.rs:1:1: delete - in f", MutantOperator::RemoveNegation),
        ];
        for (genre, name, expected) in cases {
            let got = operator_for_raw(genre, name, "")
                .unwrap_or_else(|error| panic!("{genre} {name} must classify: {error}"));
            assert_eq!(got, expected, "{genre} {name}");
        }
    }

    #[test]
    fn relative_mutant_path_strips_crates_prefix_for_matching_package() {
        let path = relative_mutant_path("titania-core", "crates/titania-core/src/lib.rs")
            .unwrap_or_else(|error| panic!("matching package prefix must succeed: {error}"));
        assert_eq!(path, "src/lib.rs");
    }

    #[test]
    fn relative_mutant_path_returns_bare_path_without_crates_prefix() {
        let path = relative_mutant_path("titania-core", "src/lib.rs")
            .unwrap_or_else(|error| panic!("bare path must succeed: {error}"));
        assert_eq!(path, "src/lib.rs");
    }

    #[test]
    fn relative_mutant_path_strips_dot_slash_prefix() {
        let path = relative_mutant_path("titania-core", "./src/lib.rs")
            .unwrap_or_else(|error| panic!("./ prefix must succeed: {error}"));
        assert_eq!(path, "src/lib.rs");
    }

    #[test]
    fn binary_operator_family_names_logical_and_equality_operators() {
        assert_eq!(binary_operator_family("=="), Some(MutantOperator::EqualReplace));
        assert_eq!(binary_operator_family("!="), Some(MutantOperator::NotInserted));
        assert_eq!(binary_operator_family("&&"), Some(MutantOperator::AndOr));
        assert_eq!(binary_operator_family("||"), Some(MutantOperator::AndOr));
        assert_eq!(binary_operator_family("=>"), None);
    }

    #[test]
    fn relative_mutant_path_rejects_paths_that_leave_the_package() {
        for file in [
            "./crates/other/src/lib.rs",
            "././crates/other/src/lib.rs",
            ".//crates/other/src/lib.rs",
            "crates/titania-core/../other/src/lib.rs",
            "../other/src/lib.rs",
            "/abs/src/lib.rs",
        ] {
            assert!(relative_mutant_path("titania-core", file).is_err(), "{file}");
        }
        assert_eq!(
            relative_mutant_path("titania-core", "./crates/titania-core/src/lib.rs").ok(),
            Some("src/lib.rs")
        );
    }
}
