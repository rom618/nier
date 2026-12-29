//! The words of `nier setup`, where Nier installs itself: Windows and a Mac.

use std::path::PathBuf;

pub const USAGE: &str = "usage: nier setup install [--from DIR] [--update-url URL] [--no-desktop] [--mcp|--no-mcp] [--dry-run] | uninstall [--purge] | status";

#[derive(Debug, PartialEq)]
pub enum Command {
    Install(Options),
    /// `after` is the process this copy waits for before it removes the files.
    Uninstall { purge: bool, after: Option<u32> },
    Status,
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let (verb, rest) = args.split_first().ok_or(USAGE)?;
    let mut words = rest.iter();
    match verb.as_str() {
        "install" => Options::parse(words).map(Command::Install),
        "uninstall" => {
            let (mut purge, mut after) = (false, None);
            while let Some(word) = words.next() {
                match word.as_str() {
                    "--purge" => purge = true,
                    "--after" => after = Some(words.next().and_then(|p| p.parse().ok()).ok_or(USAGE)?),
                    _ => return Err(USAGE.into()),
                }
            }
            Ok(Command::Uninstall { purge, after })
        }
        "status" if rest.is_empty() => Ok(Command::Status),
        _ => Err(USAGE.into()),
    }
}

#[derive(Debug, PartialEq)]
pub struct Options {
    pub from: Option<PathBuf>,
    pub update_url: Option<String>,
    pub desktop: bool,
    pub mcp: Option<bool>,
    pub dry_run: bool,
}

impl Options {
    pub fn parse<'a>(mut words: impl Iterator<Item = &'a String>) -> Result<Self, String> {
        let mut options = Self { from: None, update_url: None, desktop: true, mcp: None, dry_run: false };
        while let Some(word) = words.next() {
            match word.as_str() {
                "--from" => options.from = Some(words.next().ok_or(USAGE)?.into()),
                "--update-url" => options.update_url = Some(words.next().ok_or(USAGE)?.trim_end_matches('/').to_string()),
                "--no-desktop" => options.desktop = false,
                "--mcp" => options.mcp = Some(true),
                "--no-mcp" => options.mcp = Some(false),
                "--dry-run" => options.dry_run = true,
                _ => return Err(USAGE.into()),
            }
        }
        Ok(options)
    }
}
