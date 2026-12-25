use serde_json::Value;

const WORKSPACE: &str = "workspace";
const ROOT_MANIFEST: &str = "Cargo.toml";

pub(crate) struct Place {
    pub(crate) file: String,
    pub(crate) line: u64,
    pub(crate) col: u64,
}

fn file_of(payload: &Value) -> Option<&str> {
    payload.get("file").or_else(|| payload.get("path")).and_then(Value::as_str)
}

pub(crate) fn place_of(location: Option<&Value>, fallback: &str) -> Place {
    if let Some(span) = location.and_then(|loc| loc.get("Span")) {
        return Place {
            file: file_of(span).map_or(fallback, |file| file).to_owned(),
            line: span.get("line_start").and_then(Value::as_u64).map_or(1, |line| line.max(1)),
            col: span
                .get("col_start")
                .and_then(Value::as_u64)
                .map_or(0, |col| col)
                .saturating_add(1),
        };
    }
    let manifest = location.and_then(|loc| loc.get("Manifest"));
    let file = manifest
        .map_or(fallback, |payload| file_of(payload).map_or(ROOT_MANIFEST, |file| file))
        .to_owned();
    Place { file, line: 1, col: 1 }
}

pub(crate) fn subject_of(location: Option<&Value>) -> String {
    let named = |kind: &str, name_key: &str| {
        let payload = location?.get(kind)?;
        let name = payload.get(name_key)?.as_str()?;
        let version = payload.get("version")?.as_str()?;
        Some((name, version))
    };
    named("Dependency", "crate_name")
        .or_else(|| named("Tool", "name"))
        .map_or_else(|| WORKSPACE.to_owned(), |(name, version)| format!("{name}@{version}"))
}

pub(crate) fn label_of(location: Option<&Value>) -> String {
    let place = place_of(location, &subject_of(location));
    if location.is_some_and(|loc| loc.get("Span").is_some()) {
        return format!("{}:{}:{}", place.file, place.line, place.col);
    }
    place.file
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{label_of, place_of, subject_of};

    #[test]
    fn labels_tell_two_dependencies_apart() {
        let dep = |name: &str| json!({ "Dependency": { "crate_name": name, "version": "1.0.0" } });
        assert_eq!(label_of(Some(&dep("foo"))), "foo@1.0.0");
        assert_eq!(label_of(Some(&dep("bar"))), "bar@1.0.0");
        let tool = json!({ "Tool": { "name": "rustc", "version": "1.2" } });
        assert_eq!(subject_of(Some(&tool)), "rustc@1.2");
    }

    #[test]
    fn labels_of_files_and_of_nothing() {
        let span = json!({ "Span": { "file": "src/a.rs", "line_start": 0, "col_start": 4 } });
        assert_eq!(label_of(Some(&span)), "src/a.rs:1:5");
        let manifest = json!({ "Manifest": { "file": "x/Cargo.toml" } });
        assert_eq!(label_of(Some(&manifest)), "x/Cargo.toml");
        assert_eq!(label_of(Some(&json!("Workspace"))), "workspace");
        assert_eq!(place_of(None, "Cargo.toml").file, "Cargo.toml");
    }
}
