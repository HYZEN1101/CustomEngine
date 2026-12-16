//! Bounded, replaceable priority queue for background previews.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub const QUEUE_LIMIT: usize = 200;
pub type Cancel = Arc<AtomicBool>;

struct Queued<K, V> {
    key: K,
    value: V,
    since: Instant,
}
struct State<K, V> {
    pending: VecDeque<Queued<K, V>>,
    active: BTreeMap<K, Cancel>,
    stopped: bool,
}
pub struct WorkQueue<K, V> {
    state: Mutex<State<K, V>>,
    ready: Condvar,
}
pub struct Claim<K, V> {
    pub key: K,
    pub value: V,
    pub cancel: Cancel,
    pub waited: Duration,
}

impl<K: Copy + Ord, V> Default for WorkQueue<K, V> {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                pending: VecDeque::new(),
                active: BTreeMap::new(),
                stopped: false,
            }),
            ready: Condvar::new(),
        }
    }
}
impl<K: Copy + Ord, V> WorkQueue<K, V> {
    /// The caller supplies desired missing work in descending priority order.
    /// Running or completed-but-not-consumed work stays deduplicated until ack.
    pub fn replace(&self, desired: Vec<(K, V)>) {
        let mut state = self.state.lock().unwrap();
        if state.stopped {
            return;
        }
        let mut old: BTreeMap<K, Instant> =
            state.pending.drain(..).map(|q| (q.key, q.since)).collect();
        let mut wanted = BTreeSet::new();
        for (key, value) in desired.into_iter().take(QUEUE_LIMIT) {
            if !wanted.insert(key) || state.active.contains_key(&key) {
                continue;
            }
            state.pending.push_back(Queued {
                key,
                value,
                since: old.remove(&key).unwrap_or_else(Instant::now),
            });
        }
        for (key, cancel) in &state.active {
            if !wanted.contains(key) {
                cancel.store(true, Ordering::Release);
            }
        }
        self.ready.notify_all();
    }
    /// A newly highlighted stage must not wait for an expensive neighboring
    /// prefetch. The worker stops cooperatively; queue order remains intact.
    pub fn prioritize(&self, key: K) {
        let state = self.state.lock().unwrap();
        if state.pending.iter().any(|q| q.key == key) {
            for (active, cancel) in &state.active {
                if *active != key {
                    cancel.store(true, Ordering::Release);
                }
            }
        }
    }

    pub fn claim(&self) -> Option<Claim<K, V>> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.stopped {
                return None;
            }
            if let Some(q) = state.pending.pop_front() {
                let cancel = Arc::new(AtomicBool::new(false));
                state.active.insert(q.key, Arc::clone(&cancel));
                return Some(Claim {
                    key: q.key,
                    value: q.value,
                    cancel,
                    waited: q.since.elapsed(),
                });
            }
            state = self.ready.wait(state).unwrap();
        }
    }
    pub fn ack(&self, key: K) {
        self.state.lock().unwrap().active.remove(&key);
    }
    pub fn counts(&self) -> (usize, usize) {
        let state = self.state.lock().unwrap();
        (state.pending.len(), state.active.len())
    }
    pub fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.stopped = true;
        state.pending.clear();
        for cancel in state.active.values() {
            cancel.store(true, Ordering::Release);
        }
        self.ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replaces_fifo_priority_and_cancels_obsolete_active_work() {
        let queue = WorkQueue::default();
        queue.replace(vec![(1, ()), (2, ()), (2, ()), (3, ())]);
        let first = queue.claim().unwrap();
        assert_eq!(first.key, 1);
        queue.replace(vec![(3, ()), (2, ())]);
        assert!(first.cancel.load(Ordering::Acquire));
        assert_eq!(queue.claim().unwrap().key, 3);
        assert_eq!(queue.claim().unwrap().key, 2);
        queue.ack(1);
        queue.replace(vec![(3, ()), (1, ())]);
        assert_eq!(queue.counts(), (1, 2));
        assert_eq!(queue.claim().unwrap().key, 1);
        queue.stop();
        assert!(queue.claim().is_none());
    }
    #[test]
    fn urgent_stage_cancels_obsolete_prefetch_and_claims_first() {
        let queue = WorkQueue::default();
        queue.replace(vec![(2, ()), (3, ())]);
        let old = queue.claim().unwrap();
        assert_eq!(old.key, 2);
        queue.replace(vec![(1, ()), (2, ()), (3, ())]);
        queue.prioritize(1);
        assert!(old.cancel.load(Ordering::Acquire));
        queue.ack(old.key);
        assert_eq!(queue.claim().unwrap().key, 1);
    }
    #[test]
    fn queue_bound_and_shutdown_wakes_waiters() {
        let queue = Arc::new(WorkQueue::default());
        queue.replace((0..1000).map(|i| (i, ())).collect());
        assert_eq!(queue.counts(), (QUEUE_LIMIT, 0));
        queue.replace(Vec::new());
        let worker = Arc::clone(&queue);
        let join = std::thread::spawn(move || worker.claim().is_none());
        queue.stop();
        assert!(join.join().unwrap());
    }
}
