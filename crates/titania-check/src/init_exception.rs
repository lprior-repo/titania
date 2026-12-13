use std::{fs, io, path::Path};

use titania_policy::{ExceptionDraft, append_exception_toml, build_exception_toml};

use crate::{
    CliDisposition, EXIT_PASS, EXIT_POLICY_ERROR, args::InitExceptionOptions, atomic_file,
    profile_paths,
};

pub(crate) fn run(root: &Path, options: &InitExceptionOptions) -> CliDisposition {
    let today = match titania_lanes::time_util::utc_today() {
        Ok(today) => today,
        Err(error) => {
            return CliDisposition::internal_error(format!(
                "InternalError: cannot compute UTC date: {error}"
            ));
        }
    };
    let draft = ExceptionDraft {
        rule_id: &options.rule_id,
        path: &options.path,
        owner: &options.owner,
        reason: &options.reason,
        review: &options.review,
        days: options.days,
    };
    let toml = match build_exception_toml(&draft, &today) {
        Ok(text) => text,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    if options.write {
        return append_exception_file(root, &toml, &today);
    }
    CliDisposition::report(toml, EXIT_PASS)
}

fn append_exception_file(root: &Path, toml: &str, today: &str) -> CliDisposition {
    let path = profile_paths::exceptions_file(root);
    if let Some(parent) = path.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return CliDisposition::internal_error(format!(
            "InternalError: cannot create {}: {error}",
            parent.display()
        ));
    }
    let existing = match read_existing(&path) {
        Ok(text) => text,
        Err(error) => {
            return CliDisposition::internal_error(format!(
                "InternalError: cannot read {}: {error}",
                path.display()
            ));
        }
    };
    let combined = match append_exception_toml(&existing, toml, today) {
        Ok(text) => text,
        Err(error) => {
            return CliDisposition::report(format!("PolicyError: {error}"), EXIT_POLICY_ERROR);
        }
    };
    if let Err(error) = atomic_file::write_atomically(&path, &combined) {
        return CliDisposition::internal_error(format!(
            "InternalError: cannot write {}: {error}",
            path.display()
        ));
    }
    CliDisposition::report(format!("Appended exception entry to {}", path.display()), EXIT_PASS)
}

fn read_existing(path: &Path) -> Result<String, io::Error> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(content),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}
