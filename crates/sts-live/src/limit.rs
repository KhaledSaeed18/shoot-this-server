//! Limits on how fast visitors can shoot and ask.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Instant;

/// Allows `rate` units per second on average and `burst` at once.
#[derive(Clone, Copy)]
pub struct Bucket {
    level: f64,
    filled: Instant,
}

#[derive(Clone, Copy)]
pub struct Rule {
    pub rate: f64,
    pub burst: f64,
}

impl Bucket {
    pub fn new(rule: Rule, now: Instant) -> Self {
        Bucket { level: rule.burst, filled: now }
    }

    fn refill(&mut self, rule: Rule, now: Instant) {
        let passed = now.duration_since(self.filled).as_secs_f64();
        self.level = (self.level + passed * rule.rate).min(rule.burst);
        self.filled = now;
    }

    /// Takes as much of `wanted` as there is, in whole units.
    pub fn take(&mut self, wanted: u32, rule: Rule, now: Instant) -> u32 {
        self.refill(rule, now);
        let granted = f64::from(wanted).min(self.level.floor()).max(0.0);
        self.level -= granted;
        granted as u32
    }
}

/// One bucket per visitor address.
pub struct PerVisitor {
    rule: Rule,
    buckets: HashMap<IpAddr, Bucket>,
}

impl PerVisitor {
    const MOST: usize = 10_000;

    pub fn new(rule: Rule) -> Self {
        PerVisitor { rule, buckets: HashMap::new() }
    }

    pub fn take(&mut self, visitor: IpAddr, wanted: u32, now: Instant) -> u32 {
        let rule = self.rule;
        if self.buckets.len() >= Self::MOST && !self.buckets.contains_key(&visitor) {
            // Forget everyone who has been quiet long enough to be full again.
            self.buckets.retain(|_, b| {
                b.refill(rule, now);
                b.level < rule.burst
            });
            if self.buckets.len() >= Self::MOST {
                return 0;
            }
        }
        self.buckets
            .entry(visitor)
            .or_insert_with(|| Bucket::new(rule, now))
            .take(wanted, rule, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_bucket_empties_and_refills() {
        let rule = Rule { rate: 2.0, burst: 10.0 };
        let start = Instant::now();
        let mut bucket = Bucket::new(rule, start);
        assert_eq!(bucket.take(7, rule, start), 7);
        assert_eq!(bucket.take(7, rule, start), 3);
        assert_eq!(bucket.take(1, rule, start), 0);
        assert_eq!(bucket.take(9, rule, start + Duration::from_secs(2)), 4);
        assert_eq!(bucket.take(99, rule, start + Duration::from_secs(900)), 10);
    }

    #[test]
    fn visitors_do_not_share_and_memory_stays_bounded() {
        let start = Instant::now();
        let mut limits = PerVisitor::new(Rule { rate: 1.0, burst: 5.0 });
        let address = |n: u32| IpAddr::from(n.to_be_bytes());
        assert_eq!(limits.take(address(1), 5, start), 5);
        assert_eq!(limits.take(address(1), 5, start), 0);
        assert_eq!(limits.take(address(2), 5, start), 5);
        for n in 0..PerVisitor::MOST as u32 * 2 {
            limits.take(address(n), 1, start);
        }
        assert!(limits.buckets.len() <= PerVisitor::MOST);
        let later = start + Duration::from_secs(60);
        assert_eq!(limits.take(address(u32::MAX), 1, later), 1);
        assert_eq!(limits.buckets.len(), 1);
    }
}
