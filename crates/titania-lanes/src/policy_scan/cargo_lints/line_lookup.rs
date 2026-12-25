#[must_use]
pub(super) fn find_lint_line(content: &str, table_prefix: &str, category: &str, key: &str) -> u32 {
    let section = format!("[{table_prefix}.{category}]");
    let key_line = content
        .lines()
        .enumerate()
        .scan(false, move |in_section, (line_index, line)| {
            Some(section_line(&section, in_section, line_index, line))
        })
        .flatten()
        .find_map(|(line, trimmed)| line_matches_key(trimmed, key).then_some(line));
    key_line
        .or_else(|| header_line(content, &format!("[{table_prefix}.{category}.{key}]")))
        .map_or(0, |line| line)
}

fn header_line(content: &str, header: &str) -> Option<u32> {
    content
        .lines()
        .enumerate()
        .find(|(_, line)| without_comment(line) == header)
        .map(|(line_index, _)| line_number(line_index))
}

fn section_line<'a>(
    section: &str,
    in_section: &mut bool,
    line_index: usize,
    line: &'a str,
) -> Option<(u32, &'a str)> {
    let trimmed = without_comment(line);
    if is_table_header(trimmed) {
        *in_section = trimmed == section;
        return None;
    }
    if *in_section {
        return Some((line_number(line_index), trimmed));
    }
    None
}

fn line_matches_key(line: &str, key: &str) -> bool {
    match line.split_once('=') {
        Some((actual_key, _)) => {
            actual_key.trim().trim_matches(['"', '\'']).replace('-', "_") == key
        }
        None => false,
    }
}

fn without_comment(line: &str) -> &str {
    line.split_once('#').map_or(line, |(code, _)| code).trim()
}

fn is_table_header(line: &str) -> bool {
    line.starts_with('[') && !line.starts_with("[[") && line.ends_with(']')
}

fn line_number(zero_based: usize) -> u32 {
    u32::try_from(zero_based.saturating_add(1)).map_or(u32::MAX, |line| line)
}

#[cfg(test)]
mod tests {
    use super::{find_lint_line, is_table_header};

    #[test]
    fn comments_quotes_and_hyphens_do_not_hide_the_line() {
        let content = "[lints.clippy] # policy\n\"unwrap-used\" = \"allow\" # why\n";
        assert_eq!(find_lint_line(content, "lints", "clippy", "unwrap_used"), 2);
    }

    #[test]
    fn table_headers_need_single_brackets_on_both_ends() {
        assert!(is_table_header("[lints]"));
        assert!(!is_table_header("[[bin]]"));
        assert!(!is_table_header("[lints"));
        assert!(!is_table_header("lints]"));
    }
}
