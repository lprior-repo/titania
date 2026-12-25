use std::{iter::Peekable, str::Chars};

use super::{SourceLine, SourceLineState, finish_owned};

pub(super) fn parse_owned<'a>(raw: &'a str, state: &mut SourceLineState) -> SourceLine<'a> {
    let parser = SourceLineParser::new(raw, *state);
    let result = parser.parse();
    *state = result.state;
    result.line
}

struct ParseResult<'a> {
    line: SourceLine<'a>,
    state: SourceLineState,
}

struct SourceLineParser<'a> {
    chars: Peekable<Chars<'a>>,
    code: String,
    state: InternalState,
}

fn drain_steps(parser: &mut SourceLineParser<'_>) {
    let mut step = parser.consume_next();
    while let Some(scan) = step {
        step = parser.consume_while_going(scan);
    }
}

fn count_hashes(chars: &mut Peekable<Chars<'_>>) -> u8 {
    let mut hash_count = 0u8;
    let mut pound = chars.next_if_eq(&'#');
    while let Some(seen) = pound {
        hash_count = hash_count.saturating_add(1);
        pound = (seen == '#').then(|| chars.next_if_eq(&'#')).flatten();
    }
    hash_count
}

fn skip_char_literal(chars: &mut Peekable<Chars<'_>>) -> bool {
    match chars.next() {
        Some('\\') => chars.skip(1).any(|ch| ch == '\''),
        _ => chars.next() == Some('\''),
    }
}

#[derive(Clone, Copy)]
enum InternalState {
    Code,
    BlockComment(u16),
    String(StringMode),
    RawString(u8),
}

impl InternalState {
    const fn from_source(state: SourceLineState) -> Self {
        match state {
            SourceLineState::Code => Self::Code,
            SourceLineState::BlockComment => Self::BlockComment(1),
            SourceLineState::NestedBlockComment { depth } => from_nested(depth),
            SourceLineState::String => Self::String(StringMode::Normal),
            SourceLineState::RawString { hashes } => Self::RawString(hashes),
        }
    }

    const fn to_source(self) -> SourceLineState {
        match self {
            Self::Code | Self::BlockComment(0) => SourceLineState::Code,
            Self::BlockComment(1) => SourceLineState::BlockComment,
            Self::BlockComment(depth) => SourceLineState::NestedBlockComment { depth },
            Self::String(_) => SourceLineState::String,
            Self::RawString(hashes) => SourceLineState::RawString { hashes },
        }
    }
}

impl<'a> SourceLineParser<'a> {
    fn new(raw: &'a str, state: SourceLineState) -> Self {
        Self {
            chars: raw.chars().peekable(),
            code: String::with_capacity(raw.len()),
            state: InternalState::from_source(state),
        }
    }

    fn parse(mut self) -> ParseResult<'a> {
        drain_steps(&mut self);
        self.finish()
    }

    fn consume_next(&mut self) -> Option<ScanStep> {
        self.chars.next().map(|ch| self.consume_char(ch))
    }

    fn consume_while_going(&mut self, scan: ScanStep) -> Option<ScanStep> {
        ScanStep::keep_going(scan).then(|| self.consume_next()).flatten()
    }

    fn consume_char(&mut self, ch: char) -> ScanStep {
        match self.state {
            InternalState::Code => self.consume_code(ch),
            InternalState::BlockComment(depth) => self.consume_block_comment(ch, depth),
            InternalState::String(mode) => self.consume_string(ch, mode),
            InternalState::RawString(hash_count) => self.consume_raw_string(ch, hash_count),
        }
    }

    fn consume_block_comment(&mut self, ch: char, depth: u16) -> ScanStep {
        let _updated = self
            .block_comment_opens(ch)
            .then(|| self.open_nested_block_comment(depth))
            .or_else(|| self.block_comment_closes(ch).then(|| self.close_block_comment(depth)));
        ScanStep::Continue
    }

    fn block_comment_opens(&mut self, ch: char) -> bool {
        ch == '/' && self.chars.peek().is_some_and(|next| *next == '*')
    }

    fn block_comment_closes(&mut self, ch: char) -> bool {
        ch == '*' && self.chars.peek().is_some_and(|next| *next == '/')
    }

    fn open_nested_block_comment(&mut self, depth: u16) {
        let _star = self.chars.next();
        self.state = InternalState::BlockComment(depth.saturating_add(1));
    }

    fn close_block_comment(&mut self, depth: u16) {
        let _slash = self.chars.next();
        self.state = decremented_block_state(depth);
    }

    const fn consume_string(&mut self, ch: char, mode: StringMode) -> ScanStep {
        StringToken::read(ch, mode).apply(self)
    }

    fn consume_code(&mut self, ch: char) -> ScanStep {
        self.try_enter_raw_string(ch).or_else(|| self.try_skip_char_literal(ch)).map_or_else(
            || CodeToken::read(ch, self.chars.peek()).apply(self),
            |()| ScanStep::Continue,
        )
    }

    fn try_skip_char_literal(&mut self, first: char) -> Option<()> {
        (first == '\'').then_some(())?;
        let mut probe = self.chars.clone();
        skip_char_literal(&mut probe).then_some(())?;
        self.chars = probe;
        self.code.push(' ');
        Some(())
    }

    fn try_enter_raw_string(&mut self, first: char) -> Option<()> {
        let glued =
            self.code.chars().next_back().is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
        (!glued).then_some(())?;
        let mut probe = self.chars.clone();
        let hash_count = Self::parse_raw_prefix(first, &mut probe)?;
        self.chars = probe;
        self.code.push(' ');
        self.state = InternalState::RawString(hash_count);
        Some(())
    }

    fn parse_raw_prefix(first: char, chars: &mut Peekable<Chars<'a>>) -> Option<u8> {
        match first {
            'r' => Self::parse_raw_after_r(chars),
            'b' | 'c' => Self::parse_byte_raw(chars),
            _ => None,
        }
    }

    fn parse_byte_raw(chars: &mut Peekable<Chars<'a>>) -> Option<u8> {
        let _raw_marker = chars.next_if_eq(&'r')?;
        Self::parse_raw_after_r(chars)
    }

    fn parse_raw_after_r(chars: &mut Peekable<Chars<'a>>) -> Option<u8> {
        let hash_count = Self::consume_hashes(chars);
        chars.next_if_eq(&'"').map(|_| hash_count)
    }

    fn consume_hashes(chars: &mut Peekable<Chars<'a>>) -> u8 {
        count_hashes(chars)
    }

    fn consume_raw_string(&mut self, ch: char, expected_hashes: u8) -> ScanStep {
        let _closed = (ch == '"').then(|| self.close_raw_string_if_match(expected_hashes));
        ScanStep::Continue
    }

    fn close_raw_string_if_match(&mut self, expected_hashes: u8) {
        let mut probe = self.chars.clone();
        let _closed = Self::consume_expected_hashes(&mut probe, expected_hashes)
            .then(|| self.close_raw_string(probe));
    }

    fn consume_expected_hashes(chars: &mut Peekable<Chars<'a>>, expected_hashes: u8) -> bool {
        (0..expected_hashes).try_fold((), |(), _| chars.next_if_eq(&'#').map(|_| ())).is_some()
    }

    fn close_raw_string(&mut self, next_chars: Peekable<Chars<'a>>) {
        self.chars = next_chars;
        self.code.push(' ');
        self.state = InternalState::Code;
    }

    fn start_block_comment(&mut self) -> ScanStep {
        let _star = self.chars.next();
        self.state = InternalState::BlockComment(1);
        ScanStep::Continue
    }

    fn start_string(&mut self) -> ScanStep {
        self.state = InternalState::String(StringMode::Normal);
        self.code.push(' ');
        ScanStep::Continue
    }

    const fn continue_string(&mut self, mode: StringMode) -> ScanStep {
        self.state = InternalState::String(mode);
        ScanStep::Continue
    }

    const fn end_string(&mut self) -> ScanStep {
        self.state = InternalState::Code;
        ScanStep::Continue
    }

    fn push_code(&mut self, ch: char) -> ScanStep {
        self.code.push(ch);
        ScanStep::Continue
    }

    fn finish(self) -> ParseResult<'a> {
        ParseResult { line: finish_owned(self.code), state: self.state.to_source() }
    }
}

