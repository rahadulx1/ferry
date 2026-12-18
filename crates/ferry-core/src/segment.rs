use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Persisted view of one segment: bytes `[start, end)`, with `pos` the next byte to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentState {
    pub start: u64,
    pub pos: u64,
    pub end: u64,
}

/// Live segment shared between its worker and would-be stealers.
///
/// `pos`/`end` move under one lock so a steal can never hand out bytes the owner has
/// already claimed. `flushed` trails `pos` by whatever the owner holds in its write
/// buffer; only flushed bytes are persisted as done.
#[derive(Debug)]
pub struct Segment {
    pub start: u64,
    range: Mutex<(u64, u64)>,
    flushed: AtomicU64,
}

impl Segment {
    pub fn new(s: SegmentState) -> Arc<Self> {
        Arc::new(Self { start: s.start, range: Mutex::new((s.pos, s.end)), flushed: AtomicU64::new(s.pos) })
    }
    fn get(&self) -> (u64, u64) {
        *self.range.lock().unwrap()
    }
    pub fn remaining(&self) -> u64 {
        let (p, e) = self.get();
        e.saturating_sub(p)
    }
    /// Claim up to `want` bytes at the receive position. Returns (offset, len) or None when done.
    pub fn claim(&self, want: u64) -> Option<(u64, u64)> {
        let mut r = self.range.lock().unwrap();
        if r.0 >= r.1 || want == 0 {
            return None;
        }
        let n = want.min(r.1 - r.0);
        let off = r.0;
        r.0 += n;
        Some((off, n))
    }
    /// Bytes up to `to` are on disk.
    pub fn mark_flushed(&self, to: u64) {
        self.flushed.fetch_max(to, Ordering::SeqCst);
    }
    /// Forget claimed-but-unwritten bytes (before a retry), returning the new receive position.
    pub fn rewind(&self) -> u64 {
        let f = self.flushed.load(Ordering::SeqCst);
        let mut r = self.range.lock().unwrap();
        r.0 = r.0.min(f.max(self.start));
        r.0
    }
    pub fn pos(&self) -> u64 {
        self.get().0
    }
    pub fn end(&self) -> u64 {
        self.get().1
    }
    /// Durable view, for resume state.
    pub fn snapshot(&self) -> SegmentState {
        let (p, e) = self.get();
        let f = self.flushed.load(Ordering::SeqCst).min(p);
        SegmentState { start: self.start, pos: f, end: e }
    }
    /// Live view (includes buffered bytes), for progress display.
    pub fn live(&self) -> SegmentState {
        let (p, e) = self.get();
        SegmentState { start: self.start, pos: p, end: e }
    }
    /// Give away the back half of the unclaimed bytes if at least `min_split` remain.
    fn split(&self, min_split: u64) -> Option<SegmentState> {
        let mut r = self.range.lock().unwrap();
        let rem = r.1.saturating_sub(r.0);
        if rem < min_split.max(2) {
            return None;
        }
        let mid = r.0 + rem / 2;
        let end = r.1;
        r.1 = mid;
        Some(SegmentState { start: mid, pos: mid, end })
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
    active.iter().max_by_key(|s| s.remaining())?.split(min_split)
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
        assert_eq!(b.end(), 150);
        assert_eq!(a.end(), 100);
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
    fn claims_never_cross_a_steal() {
        let s = Segment::new(SegmentState { start: 0, pos: 0, end: 100 });
        assert_eq!(s.claim(30), Some((0, 30)));
        let back = steal(&[s.clone()], 4).unwrap();
        assert_eq!(back, SegmentState { start: 65, pos: 65, end: 100 });
        assert_eq!(s.claim(1000), Some((30, 35)));
        assert_eq!(s.claim(1), None);
    }

    #[test]
    fn snapshot_reports_only_flushed_bytes_and_rewind_drops_the_rest() {
        let s = Segment::new(SegmentState { start: 10, pos: 10, end: 100 });
        s.claim(50);
        s.mark_flushed(40);
        assert_eq!(s.snapshot(), SegmentState { start: 10, pos: 40, end: 100 });
        assert_eq!(s.live().pos, 60);
        assert_eq!(s.rewind(), 40);
        assert_eq!(s.claim(5), Some((40, 5)));
    }

    #[test]
    fn steal_refuses_tiny_remainder() {
        let a = Segment::new(SegmentState { start: 0, pos: 98, end: 100 });
        assert!(steal(&[a], 64).is_none());
    }
}
