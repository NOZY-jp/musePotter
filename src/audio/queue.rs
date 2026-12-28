//! Bounded queue shared between the audio callback and the worker thread.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

pub struct BoundedSampleQueue {
    inner: Mutex<Inner>,
    condvar: Condvar,
    capacity: usize,
    overflow_count: AtomicU64,
}

struct Inner {
    samples: VecDeque<f32>,
    closed: bool,
}

#[derive(Debug, PartialEq)]
pub enum PopResult {
    Samples(Vec<f32>),
    Timeout,
    Closed,
}

impl BoundedSampleQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(Inner {
                samples: VecDeque::new(),
                closed: false,
            }),
            condvar: Condvar::new(),
            capacity: capacity.max(1),
            overflow_count: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Pushes samples, dropping the oldest samples if the bounded buffer is
    /// full. Returns how many samples were dropped.
    pub fn push_iter<I: IntoIterator<Item = f32>>(&self, samples: I) -> usize {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if inner.closed {
            return 0;
        }
        let mut dropped = 0usize;
        for sample in samples {
            while inner.samples.len() >= self.capacity {
                inner.samples.pop_front();
                dropped += 1;
            }
            inner.samples.push_back(sample);
        }
        if dropped > 0 {
            self.overflow_count
                .fetch_add(dropped as u64, Ordering::Relaxed);
        }
        drop(inner);
        self.condvar.notify_all();
        dropped
    }

    pub fn pop(&self, max_samples: usize, timeout: Duration) -> PopResult {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if inner.samples.is_empty() && !inner.closed {
            let (guard, _) = self
                .condvar
                .wait_timeout(inner, timeout)
                .unwrap_or_else(|poison| poison.into_inner());
            inner = guard;
        }
        if inner.samples.is_empty() {
            if inner.closed {
                return PopResult::Closed;
            }
            return PopResult::Timeout;
        }
        let count = max_samples.max(1).min(inner.samples.len());
        let samples: Vec<f32> = inner.samples.drain(0..count).collect();
        PopResult::Samples(samples)
    }

    pub fn close(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner.closed = true;
        drop(inner);
        self.condvar.notify_all();
    }

    pub fn overflow_count(&self) -> u64 {
        self.overflow_count.load(Ordering::Relaxed)
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .samples
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_buffer_drops_oldest_and_counts_overflow() {
        let queue = BoundedSampleQueue::new(4);
        let dropped = queue.push_iter([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(dropped, 2);
        assert_eq!(queue.overflow_count(), 2);
        assert_eq!(queue.len(), 4);
        match queue.pop(10, Duration::from_millis(10)) {
            PopResult::Samples(samples) => assert_eq!(samples, vec![3.0, 4.0, 5.0, 6.0]),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn pop_respects_max_and_timeout() {
        let queue = BoundedSampleQueue::new(8);
        queue.push_iter([1.0, 2.0, 3.0]);
        match queue.pop(2, Duration::from_millis(10)) {
            PopResult::Samples(samples) => assert_eq!(samples, vec![1.0, 2.0]),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            queue.pop(10, Duration::from_millis(1)),
            PopResult::Samples(vec![3.0])
        );
        assert_eq!(queue.pop(10, Duration::from_millis(1)), PopResult::Timeout);
    }

    #[test]
    fn closed_queue_drains_then_reports_closed() {
        let queue = BoundedSampleQueue::new(4);
        queue.push_iter([0.5]);
        queue.close();
        assert_eq!(
            queue.pop(10, Duration::from_millis(1)),
            PopResult::Samples(vec![0.5])
        );
        assert_eq!(queue.pop(10, Duration::from_millis(1)), PopResult::Closed);
    }
}