#[derive(Clone, Copy)]
enum StringMode {
    Normal,
    Escaped,
}

enum ScanStep {
    Continue,
    Stop,
}

impl ScanStep {
    const fn keep_going(self) -> bool {
        matches!(self, Self::Continue)
    }
}

enum CodeToken {
    CodeChar(char),
    StringStart,
    BlockCommentStart,
    LineCommentStart,
}

impl CodeToken {
    const fn read(ch: char, next: Option<&char>) -> Self {
        match ch {
            '/' => Self::from_slash(SlashLookahead::read(next)),
            '"' => Self::StringStart,
            _ => Self::CodeChar(ch),
        }
    }

    const fn from_slash(lookahead: SlashLookahead) -> Self {
        match lookahead {
            SlashLookahead::Slash => Self::LineCommentStart,
            SlashLookahead::Star => Self::BlockCommentStart,
            SlashLookahead::Other => Self::CodeChar('/'),
        }
    }

    fn apply(self, parser: &mut SourceLineParser<'_>) -> ScanStep {
        match self {
            Self::CodeChar(ch) => parser.push_code(ch),
            Self::StringStart => parser.start_string(),
            Self::BlockCommentStart => parser.start_block_comment(),
            Self::LineCommentStart => ScanStep::Stop,
        }
    }
}

#[derive(Clone, Copy)]
enum SlashLookahead {
    Slash,
    Star,
    Other,
}

impl SlashLookahead {
    const fn read(next: Option<&char>) -> Self {
        match next.copied() {
            Some('/') => Self::Slash,
            Some('*') => Self::Star,
            Some(_) | None => Self::Other,
        }
    }
}

enum StringToken {
    Body,
    EscapeStart,
    EscapedChar,
    End,
}

impl StringToken {
    const fn read(ch: char, mode: StringMode) -> Self {
        match (mode, ch) {
            (StringMode::Escaped, _) => Self::EscapedChar,
            (StringMode::Normal, '\\') => Self::EscapeStart,
            (StringMode::Normal, '"') => Self::End,
            (StringMode::Normal, _) => Self::Body,
        }
    }

    const fn apply(self, parser: &mut SourceLineParser<'_>) -> ScanStep {
        match self {
            Self::Body | Self::EscapedChar => parser.continue_string(StringMode::Normal),
            Self::EscapeStart => parser.continue_string(StringMode::Escaped),
            Self::End => parser.end_string(),
        }
    }
}

const fn from_nested(depth: u16) -> InternalState {
    match depth {
        0 | 1 => InternalState::BlockComment(2),
        n => InternalState::BlockComment(n),
    }
}

const fn decremented_block_state(depth: u16) -> InternalState {
    match depth {
        0 | 1 => InternalState::Code,
        n => InternalState::BlockComment(n.saturating_sub(1)),
    }
}
