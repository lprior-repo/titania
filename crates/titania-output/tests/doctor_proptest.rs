use proptest::prelude::*;
use titania_output::doctor::manifest_names_titania_dylint;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn commented_dylint_metadata_never_registers_as_configured(
        lib_name in prop_oneof![
            Just("titania-dylint"),
            Just("titania_dylint"),
            Just("libtitania_dylint"),
        ],
        pkg_name in "[a-z][a-z0-9_-]{1,12}",
    ) {
        let toml = format!(
            "[package]\nname = \"{pkg_name}\"\n# [workspace.metadata.dylint]\n# libraries = [{{ path = \"crates/{lib_name}\" }}]\n"
        );
        prop_assert!(!manifest_names_titania_dylint(&toml));
    }

    #[test]
    fn unrelated_section_mentioning_titania_dylint_does_not_satisfy_metadata(
        lib_name in prop_oneof![
            Just("titania-dylint"),
            Just("titania_dylint"),
            Just("libtitania_dylint"),
        ],
        other_lib in "[a-z][a-z0-9_-]{1,10}",
    ) {
        prop_assume!(!other_lib.contains("titania"));
        let toml = format!(
            "[workspace.metadata.dylint]\nlibraries = [{{ path = \"crates/{other_lib}\" }}]\n[dependencies]\n{lib_name} = \"1.0\"\n"
        );
        prop_assert!(!manifest_names_titania_dylint(&toml));
    }

    #[test]
    fn valid_dylint_metadata_table_or_inline_table_is_detected(
        lib_name in prop_oneof![
            Just("titania-dylint"),
            Just("titania_dylint"),
            Just("libtitania_dylint.so"),
        ],
        inline_form in any::<bool>(),
    ) {
        let toml = if inline_form {
            format!(
                "[workspace.metadata]\ndylint = {{ libraries = [{{ path = \"crates/{lib_name}\" }}] }}\n"
            )
        } else {
            format!(
                "[workspace.metadata.dylint]\nlibraries = [{{ path = \"crates/{lib_name}\" }}]\n"
            )
        };
        prop_assert!(manifest_names_titania_dylint(&toml));
    }
}
