#![no_main]

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!("fuzz_verifier_verdict requires the Linux x86_64 production proof lane");

use libfuzzer_sys::fuzz_target;

use titania_lanes::production_proof::{VerdictError, decode_verifier_verdict};

const MAX_NESTING: usize = 127;
const VERUS_VERSION: &str = "0.2026.05.05.d03e906";
const VERUS_TOOLCHAIN: &str = "1.95.0-x86_64-unknown-linux-gnu";
const VERUS_COMMIT: &str = "d03e9063f15af2b5d1668be45bb7ccd5e8544f4c";

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Verified(u64),
    Json,
    Identity,
    Incomplete,
    Unexpected,
}

type Scanned<T> = Result<T, ()>;

struct Report {
    encountered_error: bool,
    encountered_vir_error: bool,
    entire: bool,
    success: bool,
    verified: u64,
    errors: u64,
}

struct Tool {
    profile: String,
    version: String,
    toolchain: String,
    commit: String,
    os: String,
    arch: String,
}

struct Number<'a> {
    negative: bool,
    integer: bool,
    digits: &'a [u8],
}

impl Number<'_> {
    fn as_u64(&self) -> Option<u64> {
        if !self.integer || self.negative {
            return None;
        }
        self.digits.iter().try_fold(0_u64, |acc, &digit| {
            acc.checked_mul(10)?.checked_add(u64::from(digit - b'0'))
        })
    }
}

