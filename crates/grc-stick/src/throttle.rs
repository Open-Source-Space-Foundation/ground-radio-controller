//! Event throttling: at most `limit` emits, until the throttle is cleared.

/// Counts emits of one event and refuses the ones past the limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Throttle {
    limit: u8,
    count: u8,
}

impl Throttle {
    /// A throttle that allows `limit` emits between clears.
    #[must_use]
    pub const fn new(limit: u8) -> Self {
        Self { limit, count: 0 }
    }

    /// Whether the caller may emit now. Counts the emit if so.
    pub const fn allow(&mut self) -> bool {
        if self.count < self.limit {
            self.count = self.count.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Lets the next `limit` emits through. Call it when the fault is over,
    /// for example when a downlink packet is delivered.
    pub const fn clear(&mut self) {
        self.count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_allows_the_limit_then_refuses() {
        let mut throttle = Throttle::new(2);
        assert!([throttle.allow(), throttle.allow(), throttle.allow()] == [true, true, false]);
    }

    #[test]
    fn clearing_lets_the_next_ones_through() {
        let mut throttle = Throttle::new(2);
        while throttle.allow() {}
        throttle.clear();
        assert!(throttle.allow());
    }

    #[test]
    fn a_limit_of_zero_never_allows() {
        assert!(!Throttle::new(0).allow());
    }
}
