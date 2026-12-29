use std::io;

/// Total and available memory of this computer, in bytes.
pub fn memory() -> io::Result<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/meminfo")?;
    let both = kib(&text, "MemTotal:").zip(kib(&text, "MemAvailable:"));
    both.ok_or_else(|| io::Error::other("/proc/meminfo lacks MemTotal or MemAvailable"))
}

fn kib(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|l| l.strip_prefix(name)?.split_ascii_whitespace().next()?.parse::<u64>().ok()).map(|k| k * 1024)
}

fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?.1.split_ascii_whitespace().nth(1)?.parse().ok()
}

/// Private and swapped memory of a process and all it started, in bytes.
pub fn used_by(pid: u32) -> io::Result<u64> {
    let all: Vec<(u32, u32)> = std::fs::read_dir("/proc")?.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok()).filter_map(|p| Some((p, parent_of(p)?))).collect();
    let mut tree = vec![pid];
    let mut next = 0;
    while let Some(&parent) = tree.get(next) {
        tree.extend(all.iter().filter(|(_, p)| *p == parent).map(|(child, _)| *child));
        next += 1;
    }
    // A process that ended or hides its memory counts for nothing, so its share stays reserved.
    Ok(tree.iter().filter_map(|p| std::fs::read_to_string(format!("/proc/{p}/smaps_rollup")).ok()).map(|t| own(&t)).sum())
}

fn own(rollup: &str) -> u64 {
    ["Private_Clean:", "Private_Dirty:", "Swap:"].iter().filter_map(|name| kib(rollup, name)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_and_swapped_pages_are_what_a_process_holds() {
        assert_eq!(own("Rss: 90 kB\nShared_Clean: 80 kB\nPrivate_Clean: 1 kB\nPrivate_Dirty: 2 kB\nSwap: 4 kB\nSwapPss: 3 kB\n"), 7 * 1024);
    }

    #[test]
    fn this_computer_and_this_process_are_read() {
        let (total, available) = memory().unwrap();
        assert!(available > 0 && available <= total, "{available} of {total}");
        assert!(used_by(std::process::id()).unwrap() > 0);
    }
}
