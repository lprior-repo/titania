#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used)]

use std::{
    collections::VecDeque,
    env, fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    process::ExitCode,
    str::Chars,
};

const MARKER_FIXTURE_EXEMPTIONS: [&str; 1] =
    ["crates/titania-lanes/tests/fixtures/ast_grep/bypass/bypass_inline_suppression_violation.rs"];

fn take(input: &mut Chars<'_>, prefix: &str) -> bool {
    if let Some(rest) = input.as_str().strip_prefix(prefix) {
        *input = rest.chars();
        return true;
    }
    false
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[derive(Default)]
enum RustMode {
    #[default]
    Code,
    Line,
    Block(usize),
    String,
    Raw(String),
}

#[derive(Default)]
struct RustLine {
    text: String,
    comment: bool,
}

fn finish(line: &RustLine, mode: &RustMode, output: &mut String, newline: bool) {
    let code = line.text.contains(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'));
    let literal = matches!(mode, RustMode::String | RustMode::Raw(_));
    match (literal && (newline || !code), code, line.comment) {
        (true, _, _) => output.push_str(&line.text),
        (_, true, _) => output.push_str(line.text.trim_end()),
        (_, _, true) => return,
        _ => {}
    }
    if newline {
        output.push('\n');
    }
}

fn escaped(input: &mut Chars<'_>, out: &mut String) {
    let count = input.clone().take(10).take_while(|c| *c != '\'').count();
    out.extend(input.by_ref().take(count));
    if take(input, "'") {
        out.push('\'');
    }
}
fn character(input: &mut Chars<'_>, out: &mut String) {
    out.push('\'');
    if take(input, "\\") {
        out.push('\\');
        escaped(input, out);
        return;
    }
    if input.clone().nth(1) == Some('\'') {
        out.extend(input.by_ref().take(2));
    } else if input.clone().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
        let n = input.clone().take_while(|c| ident(*c)).count();
        out.extend(input.by_ref().take(n));
    }
}

fn raw_token(input: &mut Chars<'_>, out: &mut String) -> RustMode {
    out.push('r');
    let hashes: String = input.clone().take_while(|c| *c == '#').collect();
    if let Some(rest) = input.as_str().strip_prefix(&hashes).and_then(|s| s.strip_prefix('"')) {
        *input = rest.chars();
        out.push_str(&hashes);
        out.push('"');
        return RustMode::Raw(hashes);
    }
    RustMode::Code
}
fn code_token(c: char, input: &mut Chars<'_>, out: &mut String) -> RustMode {
    match c {
        '/' if take(input, "/") => return RustMode::Line,
        '/' if take(input, "*") => return RustMode::Block(1),
        '"' => {
            out.push(c);
            return RustMode::String;
        }
        'r' => return raw_token(input, out),
        '\'' => character(input, out),
        _ => out.push(c),
    }
    RustMode::Code
}

fn block(c: char, input: &mut Chars<'_>, line: &mut RustLine, depth: usize) -> RustMode {
    line.comment = true;
    if c == '/' && take(input, "*") {
        return RustMode::Block(depth.saturating_add(1));
    }
    if c != '*' || !take(input, "/") {
        return RustMode::Block(depth);
    }
    if depth > 1 {
        return RustMode::Block(depth.saturating_sub(1));
    }
    if line.text.ends_with(ident) && input.as_str().starts_with(ident) {
        line.text.push(' ');
    }
    RustMode::Code
}
fn rust_step(c: char, input: &mut Chars<'_>, line: &mut RustLine, mode: RustMode) -> RustMode {
    match mode {
        RustMode::Code => code_token(c, input, &mut line.text),
        RustMode::Line => {
            line.comment = true;
            RustMode::Line
        }
        RustMode::Block(depth) => block(c, input, line, depth),
        RustMode::String if c == '\\' => {
            line.text.push(c);
            line.text.extend(input.next());
            mode
        }
        RustMode::String if c == '"' => {
            line.text.push(c);
            RustMode::Code
        }
        RustMode::Raw(ref hashes) if c == '"' && take(input, hashes) => {
            line.text.push(c);
            line.text.push_str(hashes);
            RustMode::Code
        }
        _ => {
            line.text.push(c);
            mode
        }
    }
}
fn strip_rust(text: &str) -> String {
    let mut input = text.chars();
    let mut output = String::with_capacity(text.len());
    let mut line = RustLine::default();
    let mut mode = RustMode::Code;
    while let Some(c) = input.next() {
        match c {
            '\n' => mode = next_line(&mut line, mode, &mut output),
            _ => mode = rust_step(c, &mut input, &mut line, mode),
        }
    }
    finish(&line, &mode, &mut output, false);
    output
}
fn next_line(line: &mut RustLine, mode: RustMode, output: &mut String) -> RustMode {
    finish(&std::mem::take(line), &mode, output, true);
    match mode {
        RustMode::Line => RustMode::Code,
        _ => mode,
    }
}
#[derive(Clone, Copy)]
enum Language {
    Shell,
    Python,
}

fn prefix_before_hash<'a>(line: &'a str, rest: &str) -> &'a str {
    line.strip_suffix(rest).and_then(|s| s.strip_suffix('#')).map_or(line, std::convert::identity)
}
fn quote_step(
    c: char,
    input: &mut Chars<'_>,
    quote: Option<char>,
    triple: &mut Option<char>,
    python: bool,
) -> Option<char> {
    let pair = if c == '\'' { "''" } else { "\"\"" };
    match quote {
        Some(q) if c == '\\' && (python || q == '"') => {
            input.next();
            quote
        }
        Some(q) if c == q && (triple.is_none() || take(input, pair)) => {
            *triple = None;
            None
        }
        None if matches!(c, '\'' | '"') => {
            *triple = (python && take(input, pair)).then_some(c);
            Some(c)
        }
        _ => quote,
    }
}
fn scan<'a>(line: &'a str, language: Language, triple: &mut Option<char>) -> &'a str {
    let python = matches!(language, Language::Python);
    let mut quote = *triple;
    let mut input = line.chars();
    let mut boundary = true;
    while let Some(c) = input.next() {
        let comment = quote.is_none() && (python || boundary);
        match c {
            '#' if comment => return prefix_before_hash(line, input.as_str()),
            _ => (),
        }
        quote = quote_step(c, &mut input, quote, triple, python);
        boundary = " \t;&|()".contains(c);
    }
    line
}

