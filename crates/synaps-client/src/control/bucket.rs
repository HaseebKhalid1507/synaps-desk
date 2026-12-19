//! A token bucket on a monotonic clock's milliseconds (§4.5's rate limits).

/// `burst` tokens, refilled at `per_s` a second, counted in thousandths of
/// a token so every refill is exact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bucket {
    milli: u64,
    at: u64,
    burst: u64,
    per_s: u64,
}

impl Bucket {
    /// Full at time 0.
    pub(crate) const fn new(burst: u32, per_s: u32) -> Self {
        Bucket { milli: burst as u64 * 1_000, at: 0, burst: burst as u64, per_s: per_s as u64 }
    }

    /// Take one at `now_ms`; or, empty, how many ms until one is back.
    pub(crate) fn take(&mut self, now_ms: u64) -> Result<(), u64> {
        todo!("D2a-1: red")
    }
}