struct Scanner<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Scanner<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0, depth: 0 }
    }

    fn skip_ws(&mut self) {
        self.pos += self.run_len(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'));
    }

    fn bump(&mut self) -> Scanned<u8> {
        let byte = *self.bytes.get(self.pos).ok_or(())?;
        self.pos += 1;
        Ok(byte)
    }

    fn next_token(&mut self) -> Scanned<u8> {
        self.skip_ws();
        self.bump()
    }

    fn peek_token(&mut self) -> Scanned<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied().ok_or(())
    }

    fn enter(&mut self) -> Scanned<()> {
        self.depth += 1;
        if self.depth > MAX_NESTING { Err(()) } else { Ok(()) }
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn literal(&mut self, word: &[u8]) -> Scanned<()> {
        self.skip_ws();
        let end = self.pos.checked_add(word.len()).ok_or(())?;
        if self.bytes.get(self.pos..end) == Some(word) {
            self.pos = end;
            Ok(())
        } else {
            Err(())
        }
    }

    fn boolean(&mut self) -> Scanned<bool> {
        if self.literal(b"true").is_ok() {
            return Ok(true);
        }
        self.literal(b"false").map(|()| false)
    }

    fn digit_run(&mut self) -> usize {
        let count = self.run_len(|byte| byte.is_ascii_digit());
        self.pos += count;
        count
    }

    fn run_len(&self, accepts: impl Fn(u8) -> bool) -> usize {
        self.bytes
            .get(self.pos..)
            .map_or(0, |tail| tail.iter().copied().take_while(|&byte| accepts(byte)).count())
    }

    fn number(&mut self) -> Scanned<Number<'a>> {
        self.skip_ws();
        let negative = self.bytes.get(self.pos) == Some(&b'-');
        if negative {
            self.pos += 1;
        }
        let start = self.pos;
        match self.bytes.get(self.pos).copied() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.digit_run();
            }
            _ => return Err(()),
        }
        let int_end = self.pos;
        let mut integer = true;
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            integer = false;
            if self.digit_run() == 0 {
                return Err(());
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            integer = false;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if self.digit_run() == 0 {
                return Err(());
            }
        }
        let digits = self.bytes.get(start..int_end).ok_or(())?;
        Ok(Number { negative, integer, digits })
    }

    fn hex4(&mut self) -> Scanned<u16> {
        let mut value: u16 = 0;
        for _ in 0..4 {
            let digit = match self.bump()? {
                byte @ b'0'..=b'9' => byte - b'0',
                byte @ b'a'..=b'f' => byte - b'a' + 10,
                byte @ b'A'..=b'F' => byte - b'A' + 10,
                _ => return Err(()),
            };
            value = (value << 4) | u16::from(digit);
        }
        Ok(value)
    }

    fn unicode_escape(&mut self, out: &mut Vec<u8>) -> Scanned<()> {
        let unit = self.hex4()?;
        let scalar = match unit {
            0xD800..=0xDBFF => {
                if self.bump()? != b'\\' || self.bump()? != b'u' {
                    return Err(());
                }
                let low = self.hex4()?;
                if !(0xDC00..=0xDFFF).contains(&low) {
                    return Err(());
                }
                0x1_0000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00)
            }
            0xDC00..=0xDFFF => return Err(()),
            _ => u32::from(unit),
        };
        let mut buffer = [0_u8; 4];
        let encoded = char::from_u32(scalar).ok_or(())?.encode_utf8(&mut buffer);
        out.extend_from_slice(encoded.as_bytes());
        Ok(())
    }

    fn string(&mut self) -> Scanned<String> {
        if self.next_token()? != b'"' {
            return Err(());
        }
        let mut out = Vec::new();
        for _ in self.pos..self.bytes.len() {
            match self.bump()? {
                b'"' => return String::from_utf8(out).map_err(|_| ()),
                b'\\' => self.string_escape(&mut out)?,
                0x00..=0x1f => return Err(()),
                byte => out.push(byte),
            }
        }
        Err(())
    }

    fn string_escape(&mut self, out: &mut Vec<u8>) -> Scanned<()> {
        let byte = match self.bump()? {
            byte @ (b'"' | b'\\' | b'/') => byte,
            b'b' => 0x08,
            b'f' => 0x0c,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'u' => return self.unicode_escape(out),
            _ => return Err(()),
        };
        out.push(byte);
        Ok(())
    }

    fn object(&mut self, mut member: impl FnMut(&mut Self, &str) -> Scanned<()>) -> Scanned<()> {
        if self.next_token()? != b'{' {
            return Err(());
        }
        self.enter()?;
        if self.peek_token()? == b'}' {
            self.pos += 1;
            self.leave();
            return Ok(());
        }
        for _ in self.pos..self.bytes.len() {
            let key = self.string()?;
            if self.next_token()? != b':' {
                return Err(());
            }
            member(self, &key)?;
            match self.next_token()? {
                b',' => {}
                b'}' => {
                    self.leave();
                    return Ok(());
                }
                _ => return Err(()),
            }
        }
        Err(())
    }

    fn array(&mut self) -> Scanned<()> {
        if self.next_token()? != b'[' {
            return Err(());
        }
        self.enter()?;
        if self.peek_token()? == b']' {
            self.pos += 1;
            self.leave();
            return Ok(());
        }
        for _ in self.pos..self.bytes.len() {
            self.skip_value()?;
            match self.next_token()? {
                b',' => {}
                b']' => {
                    self.leave();
                    return Ok(());
                }
                _ => return Err(()),
            }
        }
        Err(())
    }

    fn skip_value(&mut self) -> Scanned<()> {
        match self.peek_token()? {
            b'{' => self.object(|scanner, _| scanner.skip_value()),
            b'[' => self.array(),
            b'"' => self.string().map(|_| ()),
            b't' => self.literal(b"true"),
            b'f' => self.literal(b"false"),
            b'n' => self.literal(b"null"),
            b'-' | b'0'..=b'9' => self.skip_json_number(),
            _ => Err(()),
        }
    }

    fn skip_json_number(&mut self) -> Scanned<()> {
        let start = self.pos;
        self.number()?;
        let token = self.bytes.get(start..self.pos).ok_or(())?;
        serde_json::from_slice::<serde_json::Number>(token).map(|_| ()).map_err(|_| ())
    }

    fn integer(&mut self) -> Scanned<u64> {
        self.number()?.as_u64().ok_or(())
    }

    fn report(&mut self) -> Scanned<Report> {
        let mut encountered_error: Option<bool> = None;
        let mut encountered_vir_error: Option<bool> = None;
        let mut entire: Option<bool> = None;
        let mut success: Option<bool> = None;
        let mut verified: Option<u64> = None;
        let mut errors: Option<u64> = None;
        self.object(|s, key| match key {
            "encountered-error" => {
                let value = s.boolean()?;
                assign(&mut encountered_error, value)
            }
            "encountered-vir-error" => {
                let value = s.boolean()?;
                assign(&mut encountered_vir_error, value)
            }
            "is-verifying-entire-crate" => {
                let value = s.boolean()?;
                assign(&mut entire, value)
            }
            "success" => {
                let value = s.boolean()?;
                assign(&mut success, value)
            }
            "verified" => {
                let value = s.integer()?;
                assign(&mut verified, value)
            }
            "errors" => {
                let value = s.integer()?;
                assign(&mut errors, value)
            }
            _ => Err(()),
        })?;
        Ok(Report {
            encountered_error: encountered_error.ok_or(())?,
            encountered_vir_error: encountered_vir_error.ok_or(())?,
            entire: entire.ok_or(())?,
            success: success.ok_or(())?,
            verified: verified.ok_or(())?,
            errors: errors.ok_or(())?,
        })
    }

    fn platform(&mut self) -> Scanned<(String, String)> {
        let mut os: Option<String> = None;
        let mut arch: Option<String> = None;
        self.object(|s, key| match key {
            "os" => {
                let value = s.string()?;
                assign(&mut os, value)
            }
            "arch" => {
                let value = s.string()?;
                assign(&mut arch, value)
            }
            _ => Err(()),
        })?;
        Ok((os.ok_or(())?, arch.ok_or(())?))
    }

    fn tool(&mut self) -> Scanned<Tool> {
        let mut profile: Option<String> = None;
        let mut version: Option<String> = None;
        let mut toolchain: Option<String> = None;
        let mut commit: Option<String> = None;
        let mut platform: Option<(String, String)> = None;
        self.object(|s, key| match key {
            "profile" => {
                let value = s.string()?;
                assign(&mut profile, value)
            }
            "version" => {
                let value = s.string()?;
                assign(&mut version, value)
            }
            "toolchain" => {
                let value = s.string()?;
                assign(&mut toolchain, value)
            }
            "commit" => {
                let value = s.string()?;
                assign(&mut commit, value)
            }
            "platform" => {
                let value = s.platform()?;
                assign(&mut platform, value)
            }
            _ => Err(()),
        })?;
        let (os, arch) = platform.ok_or(())?;
        Ok(Tool {
            profile: profile.ok_or(())?,
            version: version.ok_or(())?,
            toolchain: toolchain.ok_or(())?,
            commit: commit.ok_or(())?,
            os,
            arch,
        })
    }

    fn document(&mut self) -> Scanned<(Report, Tool)> {
        let mut details: Option<()> = None;
        let mut times: Option<()> = None;
        let mut report: Option<Report> = None;
        let mut tool: Option<Tool> = None;
        self.object(|s, key| match key {
            "func-details" => {
                s.object(|s, _| s.skip_value())?;
                assign(&mut details, ())
            }
            "times-ms" => {
                s.skip_value()?;
                assign(&mut times, ())
            }
            "verification-results" => {
                let value = s.report()?;
                assign(&mut report, value)
            }
            "verus" => {
                let value = s.tool()?;
                assign(&mut tool, value)
            }
            _ => Err(()),
        })?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(());
        }
        details.ok_or(())?;
        Ok((report.ok_or(())?, tool.ok_or(())?))
    }
}