fn word(input: &mut Chars<'_>) -> String {
    *input = input.as_str().trim_start_matches([' ', '\t']).chars();
    let mut quote = None;
    let mut result = String::new();
    while let Some(c) =
        input.clone().next().filter(|c| quote.is_some() || !" \t;&|<>()".contains(*c))
    {
        input.next();
        match quote {
            None if matches!(c, '\'' | '"') => quote = Some(c),
            Some(q) if c == q => quote = None,
            None if c == '\\' && !input.as_str().is_empty() => result.extend(input.next()),
            _ => result.push(c),
        }
    }
    result
}

#[derive(Clone, Copy, PartialEq)]
enum Nest {
    Single,
    Double,
    Arithmetic,
    Group,
}

fn queue(input: &mut Chars<'_>, tags: &mut VecDeque<String>) {
    let dash = take(input, "-");
    let mut tag = word(input);
    if tag.is_empty() {
        return;
    }
    if dash {
        tag.insert(0, '-');
    }
    tags.push_back(tag);
}
fn nest(c: char, input: &mut Chars<'_>, stack: &mut Vec<Nest>, tags: &mut VecDeque<String>) {
    let state = stack.last().copied();
    match (state, c) {
        (Some(Nest::Single), '\'') | (Some(Nest::Double), '"') | (Some(Nest::Group), ')') => {
            stack.pop();
        }
        (Some(Nest::Single), _) => (),
        (_, '\\') => {
            input.next();
        }
        (_, '$') if take(input, "((") => stack.push(Nest::Arithmetic),
        (_, '(') if state != Some(Nest::Double) && take(input, "(") => stack.push(Nest::Arithmetic),
        (Some(Nest::Arithmetic), ')') if take(input, ")") => {
            stack.pop();
        }
        (Some(Nest::Arithmetic), _) => (),
        (_, '$') if take(input, "(") => stack.push(Nest::Group),

        (_, '"') => stack.push(Nest::Double),
        (Some(Nest::Double), _) => (),
        (_, '\'') => stack.push(Nest::Single),
        (_, '(') => stack.push(Nest::Group),

        (_, '<') if take(input, "<<") => (),
        (_, '<') if take(input, "<") => {
            queue(input, tags);
        }
        _ => (),
    }
}
fn heredocs(line: &str) -> VecDeque<String> {
    let mut input = line.chars();
    let mut stack = Vec::new();
    let mut tags = VecDeque::new();
    while let Some(c) = input.next() {
        nest(c, &mut input, &mut stack, &mut tags);
    }
    tags
}

