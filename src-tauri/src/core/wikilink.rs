use serde::Serialize;
use std::io;
use std::path::{Path, PathBuf};

mod directory;
mod files;
pub(super) mod preview;
pub use files::{resolve_or_create, ResolvedWikiLink};

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum WikiLinkError {
    InvalidTarget,
    UnsupportedExtension,
    NoBaseDirectory,
    InvalidTabId,
    Ambiguous { candidates: Vec<String> },
    SymlinkEscape,
    Io { message: &'static str },
}

impl WikiLinkError {
    pub(crate) const IO: Self = Self::Io {
        message: "WikiLink file operation failed.",
    };
}

impl From<io::Error> for WikiLinkError {
    fn from(_: io::Error) -> Self {
        Self::IO
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct WikiTarget {
    relative: PathBuf,
}

impl WikiTarget {
    pub(super) fn parse(raw: &str) -> Result<Self, WikiLinkError> {
        let mut relative = PathBuf::new();
        if raw.chars().any(char::is_control) {
            return Err(WikiLinkError::InvalidTarget);
        }
        for name in raw.trim_start().split(['/', '\\']) {
            if matches!(name, "" | "." | "..")
                || name.ends_with('.') || name.ends_with(char::is_whitespace)
                || name.contains(['<', '>', ':', '"', '|', '?', '*'])
                || is_device_name(name)
            {
                return Err(WikiLinkError::InvalidTarget);
            }
            relative.push(name);
        }
        match relative.extension().and_then(|ext| ext.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown") => {
            }
            Some(_) => return Err(WikiLinkError::UnsupportedExtension),
            None => {
                relative.set_extension("md");
            }
        }
        Ok(Self { relative })
    }
}

fn is_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

#[derive(Clone, Copy)]
pub struct WikiLinkBases<'a> {
    pub active_file: Option<&'a Path>,
    pub workspace_root: Option<&'a Path>,
}

#[cfg(test)]
mod tests;
