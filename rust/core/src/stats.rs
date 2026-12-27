mod store;
mod scan;
mod breakdown;

pub use store::*;
pub use scan::*;
pub use breakdown::*;

const VERSION: u32 = 5;
const KEEP_DAYS: i64 = 400;
const RECENT_KEYS: usize = 16_384;
const SLICE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MODELS: usize = 256;
pub const UNKNOWN: &str = "(unknown)";
const OTHER_MODEL: &str = "(other)";
const WORKDAY_START_HOUR: u32 = 8;
const WORKDAY_END_HOUR: u32 = 18;