fn keep<'a>(line: &'a str, prefix: &'a str, out: &mut Vec<&'a str>) {
    if prefix == line {
        out.push(line);
    } else if !prefix.trim().is_empty() {
        out.push(prefix.trim_end());
    }
}

fn python_lines<'a>(lines: impl Iterator<Item = &'a str>, out: &mut Vec<&'a str>) {
    let mut triple = None;
    for line in lines {
        keep(line, scan(line, Language::Python, &mut triple), out);
    }
}

fn shell_lines<'a>(text: &'a str, out: &mut Vec<&'a str>) {
    let mut bodies = VecDeque::<String>::new();
    let mut pending = Vec::new();
    for (number, line) in text.split('\n').enumerate() {
        shell_line(number, line, &mut bodies, &mut pending, out);
    }
    out.append(&mut pending);
}
fn shell_line<'a>(
    number: usize,
    line: &'a str,
    bodies: &mut VecDeque<String>,
    pending: &mut Vec<&'a str>,
    out: &mut Vec<&'a str>,
) {
    if bodies.front().is_some_and(|tag| body(tag, line, pending, out)) {
        bodies.pop_front();
        return;
    }
    if !bodies.is_empty() {
        return;
    }
    if number == 0 && line.trim_start().starts_with("#!") {
        out.push(line);
        return;
    }
    let prefix = scan(line, Language::Shell, &mut None);
    *bodies = heredocs(prefix);
    keep(line, prefix, out);
}
fn body<'a>(tag: &str, line: &'a str, pending: &mut Vec<&'a str>, out: &mut Vec<&'a str>) -> bool {
    let end = tag.strip_prefix('-').map_or(line == tag, |s| line.trim_start_matches('\t') == s);
    if !end {
        pending.push(line);
        return false;
    }
    if tag.contains("PYEOF") {
        python_lines(std::mem::take(pending).into_iter(), out);
    } else {
        out.append(pending);
    }
    out.push(line);
    true
}

fn strip_script(text: &str, language: Language) -> String {
    let mut lines = Vec::new();
    match language {
        Language::Shell => shell_lines(text, &mut lines),
        Language::Python => python_lines(text.split('\n'), &mut lines),
    }
    let mut result = lines.join("\n");
    if text.ends_with('\n') && !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

fn visit(
    entry: &fs::DirEntry,
    dirs: &mut Vec<PathBuf>,
    paths: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let path = entry.path();
    if entry.file_type()?.is_dir() {
        dirs.extend(
            (!matches!(entry.file_name().to_str(), Some("target" | ".git" | ".titania")))
                .then_some(path),
        );
    } else if path.file_name().is_some_and(|s| {
        [".rs", ".py", ".sh"].iter().any(|ext| s.as_encoded_bytes().ends_with(ext.as_bytes()))
    }) && !path.is_dir()
    {
        paths.push(path);
    }
    Ok(())
}
fn default_targets() -> io::Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for root in ["crates", "fixtures", "titania", "verification", "scripts"] {
        let path = PathBuf::from(root);
        dirs.extend((path.try_exists()? && path.metadata()?.is_dir()).then_some(path));
    }
    let mut paths = Vec::new();
    while let Some(dir) = dirs.pop() {
        fs::read_dir(dir)?.try_for_each(|entry| visit(&entry?, &mut dirs, &mut paths))?;
    }
    paths.sort();
    Ok(paths)
}

