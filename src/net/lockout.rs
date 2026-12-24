//! The brute-force rule for the PIN: too many wrong ones from one address and
//! that address is refused for a while. Pure, with the clock passed in.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

pub const MAX_WRONG: u32 = 5;
pub const BLOCK_FOR: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Record {
    wrong: u32,
    blocked_until: Option<Instant>,
}

#[derive(Default)]
pub struct Lockout {
    records: HashMap<IpAddr, Record>,
}

impl Lockout {
    /// False while the address is blocked.
    pub fn allowed(&mut self, ip: IpAddr, now: Instant) -> bool {
        let Some(record) = self.records.get_mut(&ip) else { return true };
        match record.blocked_until {
            Some(until) if now < until => false,
            Some(_) => {
                self.records.remove(&ip);
                true
            }
            None => true,
        }
    }

    pub fn wrong_pin(&mut self, ip: IpAddr, now: Instant) {
        let record = self.records.entry(ip).or_default();
        record.wrong += 1;
        if record.wrong >= MAX_WRONG {
            record.blocked_until = Some(now + BLOCK_FOR);
        }
    }

    pub fn right_pin(&mut self, ip: IpAddr) {
        self.records.remove(&ip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([192, 168, 1, last])
    }

    #[test]
    fn the_fifth_wrong_pin_blocks_for_thirty_seconds() {
        let mut l = Lockout::default();
        let t0 = Instant::now();
        for _ in 0..MAX_WRONG - 1 {
            l.wrong_pin(ip(1), t0);
            assert!(l.allowed(ip(1), t0));
        }
        l.wrong_pin(ip(1), t0);
        assert!(!l.allowed(ip(1), t0 + Duration::from_secs(29)));
        assert!(l.allowed(ip(1), t0 + BLOCK_FOR));
    }

    #[test]
    fn another_address_is_not_affected() {
        let mut l = Lockout::default();
        let t0 = Instant::now();
        for _ in 0..MAX_WRONG {
            l.wrong_pin(ip(1), t0);
        }
        assert!(l.allowed(ip(2), t0));
    }

    #[test]
    fn a_right_pin_forgets_the_wrong_ones() {
        let mut l = Lockout::default();
        let t0 = Instant::now();
        for _ in 0..MAX_WRONG - 1 {
            l.wrong_pin(ip(1), t0);
        }
        l.right_pin(ip(1));
        l.wrong_pin(ip(1), t0);
        assert!(l.allowed(ip(1), t0));
    }

    #[test]
    fn a_block_that_ran_out_starts_the_count_over() {
        let mut l = Lockout::default();
        let t0 = Instant::now();
        for _ in 0..MAX_WRONG {
            l.wrong_pin(ip(1), t0);
        }
        let later = t0 + BLOCK_FOR;
        assert!(l.allowed(ip(1), later));
        l.wrong_pin(ip(1), later);
        assert!(l.allowed(ip(1), later));
    }
}
