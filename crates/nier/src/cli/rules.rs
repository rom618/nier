//! `nier rules check <folder>`: what a rules repository offers, for its own CI.

use crate::services::rules_repo;
use std::path::Path;

pub fn check(folder: &Path) -> i32 {
    match rules_repo::read_folder(folder) {
        Ok(read) => {
            let bytes: usize = read.repo.rules.iter().map(|r| r.text.len()).sum();
            println!("{}: {} rules, {bytes} bytes", read.repo.name, read.repo.rules.len());
            for rule in &read.repo.rules {
                println!("  {}: {} ({} bytes)", rule.id, rule.title, rule.text.len());
            }
            for left in &read.left_aside {
                println!("{left}");
            }
            0
        }
        Err(problems) => {
            for problem in problems {
                eprintln!("{problem}");
            }
            1
        }
    }
}