fn drop_parent(path: &mut PathBuf) {
    path.pop();
}
fn exempt(path: &Path) -> io::Result<bool> {
    let cwd = env::current_dir()?;
    let mut normalized = PathBuf::new();
    for part in cwd.join(path).components() {
        match part {
            Component::ParentDir => drop_parent(&mut normalized),
            _ => normalized.push(part),
        }
    }
    Ok(MARKER_FIXTURE_EXEMPTIONS.iter().any(|name| normalized == cwd.join(name)))
}

#[derive(Clone, Copy)]
enum Action {
    Inspect,
    Rewrite,
}

fn process(path: &Path, action: Action) -> io::Result<bool> {
    if exempt(path)? {
        return Ok(false);
    }
    let text = fs::read_to_string(path)?.replace("\r\n", "\n").replace('\r', "\n");
    let name = path.as_os_str().as_encoded_bytes();
    let result = if name.ends_with(b".sh") {
        strip_script(&text, Language::Shell)
    } else if name.ends_with(b".py") {
        strip_script(&text, Language::Python)
    } else {
        strip_rust(&text)
    };
    if result == text {
        return Ok(false);
    }
    writeln!(io::stdout().lock(), "{}", path.display())?;
    if matches!(action, Action::Rewrite) {
        fs::write(path, result)?;
    }
    Ok(true)
}

fn invalid_option(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, s.to_owned())
}
fn main() -> io::Result<ExitCode> {
    let mut action = Action::Inspect;
    let mut check = false;
    let mut paths = Vec::new();
    for arg in env::args_os().skip(1) {
        match arg.to_str() {
            Some("--write") => action = Action::Rewrite,
            Some("--check") => check = true,
            Some(s) if s.starts_with("--") => Err(invalid_option(s))?,
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    if paths.is_empty() {
        paths = default_targets()?;
    }
    let mut dirty = false;
    for path in paths {
        dirty |= process(&path, action)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    }
    Ok(if dirty && check { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_literals_and_nested_blocks() {
        let literals =
            r###"fn f<'a>(s: &'a str) { let c = '"'; let s = r##""# // /*"##; let x = "\"//"; }"###;
        assert_eq!(
            strip_rust(&format!("{literals} // tail\n\na/* one /* two */ */b\n// gone\n")),
            format!("{literals}\n\na b\n")
        );
        assert_eq!(strip_rust("\"a  \n//b\"  \n\t\n"), "\"a  \n//b\"\n\n");
    }

    #[test]
    fn triple_quotes_escape_and_resume() {
        assert_eq!(
            strip_script("'''\n# kept\n'''# gone\ns = \"\\\"#\" # gone\n", Language::Python),
            "'''\n# kept\n'''\ns = \"\\\"#\"\n"
        );
    }

    #[test]
    fn shell_queue_and_embedded_language() {
        let source = "#!/bin/sh\ncat <<- 'A B' <<PYEOF\n\t# text\n\tA B\n# gone\nx='#' # gone\nPYEOF\necho ${x#y} $#;# gone\n";
        assert_eq!(
            strip_script(source, Language::Shell),
            "#!/bin/sh\ncat <<- 'A B' <<PYEOF\n\t# text\n\tA B\nx='#'\nPYEOF\necho ${x#y} $#;\n"
        );
        let unfinished = "cat <<PYEOF\n# pending\n";
        assert_eq!(strip_script(unfinished, Language::Shell), unfinished);
    }

    #[test]
    fn single_exemption() -> io::Result<()> {
        let [fixture] = MARKER_FIXTURE_EXEMPTIONS;
        assert!(exempt(Path::new(fixture))?);
        assert!(exempt(&env::current_dir()?.join(fixture))?);
        assert!(!exempt(&Path::new("other").join(fixture))?);
        Ok(())
    }
}
