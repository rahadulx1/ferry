use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Persisted view of one segment: bytes `[start, end)`, with `pos` the next byte to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentState {
    pub start: u64,
    pub pos: u64,
    pub end: u64,
}

/// Live segment shared between its worker and would-be stealers.
#[derive(Debug)]
pub struct Segment {
    pub start: u64,
    pub pos: AtomicU64,
    pub end: AtomicU64,
}

impl Segment {
    pub fn new(s: SegmentState) -> Arc<Self> {
        Arc::new(Self { start: s.start, pos: AtomicU64::new(s.pos), end: AtomicU64::new(s.end) })
    }
    pub fn remaining(&self) -> u64 {
        self.end.load(Ordering::SeqCst).saturating_sub(self.pos.load(Ordering::SeqCst))
    }
    pub fn snapshot(&self) -> SegmentState {
        SegmentState {
            start: self.start,
            pos: self.pos.load(Ordering::SeqCst),
            end: self.end.load(Ordering::SeqCst),
        }
    }
}

/// Split `size` bytes into `n` near-equal contiguous segments (fewer if size is tiny).
pub fn plan(size: u64, n: u32) -> Vec<SegmentState> {
    if size == 0 {
        return vec![];
    }
    let n = (n.clamp(1, 32) as u64).min(size);
    let base = size / n;
    let extra = size % n;
    let mut out = Vec::with_capacity(n as usize);
    let mut start = 0;
    for i in 0..n {
        let len = base + u64::from(i < extra);
        out.push(SegmentState { start, pos: start, end: start + len });
        start += len;
    }
    out
}

/// A persisted segment list is trustworthy only if every segment lies inside the
/// file and none overlap; anything else (corruption, duplicates) means start over.
pub fn valid(segs: &[SegmentState], size: u64) -> bool {
    let mut v = segs.to_vec();
    v.sort_by_key(|s| s.start);
    v.iter().all(|s| s.start <= s.pos && s.pos <= s.end && s.end <= size)
        && v.windows(2).all(|w| w[0].end <= w[1].start)
}

/// Dynamic segmentation: halve the segment with the most bytes left and return the
/// back half as a new segment. Returns `None` if nothing is worth splitting.
pub fn steal(active: &[Arc<Segment>], min_split: u64) -> Option<SegmentState> {
    let victim = active.iter().max_by_key(|s| s.remaining())?;
    let end = victim.end.load(Ordering::SeqCst);
    let pos = victim.pos.load(Ordering::SeqCst);
    let rem = end.saturating_sub(pos);
    if rem < min_split.max(2) {
        return None;
    }
    let mid = pos + rem / 2;
    victim.end.store(mid, Ordering::SeqCst);
    Some(SegmentState { start: mid, pos: mid, end })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_covers_size_exactly_without_gaps() {
        let p = plan(103, 8);
        assert_eq!(p.len(), 8);
        assert_eq!(p[0].start, 0);
        assert_eq!(p.last().unwrap().end, 103);
        for w in p.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
    }

    #[test]
    fn plan_clamps_connections_and_tiny_files() {
        assert_eq!(plan(1000, 100).len(), 32);
        assert_eq!(plan(3, 8).len(), 3);
        assert!(plan(0, 8).is_empty());
    }

    #[test]
    fn steal_halves_largest_remaining() {
        let a = Segment::new(SegmentState { start: 0, pos: 90, end: 100 });
        let b = Segment::new(SegmentState { start: 100, pos: 100, end: 200 });
        let new = steal(&[a.clone(), b.clone()], 4).unwrap();
        assert_eq!(new, SegmentState { start: 150, pos: 150, end: 200 });
        assert_eq!(b.end.load(Ordering::SeqCst), 150);
        assert_eq!(a.end.load(Ordering::SeqCst), 100);
    }

    #[test]
    fn valid_rejects_overlap_and_out_of_range() {
        let s = |a, p, b| SegmentState { start: a, pos: p, end: b };
        assert!(valid(&[s(0, 5, 10), s(10, 10, 20)], 20));
        assert!(!valid(&[s(0, 0, 10), s(5, 5, 20)], 20));
        assert!(!valid(&[s(0, 0, 21)], 20));
        assert!(!valid(&[s(0, 11, 10)], 20));
    }

    #[test]
    fn steal_refuses_tiny_remainder() {
        let a = Segment::new(SegmentState { start: 0, pos: 98, end: 100 });
        assert!(steal(&[a], 64).is_none());
    }
}
