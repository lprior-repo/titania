#![no_main]

use std::fmt::Write as _;

use libfuzzer_sys::fuzz_target;

use titania_lanes::proof_registry::{
    Registry, RegistryAuthority, RegistryEntry, RegistryError, parse_registry,
};

#[derive(Debug, PartialEq, Eq)]
enum Rejection {
    MissingVersion,
    InvalidVersion { line: u32, value: String },
    MissingTargets,
    UnexpectedLine { line: u32 },
    EmptyPath { line: u32 },
    DuplicatePath { path: String },
    InvalidAuthority { line: u32, value: String },
    MisplacedAuthority { line: u32 },
}

fn rejection(error: &RegistryError) -> Rejection {
    match error {
        RegistryError::MissingVersion => Rejection::MissingVersion,
        RegistryError::InvalidVersion { line, value } => {
            Rejection::InvalidVersion { line: *line, value: value.clone() }
        }
        RegistryError::MissingTargets => Rejection::MissingTargets,
        RegistryError::UnexpectedLine { line } => Rejection::UnexpectedLine { line: *line },
        RegistryError::EmptyPath { line } => Rejection::EmptyPath { line: *line },
        RegistryError::DuplicatePath { path } => Rejection::DuplicatePath { path: path.clone() },
        RegistryError::InvalidAuthority { line, value } => {
            Rejection::InvalidAuthority { line: *line, value: value.clone() }
        }
        RegistryError::MisplacedAuthority { line } => Rejection::MisplacedAuthority { line: *line },
    }
}

#[derive(Default)]
struct Model {
    version: Option<u32>,
    targets: bool,
    entries: Vec<(String, Option<RegistryAuthority>)>,
}

impl Model {
    fn step(&mut self, text: &str, line: u32) -> Result<(), Rejection> {
        if text.is_empty() || text.starts_with('#') {
            return Ok(());
        }
        if text == "targets:" {
            return self.open_targets(line);
        }
        if let Some(rest) = text.strip_prefix("version:") {
            return self.set_version(rest.trim(), line);
        }
        if let Some(rest) = text.strip_prefix("- path:") {
            return self.add_path(rest.trim(), line);
        }
        if let Some(rest) = text.strip_prefix("authority:") {
            return self.set_authority(rest.trim(), line);
        }
        Err(Rejection::UnexpectedLine { line })
    }

    fn open_targets(&mut self, line: u32) -> Result<(), Rejection> {
        if self.targets {
            return Err(Rejection::UnexpectedLine { line });
        }
        self.targets = true;
        Ok(())
    }

    fn set_version(&mut self, value: &str, line: u32) -> Result<(), Rejection> {
        if self.version.is_some() {
            return Err(Rejection::UnexpectedLine { line });
        }
        match parse_version(value) {
            Some(version) => {
                self.version = Some(version);
                Ok(())
            }
            None => Err(Rejection::InvalidVersion { line, value: value.to_owned() }),
        }
    }

    fn add_path(&mut self, path: &str, line: u32) -> Result<(), Rejection> {
        if !self.targets {
            return Err(Rejection::UnexpectedLine { line });
        }
        if path.is_empty() {
            return Err(Rejection::EmptyPath { line });
        }
        if self.entries.iter().any(|(existing, _)| existing == path) {
            return Err(Rejection::DuplicatePath { path: path.to_owned() });
        }
        self.entries.push((path.to_owned(), None));
        Ok(())
    }

    fn set_authority(&mut self, value: &str, line: u32) -> Result<(), Rejection> {
        let authority = match value {
            "production" => RegistryAuthority::Production,
            "smoke-fixture" => RegistryAuthority::SmokeFixture,
            _ => {
                return Err(Rejection::InvalidAuthority { line, value: value.to_owned() });
            }
        };
        let targets = self.targets;
        match self.entries.last_mut() {
            Some(entry) if targets && entry.1.is_none() => {
                entry.1 = Some(authority);
                Ok(())
            }
            _ => Err(Rejection::MisplacedAuthority { line }),
        }
    }

    fn finish(self) -> Result<Registry, Rejection> {
        let version = self.version.ok_or(Rejection::MissingVersion)?;
        if !self.targets {
            return Err(Rejection::MissingTargets);
        }
        let targets = self
            .entries
            .into_iter()
            .map(|(path, authority)| RegistryEntry {
                path,
                authority: authority.map_or(RegistryAuthority::Production, std::convert::identity),
            })
            .collect();
        Ok(Registry { version, targets })
    }
}

fn parse_version(value: &str) -> Option<u32> {
    let digits = value.strip_prefix('+').map_or(value, std::convert::identity);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number = digits
        .bytes()
        .try_fold(0_u32, |acc, byte| acc.checked_mul(10)?.checked_add(u32::from(byte - b'0')))?;
    (number > 0).then_some(number)
}

fn reference(content: &str) -> Result<Registry, Rejection> {
    let mut model = Model::default();
    for (index, raw) in content.lines().enumerate() {
        let line = u32::try_from(index.saturating_add(1)).map_or(u32::MAX, std::convert::identity);
        model.step(raw.trim(), line)?;
    }
    model.finish()
}

fn canonical(registry: &Registry) -> String {
    let mut encoded = format!("version: {}\ntargets:\n", registry.version);
    for entry in &registry.targets {
        let role = match entry.authority {
            RegistryAuthority::Production => "production",
            RegistryAuthority::SmokeFixture => "smoke-fixture",
        };
        writeln!(encoded, "  - path: {}\n    authority: {role}", entry.path)
            .expect("writing a String cannot fail");
    }
    encoded
}

fn agrees(content: &str) -> bool {
    let actual = parse_registry(content).map_err(|error| rejection(&error));
    if reference(content) != actual {
        return false;
    }
    match actual {
        Ok(registry) => {
            parse_registry(&canonical(&registry)).is_ok_and(|decoded| decoded == registry)
        }
        Err(_) => true,
    }
}

fuzz_target!(|bytes: &[u8]| {
    if let Ok(text) = core::str::from_utf8(bytes) {
        assert!(agrees(text), "registry parser disagreed with the reference model");
    }
});
