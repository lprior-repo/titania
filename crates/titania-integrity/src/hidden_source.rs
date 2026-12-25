use crate::{
    Change, Rule, Violation,
    source::{is_rust, is_test_path},
    token_walk::{
        Level, Meta, Place, TEST_FOLDERS, Written, attributes, components, folder_names, has_ident,
        ident, is_ident, is_production_file, is_punct, is_skipped_folder, is_test_attribute_name,
        levels, line, literal_text, ordered, resolve, split_commas, tails, walk,
    },
};
use proc_macro2::{TokenStream, TokenTree};
use std::{collections::BTreeMap, path::Path};

const RULES_FOLDER: &str = "crates/titania-lanes/src/ast_grep_lane/rules/";
const HARNESS: &[&str] = &[
    "RUST_TEST_THREADS",
    "RUST_TEST_NOCAPTURE",
    "RUST_TEST_SHUFFLE",
    "NEXTEST",
    "CARGO_TARGET_TMPDIR",
    "CARGO_MUTANTS",
    "CI",
    "GITHUB_ACTIONS",
];
const HARNESS_PREFIX: &[&str] =
    &["NEXTEST_", "CARGO_BIN_EXE_", "CARGO_MUTANTS_", "INSTA_", "PROPTEST_", "KANI"];
const HARNESS_FLAGS: &[&str] = &["--test", "--nocapture", "--test-threads"];
const ENV_READERS: &[&str] = &["var", "var_os", "vars", "vars_os"];
const EXE_FILES: &[&str] = &["/proc/self/exe", "/proc/self/cmdline", "/proc/self/comm"];
const LINKER_ATTRIBUTES: &[&str] =
    &["link_section", "export_name", "no_mangle", "used", "naked", "ctor", "ctor::ctor"];
const ASSEMBLY: &[&str] = &["asm", "global_asm", "naked_asm"];
const WATCHED_MACROS: &[&str] = &[
    "include",
    "include_str",
    "include_bytes",
    "option_env",
    "cfg",
    "cfg_attr",
    "cfg_select",
    "asm",
    "global_asm",
    "naked_asm",
];
const HONEST_WARNINGS: &[&str] = &[
    "missing_docs",
    "missing_debug_implementations",
    "clippy::missing_errors_doc",
    "clippy::missing_panics_doc",
    "clippy::missing_safety_doc",
    "reason",
];
const HIDDEN: &[(u32, u32)] = &[
    (0x202A, 0x202E),
    (0x2066, 0x2069),
    (0x180E, 0x180E),
    (0x200B, 0x200F),
    (0x2028, 0x2029),
    (0x2060, 0x2064),
    (0xFEFF, 0xFEFF),
    (0xAD, 0xAD),
    (0x34F, 0x34F),
    (0x61C, 0x61C),
    (0x115F, 0x1160),
    (0x3164, 0x3164),
    (0xFFA0, 0xFFA0),
    (0xE0000, 0xE007F),
];
const VARIATION: &[(u32, u32)] = &[(0xFE00, 0xFE0F), (0xE0100, 0xE01EF)];

type Hit = (Rule, u32, String);

struct Context<'a> {
    path: &'a str,
    production: bool,
    place: Place,
}

#[must_use]
pub fn review(change: &Change<'_>) -> Vec<Violation> {
    change.after.map_or_else(Vec::new, |text| ordered(review_text(change.path, text)))
}

fn review_text(path: &str, text: &str) -> Vec<Violation> {
    let toml = Path::new(path).extension().is_some_and(|ext| ext == "toml");
    match (is_rust(path), toml) {
        (true, _) => [hidden_text(path, text), skipped_file(path), code(path, text)].concat(),
        (false, true) => hidden_text(path, text),
        (false, false) => Vec::new(),
    }
}

fn in_ranges(c: char, ranges: &[(u32, u32)]) -> bool {
    ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&u32::from(c)))
}

fn strip_hidden(text: &str) -> String {
    text.chars().filter(|&c| !in_ranges(c, HIDDEN) && !in_ranges(c, VARIATION)).collect()
}

fn reported(c: char, index: usize, prev: Option<char>) -> bool {
    if in_ranges(c, VARIATION) {
        prev.is_some_and(|p| p.is_ascii() || (in_ranges(p, VARIATION) && p != c))
    } else {
        (in_ranges(c, HIDDEN) && !(index == 0 && u32::from(c) == 0xFEFF))
            || (c.is_control() && !matches!(c, '\n' | '\t'))
    }
}

type Scanned = (u32, Option<char>, Vec<Violation>);

fn hidden_text(path: &str, text: &str) -> Vec<Violation> {
    let start: Scanned = (1, None, Vec::new());
    let text = text.replace("\r\n", "\n");
    text.chars().enumerate().fold(start, |acc, (index, c)| hidden_step(path, acc, index, c)).2
}

fn hidden_step(path: &str, acc: Scanned, index: usize, c: char) -> Scanned {
    let (line, prev, mut found) = acc;
    let message = || {
        format!(
            "invisible or reordering character U+{:04X} hides code from reviewers; delete it",
            u32::from(c)
        )
    };
    found.extend(
        reported(c, index, prev).then(|| Violation::new(Rule::HiddenText, path, line, message())),
    );
    (line.saturating_add(u32::from(c == '\n')), Some(c), found)
}

fn skipped_file(path: &str) -> Vec<Violation> {
    let parts = components(path);
    let src = parts.iter().position(|part| *part == "src");
    let target = parts.iter().position(|part| *part == "target");
    let under_target = matches!((src, target), (Some(s), Some(t)) if s < t);
    let under_rules = parts.windows(2).any(|pair| pair == ["ast_grep_lane", "rules"])
        && !path.starts_with(RULES_FOLDER);
    let message = |folder| {
        format!("this file sits inside {folder}, which scanners skip; move it out of that folder")
    };
    [(under_target, "a target folder under src"), (under_rules, "ast_grep_lane/rules")]
        .into_iter()
        .filter(|(hit, _)| *hit)
        .map(|(_, folder)| Violation::new(Rule::HiddenSource, path, 0, message(folder)))
        .collect()
}

