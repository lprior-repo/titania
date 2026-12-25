use titania_policy::{
    AppendExceptionError, ExceptionError, PruneError, append_exception_toml, parse_exceptions,
    parse_iso_days, prune_expired_exceptions,
};

const TODAY: &str = "2026-06-15";

fn entry(path: &str, expires_on: &str) -> String {
    format!(
        "[[exceptions]]\nrule_id = \"BYPASS_ALLOW_ATTR\"\npath = \"{path}\"\nowner = \"alice\"\nreason = \"why\"\nexpires_on = \"{expires_on}\"\nreview = \"PR-1\"\n"
    )
}

fn active(path: &str) -> String {
    entry(path, "2026-12-31")
}

fn expired(path: &str) -> String {
    entry(path, "2020-01-01")
}

#[test]
fn signed_date_parts_are_not_dates() {
    for signed in ["+999-+1-+1", "+026-01-01", "2026-+1-01", "2026-01-+1", "2026-01--1"] {
        assert_eq!(parse_iso_days(signed), None, "{signed}");
    }
    assert!(parse_iso_days("0999-01-01").is_some());
}

#[test]
fn exception_text_refuses_control_and_reordering_characters() {
    let with = |field: &str, text: &str| {
        let value = match field {
            "owner" => "owner = \"alice\"",
            "review" => "review = \"PR-1\"",
            _ => "reason = \"why\"",
        };
        let toml = active("src/lib.rs").replace(value, &format!("{field} = \"{text}\""));
        parse_exceptions(&toml, TODAY)
    };
    for field in ["owner", "reason", "review"] {
        for hostile in ["a\\u001b[2Kb", "a\\u202eb", "a\\u200bb", "a\\u007fb"] {
            match with(field, hostile) {
                Err(ExceptionError::InvalidField { field: found, .. }) => assert_eq!(found, field),
                other => panic!("{field} {hostile}: {other:?}"),
            }
        }
        assert!(with(field, "Zoë, “flight” team — §9.8").is_ok());
    }
    assert!(with("reason", "first line\\n\\tsecond line").is_ok());
    assert!(with("owner", "alice\\nKept exceptions: 0").is_err());
    assert!(with("review", "PR-1\\nPolicy digest: 0").is_err());
}

#[test]
fn append_takes_exactly_one_entry() {
    let two = format!("{}\n{}", active("src/a.rs"), active("src/b.rs"));
    for (existing, addition) in
        [("", two.as_str()), (two.as_str(), two.as_str()), ("", ""), (two.as_str(), "# note\n")]
    {
        let result = append_exception_toml(existing, addition, TODAY);
        assert!(
            matches!(
                result,
                Err(AppendExceptionError::CombinedFile(ExceptionError::InvalidField {
                    field: "exceptions",
                    ..
                }))
            ),
            "{result:?}"
        );
    }
    assert!(append_exception_toml(&two, &active("src/c.rs"), TODAY).is_ok());
}

#[test]
fn prune_keeps_the_comments_that_do_not_belong_to_a_removed_entry() {
    let file = format!(
        "# File header.\n# Second line.\n\n# about the old entry\n{}\n# about the live entry\n{}\n# section two\n\n{}\n# closing note\n",
        expired("src/old.rs"),
        active("src/live.rs"),
        expired("src/older.rs"),
    );
    let report = prune_expired_exceptions(&file, TODAY).expect("prune");
    assert_eq!((report.kept_count, report.removed_count), (1, 2));
    assert_eq!(
        report.rendered_toml,
        format!(
            "# File header.\n# Second line.\n\n\n# about the live entry\n{}\n# section two\n\n\n# closing note\n",
            active("src/live.rs")
        )
    );
}

#[test]
fn prune_leaves_a_file_without_expired_entries_as_it_is() {
    for file in [format!("# header\n\n{}# end\n", active("src/a.rs")), "# only a note\n".to_owned()]
    {
        let report = prune_expired_exceptions(&file, TODAY).expect("prune");
        assert_eq!((report.removed_count, report.rendered_toml), (0, file));
    }
}

#[test]
fn prune_refuses_a_file_that_the_gate_would_refuse() {
    let misspelled = active("src/a.rs").replace("[[exceptions]]", "[[exception]]");
    let ownerless = active("src/a.rs").replace("owner = \"alice\"\n", "");
    for bad in [misspelled, format!("{ownerless}\n{}", expired("src/b.rs"))] {
        let result = prune_expired_exceptions(&bad, TODAY);
        assert!(matches!(result, Err(PruneError::InvalidSchema(_))), "{result:?}");
    }
}