fn assign<T>(slot: &mut Option<T>, value: T) -> Scanned<()> {
    if slot.is_some() {
        Err(())
    } else {
        *slot = Some(value);
        Ok(())
    }
}

fn tool_is_current(tool: &Tool) -> bool {
    tool.profile == "release"
        && tool.version == VERUS_VERSION
        && tool.toolchain == VERUS_TOOLCHAIN
        && tool.commit == VERUS_COMMIT
        && tool.os == "linux"
        && tool.arch == "x86_64"
}

fn reference(bytes: &[u8]) -> Verdict {
    if std::str::from_utf8(bytes).is_err() {
        return Verdict::Json;
    }
    let Ok((report, tool)) = Scanner::new(bytes).document() else {
        return Verdict::Json;
    };
    if !tool_is_current(&tool) {
        return Verdict::Identity;
    }
    let complete = report.entire && report.success;
    let clean = !report.encountered_error && !report.encountered_vir_error && report.errors == 0;
    if complete && clean && report.verified > 0 {
        Verdict::Verified(report.verified)
    } else {
        Verdict::Incomplete
    }
}

fn observed(bytes: &[u8]) -> Verdict {
    match decode_verifier_verdict(bytes) {
        Ok(verified) => Verdict::Verified(verified),
        Err(VerdictError::Json(_)) => Verdict::Json,
        Err(VerdictError::Identity) => Verdict::Identity,
        Err(VerdictError::Incomplete) => Verdict::Incomplete,
        Err(VerdictError::Failed | VerdictError::TimedOut) => Verdict::Unexpected,
    }
}

fn agrees(bytes: &[u8]) -> bool {
    reference(bytes) == observed(bytes)
}

fuzz_target!(|bytes: &[u8]| {
    assert!(agrees(bytes), "verdict decoder disagreed with the reference model");
});