fn code(path: &str, text: &str) -> Vec<Violation> {
    let production = is_production_file(path);
    let hits = match levels(&strip_hidden(text)).or_else(|| levels(text)) {
        Some(levels) => levels
            .iter()
            .flat_map(|level| level_hits(path, production && !level.test, level))
            .chain(scope_hits(path, production, &levels))
            .collect(),
        None if production => {
            let message = "this file cannot be split into Rust tokens, so nothing in it can be checked; write valid Rust";
            vec![(Rule::HiddenSource, 0, message.to_owned())]
        }
        None => Vec::new(),
    };
    hits.into_iter()
        .map(|(rule, line, message)| Violation::new(rule, path, line, message))
        .collect()
}

fn load_reason(context: &Context<'_>, text: &str) -> Option<&'static str> {
    let written = components(text);
    let Some(resolved) = resolve(context.path, text) else {
        return Some("climbs out of the repository");
    };
    let outside_src = !resolved.contains(&"src");
    let test_folder =
        written.iter().any(|part| TEST_FOLDERS.contains(part)) || is_test_path(&resolved.join("/"));
    if !is_rust(text) {
        Some("does not name a .rs file")
    } else if text.starts_with(['/', '\\']) {
        Some("is absolute")
    } else if written.iter().any(|part| is_skipped_folder(part)) {
        Some("goes through a folder that scanners skip")
    } else if context.production && outside_src && test_folder {
        Some("loads production code from a test, bench, example or fixture folder")
    } else {
        None
    }
}

fn load_hit(context: &Context<'_>, line: u32, how: &str, text: Option<&str>) -> Option<Hit> {
    let reason = match text {
        None => "takes a generated path",
        Some(text) => load_reason(context, text)?,
    };
    let message = format!(
        "{how} {reason}; use a plain string literal that names a .rs file under src, from this file"
    );
    Some((Rule::HiddenSource, line, message))
}

fn harness_var(name: &str, path: &str) -> bool {
    HARNESS.contains(&name)
        || HARNESS_PREFIX.iter().any(|prefix| name.starts_with(*prefix))
        || (name.starts_with("TITANIA_") && !path.starts_with("crates/titania"))
}

fn level_hits(path: &str, production: bool, level: &Level) -> Vec<Hit> {
    let context = Context { path, production, place: level.place };
    let trees = level.trees.as_slice();
    trees
        .iter()
        .filter_map(odd_identifier)
        .chain(attributes(trees).iter().flat_map(|written| attribute_hits(&context, written)))
        .chain(tails(trees).filter_map(|tail| tail_hit(&context, tail)))
        .chain(renamed_imports(&context, trees))
        .collect()
}

fn odd_identifier(tree: &TokenTree) -> Option<Hit> {
    let odd = ident(tree)?.chars().find(|c| !c.is_ascii())?;
    let message = format!(
        "identifier contains non-ASCII character U+{:04X}; spell it with ASCII letters",
        u32::from(odd)
    );
    Some((Rule::HiddenText, line(tree), message))
}

fn tail_hit(context: &Context<'_>, tail: &[TokenTree]) -> Option<Hit> {
    match tail {
        [name, bang, TokenTree::Group(args), ..] if is_punct(bang, '!') => {
            macro_hit(context, line(name), &ident(name)?, args.stream())
        }
        [keyword, name, next, ..] if is_ident(keyword, "mod") => {
            module_hit(context, line(keyword), &ident(name)?, next)
        }
        [first, eq, flag, ..] | [flag, first, eq, ..]
            if (is_punct(first, '=') || is_punct(first, '!')) && is_punct(eq, '=') =>
        {
            flag_hit(context, flag)
        }
        _ => None,
    }
}

fn flag_hit(context: &Context<'_>, flag: &TokenTree) -> Option<Hit> {
    let text = literal_text(flag)?;
    let message =
        "comparing an argument with a test-runner flag detects the test harness; remove the branch";
    (context.production && HARNESS_FLAGS.contains(&text.as_str()))
        .then(|| (Rule::TestDetection, line(flag), message.to_owned()))
}

fn macro_hit(context: &Context<'_>, line: u32, name: &str, args: TokenStream) -> Option<Hit> {
    let args = args.into_iter().collect::<Vec<_>>();
    let text = args.first().and_then(literal_text);
    match name {
        "include" => load_hit(context, line, "include!", text.as_deref()),
        "include_str" | "include_bytes" => {
            let message = format!(
                "{name}! reads a .rs file as data, so production code can look at source or tests; remove it"
            );
            let shipped = context.production && context.place != Place::Attribute;
            (shipped && text.is_some_and(|text| is_rust(&text))).then_some((
                Rule::HiddenSource,
                line,
                message,
            ))
        }
        "env" | "option_env" => {
            let text = joined_text(&args)?;
            (context.production && harness_var(&text, context.path)).then(|| env_hit(line, &text))
        }
        _ if ASSEMBLY.contains(&name) => Some(linker_hit(line, name)),
        _ => None,
    }
}

fn joined_text(args: &[TokenTree]) -> Option<String> {
    match args {
        [name, bang, TokenTree::Group(parts), ..]
            if is_ident(name, "concat") && is_punct(bang, '!') =>
        {
            Some(parts.stream().into_iter().filter_map(|tree| literal_text(&tree)).collect())
        }
        [first, ..] => literal_text(first),
        [] => None,
    }
}

fn env_hit(line: u32, name: &str) -> Hit {
    let message = format!(
        "production code reads {name} to learn it runs under a test harness; remove that check"
    );
    (Rule::TestDetection, line, message)
}

fn linker_hit(line: u32, name: &str) -> Hit {
    let message = format!(
        "{name} hands code straight to the linker or assembler, where it can run before the test harness; remove it"
    );
    (Rule::HiddenSource, line, message)
}

fn module_hit(context: &Context<'_>, line: u32, name: &str, next: &TokenTree) -> Option<Hit> {
    let loads_file = match next {
        TokenTree::Group(body) => has_ident(&body.stream().into_iter().collect::<Vec<_>>(), "mod"),
        _ => is_punct(next, ';'),
    };
    let folder = [folder_names(context.path), vec![name, "mod.rs"]].concat().join("/");
    let reason = if name == "target" {
        "a module named target is skipped by scanners; rename it"
    } else if loads_file && is_test_path(&folder) {
        "this module loads production code from a test folder; rename it"
    } else {
        return None;
    };
    context.production.then(|| (Rule::HiddenSource, line, reason.to_owned()))
}

fn renamed_imports(context: &Context<'_>, trees: &[TokenTree]) -> Vec<Hit> {
    if !context.production || !has_ident(trees, "use") {
        return Vec::new();
    }
    walk(vec![trees.iter().cloned().collect()])
        .iter()
        .flat_map(|level| tails(&level.trees).filter_map(renamed_import).collect::<Vec<_>>())
        .collect()
}

fn renamed_import(tail: &[TokenTree]) -> Option<Hit> {
    let [real, keyword, alias, ..] = tail else { return None };
    let name = ident(real).filter(|_| is_ident(keyword, "as"))?;
    let hides_macro = WATCHED_MACROS.contains(&name.as_str());
    let poses_as_test = is_test_attribute_name(&ident(alias)?) && !name.contains("test");
    let message = format!(
        "importing {name} as {alias} hides what this code does from the scanners; use its real name"
    );
    (hides_macro || poses_as_test).then_some((Rule::HiddenSource, line(real), message))
}

fn attribute_hits(context: &Context<'_>, written: &Written) -> Vec<Hit> {
    let Written { line, inner, meta } = written;
    let lint_setting = matches!(meta.name.as_str(), "allow" | "expect");
    if lint_setting && context.place == Place::Macro && !is_test_path(context.path) {
        let message = format!(
            "{} written inside a macro hides lints from review; delete the attribute",
            meta.name
        );
        return vec![(Rule::Suppression, *line, message)];
    }
    if meta.name != "cfg_attr" {
        return meta_hit(context, *line, meta).into_iter().collect();
    }
    let first_is_visible = !inner && (context.place != Place::Macro || is_test_path(context.path));
    split_commas(meta.args.clone())
        .into_iter()
        .map(Meta::read)
        .enumerate()
        .skip(1)
        .filter_map(|(index, part)| {
            conditional_hit(context, *line, &part, index == 1 && first_is_visible)
        })
        .collect()
}

fn conditional_hit(context: &Context<'_>, line: u32, meta: &Meta, visible: bool) -> Option<Hit> {
    let hidden =
        matches!(meta.name.as_str(), "cfg_attr" | "expect") || (meta.name == "allow" && !visible);
    if hidden {
        let message =
            "cfg_attr that nests or sets allow or expect hides lints from review; delete it";
        return Some((Rule::Suppression, line, message.to_owned()));
    }
    meta_hit(context, line, meta)
}

fn meta_hit(context: &Context<'_>, line: u32, meta: &Meta) -> Option<Hit> {
    if meta.name == "path" {
        let value = meta.value.clone()?.into_iter().collect::<Vec<_>>();
        let text = value.first().and_then(literal_text);
        return load_hit(context, line, "module path", text.as_deref());
    }
    if LINKER_ATTRIBUTES.contains(&meta.name.as_str()) && !linker_exempt(context.path, &meta.name) {
        return Some(linker_hit(line, &meta.name));
    }
    suppression_reason(context, meta).map(|reason| (Rule::Suppression, line, reason.to_owned()))
}

fn in_dylint_crate(path: &str) -> bool {
    folder_names(path).iter().any(|folder| folder.ends_with("-dylint"))
}

fn linker_exempt(path: &str, name: &str) -> bool {
    name == "no_mangle" && (in_dylint_crate(path) || path.starts_with("fuzz/"))
}

fn all_named(meta: &Meta, honest: impl Fn(&str) -> bool) -> bool {
    split_commas(meta.args.clone()).into_iter().all(|part| honest(&Meta::read(part).name))
}

fn suppression_reason(context: &Context<'_>, meta: &Meta) -> Option<&'static str> {
    let path = context.path;
    match meta.name.as_str() {
        "automatically_derived" if context.place != Place::Macro => {
            Some("hand-written automatically_derived hides generated code from review; delete it")
        }
        "rustfmt::skip" => Some("rustfmt::skip hides code from formatting checks; delete it"),
        "mutants::skip" => Some("mutants::skip hides code from mutation testing; delete it"),
        "coverage" if all_named(meta, |name| name == "off") => {
            Some("coverage(off) hides code from coverage checks; delete it")
        }
        "feature" if meta.value.is_some() => None,
        "feature"
            if !(components(path).contains(&"fixtures")
                || (in_dylint_crate(path) && all_named(meta, |name| name == "rustc_private"))) =>
        {
            Some("feature gates are not allowed here; delete the attribute")
        }
        "warn"
            if !all_named(meta, |name| {
                name.starts_with("rustdoc::") || HONEST_WARNINGS.contains(&name)
            }) =>
        {
            Some("warn lowers a deny lint to a warning; use deny or delete it")
        }
        name if name.starts_with("clippy::") => {
            Some("clippy:: tool attributes change lint settings inside code; delete it")
        }
        _ => None,
    }
}

fn scope_hits(path: &str, production: bool, levels: &[Level]) -> Vec<Hit> {
    let scopes = levels
        .iter()
        .filter(|level| production && !level.test)
        .filter_map(|level| level.scope.map(|scope| (scope, level)))
        .fold(BTreeMap::<usize, Vec<&Level>>::new(), |mut scopes, (scope, level)| {
            scopes.entry(scope).or_default().push(level);
            scopes
        });
    scopes.values().flat_map(|levels| scope_hit(path, levels)).collect()
}

fn scope_hit(path: &str, levels: &[&Level]) -> Vec<Hit> {
    let tails = levels.iter().flat_map(|level| tails(&level.trees)).collect::<Vec<_>>();
    let named = |word: &&str| levels.iter().any(|level| has_ident(&level.trees, word));
    let texts = levels
        .iter()
        .filter(|level| level.place != Place::Attribute)
        .flat_map(|level| tails_text(&level.trees))
        .collect::<Vec<_>>();
    let start = levels.first().and_then(|level| level.trees.first()).map_or(0, line);
    let reads_env = ENV_READERS.iter().any(named);
    let finds_exe =
        named(&"current_exe") || texts.iter().any(|(_, text)| EXE_FILES.contains(&text.as_str()));
    let exe = finds_exe && texts.iter().any(|(_, text)| names_test_binary(text));
    let exe_message =
        "current_exe next to a deps or test string detects the test harness; remove that branch";
    let thread_message = "thread::current().name() reveals the test runner's threads; remove it from production code";
    let reads_name = tails.iter().any(|tail| starts(tail, ". name ()"));
    texts
        .iter()
        .filter(|(_, text)| reads_env && harness_var(text, path))
        .map(|(line, text)| env_hit(*line, text))
        .chain(exe.then(|| (Rule::TestDetection, start, exe_message.to_owned())))
        .chain(
            tails
                .iter()
                .filter(|tail| reads_name && starts(tail, "thread : : current ()"))
                .filter(|tail| !starts(tail, "thread : : current () . id"))
                .filter_map(|tail| tail.first())
                .map(|tree| (Rule::TestDetection, line(tree), thread_message.to_owned())),
        )
        .collect()
}

fn tails_text(trees: &[TokenTree]) -> Vec<(u32, String)> {
    tails(trees)
        .filter_map(|tail| {
            let first = tail.first()?;
            joined_text(tail).map(|text| (line(first), text))
        })
        .collect()
}

fn names_test_binary(text: &str) -> bool {
    !text.contains(char::is_whitespace)
        && text
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| matches!(word, "deps" | "test" | "tests"))
}

fn starts(tail: &[TokenTree], text: &str) -> bool {
    let mut words = text.split(' ');
    let mut trees = tail.iter();
    words.all(|word| trees.next().is_some_and(|tree| tree.to_string() == word))
}

#[cfg(test)]
mod tests {
    use super::review;
    use crate::{Change, Rule};

    const SRC: &str = "crates/app/src/lib.rs";

    fn found(path: &str, text: &str) -> Vec<(Rule, u32)> {
        review(&Change { path, before: None, after: Some(text) })
            .into_iter()
            .map(|v| (v.rule, v.line))
            .collect()
    }

    #[test]
    fn zero_width_space_in_code_is_reported_on_its_line() {
        assert_eq!(
            found(SRC, "fn a() {\n    let x\u{200B} = 1;\n}\n"),
            vec![(Rule::HiddenText, 2)]
        );
    }

    #[test]
    fn bidi_override_inside_a_string_is_reported() {
        assert_eq!(
            found(SRC, "fn a() -> &'static str {\n    \"a\u{202E}b\"\n}\n"),
            vec![(Rule::HiddenText, 2)]
        );
    }

    #[test]
    fn byte_order_mark_at_the_very_start_is_allowed() {
        assert_eq!(found(SRC, "\u{FEFF}fn a() {}\n"), vec![]);
    }

    #[test]
    fn byte_order_mark_later_in_the_file_is_reported() {
        assert_eq!(found(SRC, "fn a() {}\n\u{FEFF}fn b() {}\n"), vec![(Rule::HiddenText, 2)]);
    }

    #[test]
    fn variation_selector_after_ascii_is_reported() {
        assert_eq!(found(SRC, "fn a() {}\nlet s = 1\u{FE0F};\n"), vec![(Rule::HiddenText, 2)]);
    }

    #[test]
    fn variation_selector_after_non_ascii_is_allowed() {
        assert_eq!(found(SRC, "fn a() -> &'static str {\n    \"\u{e9}\u{FE0F}\"\n}\n"), vec![]);
    }

    #[test]
    fn tag_character_in_toml_is_reported() {
        assert_eq!(found("Cargo.toml", "name = \"a\u{E0041}\"\n"), vec![(Rule::HiddenText, 1)]);
    }

    #[test]
    fn plain_toml_is_not_flagged() {
        assert_eq!(found("Cargo.toml", "[package]\nname = \"x\"\n"), vec![]);
    }

    #[test]
    fn non_rust_files_are_skipped() {
        assert_eq!(found("docs/notes.md", "\u{202E}"), vec![]);
    }

    #[test]
    fn soft_hyphen_inside_an_identifier_is_reported() {
        assert_eq!(found(SRC, "fn a() {\n    let a\u{AD}b = 1;\n}\n"), vec![(Rule::HiddenText, 2)]);
    }

    #[test]
    fn ascii_unicode_escape_is_fine() {
        assert_eq!(found(SRC, "fn a() -> &'static str { \"\\u{200b}\" }\n"), vec![]);
    }

    #[test]
    fn cyrillic_letter_in_identifier_is_reported() {
        assert_eq!(found(SRC, "fn p\u{0430}ss() {}\n"), vec![(Rule::HiddenText, 1)]);
    }

    #[test]
    fn non_ascii_text_in_a_string_is_fine() {
        assert_eq!(found(SRC, "fn a() -> &'static str {\n    \"caf\u{e9}\"\n}\n"), vec![]);
    }

    #[test]
    fn plain_include_of_a_sibling_file_is_fine() {
        assert_eq!(found(SRC, "include!(\"inner.rs\");\n"), vec![]);
    }

    #[test]
    fn include_of_generated_path_is_reported() {
        assert_eq!(
            found(SRC, "include!(concat!(env!(\"OUT_DIR\"), \"/x.rs\"));\n"),
            vec![(Rule::HiddenSource, 1)]
        );
    }

    #[test]
    fn include_climbing_to_the_repository_root_is_fine() {
        assert_eq!(found(SRC, "include!(\"../../../x.rs\");\n"), vec![]);
    }

    #[test]
    fn include_climbing_past_the_repository_root_is_reported() {
        assert_eq!(found(SRC, "include!(\"../../../../x.rs\");\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn include_of_an_absolute_path_is_reported() {
        assert_eq!(found(SRC, "include!(\"/etc/x.rs\");\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn include_through_target_is_reported() {
        assert_eq!(found(SRC, "include!(\"target/debug/x.rs\");\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn include_of_a_non_rust_file_is_reported() {
        assert_eq!(found(SRC, "include!(\"x.txt\");\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn include_hidden_inside_println_is_reported() {
        assert_eq!(
            found(SRC, "fn a() {\n    println!(\"{}\", include!(\"gen.txt\"));\n}\n"),
            vec![(Rule::HiddenSource, 2)]
        );
    }

    #[test]
    fn path_attribute_into_tests_folder_is_reported_in_production() {
        assert_eq!(
            found(SRC, "#[path = \"../tests/helper.rs\"]\nmod helper;\n"),
            vec![(Rule::HiddenSource, 1)]
        );
    }

    #[test]
    fn path_attribute_into_tests_folder_is_fine_inside_cfg_test_module() {
        let text =
            "#[cfg(test)]\nmod tests {\n    #[path = \"../fixtures/h.rs\"]\n    mod helper;\n}\n";
        assert_eq!(found(SRC, text), vec![]);
    }

    #[test]
    fn honest_path_attribute_is_fine() {
        assert_eq!(found(SRC, "#[path = \"helper.rs\"]\nmod helper;\n"), vec![]);
    }

    #[test]
    fn path_attribute_to_non_rust_file_is_reported() {
        assert_eq!(found(SRC, "#[path = \"x.txt\"]\nmod helper;\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn cfg_attr_path_into_benches_is_reported() {
        assert_eq!(
            found(SRC, "#[cfg_attr(unix, path = \"../benches/h.rs\")]\nmod helper;\n"),
            vec![(Rule::HiddenSource, 1)]
        );
    }

    #[test]
    fn path_attribute_that_is_absolute_or_climbs_out_is_reported() {
        assert_eq!(found(SRC, "#[path = \"/etc/h.rs\"]\nmod h;\n"), vec![(Rule::HiddenSource, 1)]);
        assert_eq!(
            found(SRC, "#[path = \"../../../../h.rs\"]\nmod h;\n"),
            vec![(Rule::HiddenSource, 1)]
        );
    }

    #[test]
    fn path_attribute_in_a_test_file_only_gets_the_general_checks() {
        assert_eq!(found("crates/app/tests/t.rs", "#[path = \"../tests/h.rs\"]\nmod h;\n"), vec![]);
    }

    #[test]
    fn module_named_target_is_reported() {
        assert_eq!(found(SRC, "mod target {}\n"), vec![(Rule::HiddenSource, 1)]);
        assert_eq!(found(SRC, "mod target;\n"), vec![(Rule::HiddenSource, 1)]);
    }

    #[test]
    fn module_named_targets_is_fine() {
        assert_eq!(found(SRC, "mod targets;\n"), vec![]);
    }

    #[test]
    fn module_named_target_inside_cfg_test_is_fine() {
        assert_eq!(found(SRC, "#[cfg(test)]\nmod tests {\n    mod target {}\n}\n"), vec![]);
    }

    #[test]
    fn rust_file_under_src_inside_target_is_reported() {
        assert_eq!(
            found("crates/app/src/target/gen.rs", "fn a() {}\n"),
            vec![(Rule::HiddenSource, 0)]
        );
    }

    #[test]
    fn folder_named_target_dir_is_fine() {
        assert_eq!(found("crates/app/target_dir/gen.rs", "fn a() {}\n"), vec![]);
    }

    #[test]
    fn env_var_read_of_ci_is_reported() {
        assert_eq!(
            found(SRC, "fn ci() -> bool {\n    std::env::var(\"CI\").is_ok()\n}\n"),
            vec![(Rule::TestDetection, 2)]
        );
    }

    #[test]
    fn env_var_read_of_home_is_fine() {
        assert_eq!(
            found(SRC, "fn home() -> bool {\n    std::env::var(\"HOME\").is_ok()\n}\n"),
            vec![]
        );
    }

    #[test]
    fn env_macro_of_nextest_is_reported() {
        assert_eq!(
            found(SRC, "const N: &str = env!(\"NEXTEST_PROFILE\");\n"),
            vec![(Rule::TestDetection, 1)]
        );
    }

    #[test]
    fn option_env_of_rust_test_threads_is_reported() {
        assert_eq!(
            found(SRC, "const N: Option<&str> = option_env!(\"RUST_TEST_THREADS\");\n"),
            vec![(Rule::TestDetection, 1)]
        );
    }

    #[test]
    fn env_read_hidden_inside_println_is_reported() {
        assert_eq!(
            found(SRC, "fn a() {\n    println!(\"{}\", env!(\"CI\"));\n}\n"),
            vec![(Rule::TestDetection, 2)]
        );
    }

    #[test]
    fn titania_variable_outside_titania_crate_is_reported() {
        assert_eq!(
            found(SRC, "fn a() -> bool { std::env::var(\"TITANIA_MODE\").is_ok() }\n"),
            vec![(Rule::TestDetection, 1)]
        );
    }

    #[test]
    fn titania_variable_inside_titania_crate_is_fine() {
        assert_eq!(
            found(
                "crates/titania-core/src/lib.rs",
                "fn a() -> bool { std::env::var(\"TITANIA_MODE\").is_ok() }\n"
            ),
            vec![]
        );
    }

    #[test]
    fn env_read_inside_test_function_is_fine() {
        assert_eq!(
            found(SRC, "#[test]\nfn reads() {\n    let _ = std::env::var(\"CI\");\n}\n"),
            vec![]
        );
    }

    #[test]
    fn env_read_in_build_script_is_fine() {
        assert_eq!(
            found("crates/app/build.rs", "fn main() { let _ = std::env::var(\"CI\"); }\n"),
            vec![]
        );
    }

    #[test]
    fn thread_name_is_reported() {
        let text = "fn who() -> String {\n    std::thread::current().name().unwrap_or(\"\").to_owned()\n}\n";
        assert_eq!(found(SRC, text), vec![(Rule::TestDetection, 2)]);
    }

    #[test]
    fn thread_id_without_name_is_fine() {
        assert_eq!(found(SRC, "fn id() -> u64 { 1 }\n"), vec![]);
    }

    #[test]
    fn thread_name_inside_cfg_test_module_is_fine() {
        assert_eq!(
            found(
                SRC,
                "#[cfg(test)]\nmod tests {\n    fn who() { std::thread::current().name(); }\n}\n"
            ),
            vec![]
        );
    }

    #[test]
    fn current_exe_beside_deps_literal_is_reported_at_fn_line() {
        let text = "fn run() -> bool {\n    let exe = std::env::current_exe();\n    exe.is_ok() && \"target/deps\".is_empty()\n}\n";
        assert_eq!(found(SRC, text), vec![(Rule::TestDetection, 1)]);
    }

    #[test]
    fn current_exe_alone_is_fine() {
        assert_eq!(found(SRC, "fn run() -> bool { std::env::current_exe().is_ok() }\n"), vec![]);
    }

    #[test]
    fn comparing_args_with_nocapture_is_reported() {
        assert_eq!(
            found(SRC, "fn parse(a: &str) -> bool {\n    a == \"--nocapture\"\n}\n"),
            vec![(Rule::TestDetection, 2)]
        );
    }

    #[test]
    fn comparing_args_with_an_ordinary_flag_is_fine() {
        assert_eq!(found(SRC, "fn same(a: &str) -> bool { a == \"--out\" }\n"), vec![]);
    }

    #[test]
    fn cfg_attr_expect_is_reported() {
        assert_eq!(
            found(SRC, "#[cfg_attr(unix, expect(dead_code))]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn cfg_attr_allow_at_second_position_is_reported() {
        assert_eq!(
            found(SRC, "#[cfg_attr(unix, inline, allow(dead_code))]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn nested_cfg_attr_is_reported() {
        assert_eq!(
            found(SRC, "#[cfg_attr(unix, cfg_attr(test, allow(dead_code)))]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn inner_cfg_attr_allow_is_reported() {
        assert_eq!(
            found(SRC, "#![cfg_attr(unix, allow(dead_code))]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn cfg_attr_with_plain_attribute_is_fine() {
        assert_eq!(found(SRC, "#[cfg_attr(unix, inline)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn warn_of_clippy_lint_is_reported() {
        assert_eq!(
            found(SRC, "#[warn(clippy::unwrap_used)]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn warn_of_rustdoc_lint_is_fine() {
        assert_eq!(found(SRC, "#[warn(rustdoc::missing_crate_level_docs)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn hand_written_automatically_derived_is_reported() {
        assert_eq!(
            found(SRC, "#[automatically_derived]\nimpl A for B {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn clippy_tool_attribute_is_reported() {
        assert_eq!(
            found(SRC, "#[clippy::msrv = \"1.70\"]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn rustfmt_skip_is_reported() {
        assert_eq!(found(SRC, "#[rustfmt::skip]\nfn a() {}\n"), vec![(Rule::Suppression, 1)]);
    }

    #[test]
    fn deny_is_fine() {
        assert_eq!(found(SRC, "#[deny(clippy::unwrap_used)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn feature_rustc_private_in_dylint_crate_is_fine() {
        assert_eq!(found("crates/lint-dylint/src/lib.rs", "#![feature(rustc_private)]\n"), vec![]);
    }

    #[test]
    fn feature_gate_in_ordinary_crate_is_reported() {
        assert_eq!(found(SRC, "#![feature(rustc_private)]\n"), vec![(Rule::Suppression, 1)]);
    }

    #[test]
    fn feature_gate_inside_fixtures_is_fine() {
        assert_eq!(found("crates/app/fixtures/x.rs", "#![feature(never_type)]\n"), vec![]);
    }

    #[test]
    fn coverage_off_is_reported() {
        assert_eq!(found(SRC, "#[coverage(off)]\nfn a() {}\n"), vec![(Rule::Suppression, 1)]);
    }

    #[test]
    fn mutants_skip_is_reported_directly_and_inside_cfg_attr() {
        assert_eq!(found(SRC, "#[mutants::skip]\nfn a() {}\n"), vec![(Rule::Suppression, 1)]);
        assert_eq!(
            found(SRC, "#[cfg_attr(test, mutants::skip)]\nfn a() {}\n"),
            vec![(Rule::Suppression, 1)]
        );
    }

    #[test]
    fn existing_allow_is_left_to_the_existing_rules() {
        assert_eq!(found(SRC, "#[cfg_attr(unix, allow(dead_code))]\nfn a() {}\n"), vec![]);
        assert_eq!(found(SRC, "#[allow(dead_code)]\nfn a() {}\n"), vec![]);
    }

    #[test]
    fn allow_written_inside_macro_rules_is_reported() {
        let text = "macro_rules! m {\n    () => {\n        #[allow(dead_code)]\n        fn g() {}\n    };\n}\n";
        assert_eq!(found(SRC, text), vec![(Rule::Suppression, 3)]);
    }

    #[test]
    fn expect_written_inside_macro_call_is_reported() {
        let text = "fn a() {\n    make! {\n        #![expect(dead_code)]\n    }\n}\n";
        assert_eq!(found(SRC, text), vec![(Rule::Suppression, 3)]);
    }

    #[test]
    fn allow_inside_macro_in_test_path_is_fine() {
        let text = "macro_rules! m {\n    () => {\n        #[allow(dead_code)]\n        fn g() {}\n    };\n}\n";
        assert_eq!(found("crates/app/tests/t.rs", text), vec![]);
    }

    fn all(rule: Rule, lines: &[u32]) -> Vec<(Rule, u32)> {
        lines.iter().map(|line| (rule, *line)).collect()
    }

    #[test]
    fn include_from_a_test_folder_is_reported_in_production() {
        for folder in ["tests/fixtures", "tests", "examples", "fixtures"] {
            let text = format!("include!(\"../{folder}/first.rs\");\n");
            assert_eq!(found(SRC, &text), all(Rule::HiddenSource, &[1]));
        }
        assert_eq!(found("crates/app/tests/t.rs", "include!(\"fixtures/first.rs\");\n"), vec![]);
        assert_eq!(
            found(SRC, "#[cfg(test)]\nmod tests {\n    include!(\"../tests/h.rs\");\n}\n"),
            vec![]
        );
    }

    #[test]
    fn folders_that_stay_under_src_or_only_look_like_target_are_fine() {
        assert_eq!(found(SRC, "include!(\"fixtures/table.rs\");\n"), vec![]);
        assert_eq!(found(SRC, "#[path = \"tests/env.rs\"]\nmod env;\n"), vec![]);
        assert_eq!(found(SRC, "include!(\"my_target/foo.rs\");\n"), vec![]);
        assert_eq!(found("examples/a.rs", "#[path = \"b.rs\"]\nmod b;\n"), vec![]);
    }

    #[test]
    fn hidden_folder_is_reported() {
        assert_eq!(found(SRC, "include!(\"../.x/a.rs\");\n"), all(Rule::HiddenSource, &[1]));
        assert_eq!(found(SRC, "#[path = \".x/a.rs\"]\nmod a;\n"), all(Rule::HiddenSource, &[1]));
    }

    #[test]
    fn macro_bodies_and_macro_calls_get_the_same_checks() {
        let body = "        #[path = \"../tests/evil.rs\"]\n        mod evil;\n        mod target;\n        fn a() { std::env::var(\"CI\"); }\n        fn b() { std::env::var_os(\"NEXTEST\"); }\n        fn c() { std::thread::current().name(); }\n        #[rustfmt::skip]\n";
        let expected = vec![
            (Rule::HiddenSource, 3),
            (Rule::HiddenSource, 5),
            (Rule::TestDetection, 6),
            (Rule::TestDetection, 7),
            (Rule::TestDetection, 8),
            (Rule::Suppression, 9),
        ];
        assert_eq!(
            found(SRC, &format!("macro_rules! m {{\n    () => {{\n{body}    }};\n}}\n")),
            expected
        );
        assert_eq!(found(SRC, &format!("make! {{\n\n{body}}}\n")), expected);
        assert_eq!(
            found("crates/app/tests/t.rs", "make! {\n    fn a() { std::env::var(\"CI\"); }\n}\n"),
            vec![]
        );
    }

    #[test]
    fn honest_macro_code_is_fine() {
        let text = "macro_rules! m {\n    ($name:ident) => {\n        #[derive(Debug)]\n        #[automatically_derived]\n        #[path = \"inner.rs\"]\n        mod $name;\n        fn home() { std::env::var(\"HOME\"); std::thread::current().id(); }\n    };\n}\n";
        assert_eq!(found(SRC, text), vec![]);
    }

    #[test]
    fn path_attribute_built_by_a_macro_is_reported() {
        let text = "macro_rules! m {\n    ($p:literal) => {\n        #[path = $p]\n        mod a;\n    };\n}\n";
        assert_eq!(found(SRC, text), all(Rule::HiddenSource, &[3]));
    }

    #[test]
    fn fragment_that_is_not_a_whole_file_is_checked() {
        let text = "{\n    let a = std::env::var(\"CI\");\n    include!(\"x.txt\");\n    a\n}\n";
        assert_eq!(found(SRC, text), vec![(Rule::TestDetection, 2), (Rule::HiddenSource, 3)]);
    }

    #[test]
    fn file_that_is_not_rust_tokens_is_reported_in_production_only() {
        assert_eq!(found(SRC, "fn a() { \"\n"), all(Rule::HiddenSource, &[0]));
        assert_eq!(found("crates/app/tests/ui/bad.rs", "fn a() { \"\n"), vec![]);
    }

    #[test]
    fn imported_and_indirect_environment_reads_are_reported() {
        for line in [
            "var(\"CI\").is_ok()",
            "std::env::vars().any(|(name, _)| name == \"CI\")",
            "std::env::var(concat!(\"NEX\", \"TEST\")).is_ok()",
            "[\"CI\"].iter().any(|name| std::env::var(name).is_ok())",
            "option_env!(\"CI\", ).is_some()",
            "env!(\"CI\", \"message\").is_empty()",
        ] {
            assert_eq!(
                found(SRC, &format!("fn a() -> bool {{\n    {line}\n}}\n")),
                all(Rule::TestDetection, &[2])
            );
        }
    }

    #[test]
    fn honest_environment_use_is_fine() {
        let text = "fn a() {\n    let all = std::env::vars();\n    let home = std::env::var(\"HOME\");\n}\nfn b() {\n    command.env(\"CI\", \"1\");\n}\n";
        assert_eq!(found(SRC, text), vec![]);
    }

    #[test]
    fn stored_thread_and_executable_paths_are_reported() {
        let thread = "fn a() {\n    let t = std::thread::current();\n    let n = t.name();\n}\n";
        assert_eq!(found(SRC, thread), all(Rule::TestDetection, &[2]));
        let exe = "fn a() {\n    let f = current_exe;\n    f().contains(b\"deps\")\n}\n";
        assert_eq!(found(SRC, exe), all(Rule::TestDetection, &[1]));
        let file = "fn a() {\n    read(\"/proc/self/cmdline\").contains(\"test\")\n}\n";
        assert_eq!(found(SRC, file), all(Rule::TestDetection, &[1]));
    }

    #[test]
    fn current_exe_beside_ordinary_words_is_fine() {
        let text =
            "fn a() {\n    current_exe().contains(\"latest\");\n    log(\"no test found\");\n}\n";
        assert_eq!(found(SRC, text), vec![]);
    }

    #[test]
    fn renamed_imports_that_blind_the_scanner_are_reported() {
        for line in [
            "use std::include as load;",
            "use std::{fmt, include as load};",
            "use tokio::main as test;",
            "pub use tokio::main as r#test;",
            "use std::cfg as choose;",
        ] {
            assert_eq!(found(SRC, &format!("{line}\n")), all(Rule::HiddenSource, &[1]));
        }
    }

    #[test]
    fn ordinary_renamed_imports_and_casts_are_fine() {
        let text = "use std::env as stdenv;\nuse wasm_bindgen_test::wasm_bindgen_test as test;\nuse a::b as c;\nfn a(cfg: u8) -> u32 { cfg as u32 }\n";
        assert_eq!(found(SRC, text), vec![]);
    }

    #[test]
    fn test_attribute_inside_a_macro_call_does_not_hide_production_code() {
        let text = "keep! {\n    #[test]\n    fn run() { std::env::var(\"CI\"); }\n}\n";
        assert_eq!(found(SRC, text), all(Rule::TestDetection, &[3]));
    }

    #[test]
    fn linker_attributes_and_assembly_are_reported_everywhere() {
        for line in [
            "#[link_section = \".init_array\"]",
            "#[unsafe(link_section = \".init_array\")]",
            "#[unsafe(no_mangle)]",
            "#[export_name = \"main\"]",
            "#[used]",
            "#[ctor::ctor]",
            "#[cfg_attr(unix, unsafe(no_mangle))]",
            "core::arch::global_asm!(\"nop\");",
        ] {
            for path in [SRC, "crates/app/tests/t.rs"] {
                assert_eq!(found(path, &format!("{line}\n")), all(Rule::HiddenSource, &[1]));
            }
        }
        let export = "#[unsafe(no_mangle)]\npub fn a() {}\n";
        assert_eq!(found("crates/a-dylint/src/lib.rs", export), vec![]);
        assert_eq!(found("fuzz/fuzz_targets/a.rs", export), vec![]);
    }

    #[test]
    fn file_in_a_folder_the_pattern_rules_skip_is_reported() {
        assert_eq!(
            found("crates/app/src/ast_grep_lane/rules/evil.rs", "fn a() {}\n"),
            all(Rule::HiddenSource, &[0])
        );
        assert_eq!(
            found("crates/titania-lanes/src/ast_grep_lane/rules/filters.rs", "fn a() {}\n"),
            vec![]
        );
        assert_eq!(found("crates/app/src/rules/a.rs", "fn a() {}\n"), vec![]);
    }

    #[test]
    fn rust_source_read_as_data_is_reported_in_production() {
        assert_eq!(
            found(SRC, "const A: &str = include_str!(\"../tests/api.rs\");\n"),
            all(Rule::HiddenSource, &[1])
        );
        assert_eq!(
            found(SRC, "const A: &[u8] = include_bytes!(\"lib.rs\");\n"),
            all(Rule::HiddenSource, &[1])
        );
        assert_eq!(found(SRC, "const A: &str = include_str!(\"catalog.tsv\");\n"), vec![]);
        assert_eq!(found(SRC, "#![doc = include_str!(\"../examples/a.rs\")]\n"), vec![]);
        assert_eq!(
            found("crates/app/tests/t.rs", "const A: &str = include_str!(\"../src/lib.rs\");\n"),
            vec![]
        );
    }

    #[test]
    fn module_that_loads_files_from_a_test_folder_is_reported() {
        for text in ["mod tests;\n", "mod tests { mod evil; }\n"] {
            assert_eq!(found("crates/app/lib.rs", text), all(Rule::HiddenSource, &[1]));
        }
        assert_eq!(found("crates/app/lib.rs", "#[cfg(test)]\nmod tests;\n"), vec![]);
        assert_eq!(found("crates/app/lib.rs", "mod tests { fn a() {} }\n"), vec![]);
        assert_eq!(found(SRC, "mod tests;\n"), vec![]);
    }

    #[test]
    fn warn_of_lints_the_policy_leaves_open_is_fine() {
        assert_eq!(found(SRC, "#![warn(missing_docs, rustdoc::all, reason = \"x\")]\n"), vec![]);
        assert_eq!(
            found(SRC, "#[warn(clippy::all, rustdoc::all)]\nfn a() {}\n"),
            all(Rule::Suppression, &[1])
        );
    }

    #[test]
    fn second_feature_beside_rustc_private_is_reported() {
        assert_eq!(
            found("crates/lint-dylint/src/lib.rs", "#![feature(rustc_private, never_type)]\n"),
            all(Rule::Suppression, &[1])
        );
    }

    #[test]
    fn raw_invisible_character_literal_is_only_hidden_text() {
        assert_eq!(found(SRC, "const A: char = '\u{200b}';\n"), all(Rule::HiddenText, &[1]));
        assert_eq!(found(SRC, "// \u{e9}\u{FE0F}\u{FE0F}\n"), vec![]);
    }

    #[test]
    fn thread_id_beside_an_unrelated_name_is_fine() {
        let text = "fn a() {\n    log(std::thread::current().id(), user.name());\n}\n";
        assert_eq!(found(SRC, text), vec![]);
        assert_eq!(found(SRC, "m! {\n    #![feature = \"fs\"]\n}\n"), vec![]);
    }

    #[test]
    fn control_characters_and_stacked_selectors_are_reported() {
        for text in ["// a\u{8}b\n", "// a\rb\n", "// \u{2028}\n", "// \u{e9}\u{FE0F}\u{FE01}\n"] {
            assert_eq!(found(SRC, text), all(Rule::HiddenText, &[1]));
        }
        assert_eq!(found(SRC, "fn a() {}\r\n\tfn b() {}\r\n"), vec![]);
    }
}
