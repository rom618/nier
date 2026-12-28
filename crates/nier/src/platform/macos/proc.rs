pub use crate::platform::shared::Proc;

pub fn list_own() -> Vec<Proc> {
    Vec::new()
}

pub fn start_time(_pid: u32) -> Option<u64> {
    None
}

pub fn bytes_read() -> Option<u64> {
    None
}
