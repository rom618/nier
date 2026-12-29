use std::io;

pub fn memory() -> io::Result<(u64, u64)> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Nier cannot read this computer's memory on macOS yet"))
}

pub fn used_by(_pid: u32) -> io::Result<u64> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Nier cannot read a process's memory on macOS yet"))
}
