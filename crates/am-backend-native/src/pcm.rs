//! Interleaved `f32` PCM queue between the decoder thread and the audio device.
//!
//! The producer is the decoder thread, which blocks when the queue is full; the
//! consumer is the device callback, which must never block. The callback therefore
//! uses `try_lock` and emits silence for a buffer if the lock is contended, which
//! is preferable to priority inversion inside the realtime thread.

use crate::cancel::CancelToken;
use crate::error::{NativeError, Result};
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};

/// Bounded sample queue with blocking producer and non-blocking consumer.
#[derive(Debug)]
pub struct PcmQueue {
    inner: Mutex<QueueState>,
    space: Condvar,
    capacity: usize,
}

#[derive(Debug)]
struct QueueState {
    samples: VecDeque<f32>,
    closed: bool,
}

impl PcmQueue {
    /// Create a queue holding at most `capacity` interleaved samples.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(QueueState {
                samples: VecDeque::with_capacity(capacity.min(1 << 16)),
                closed: false,
            }),
            space: Condvar::new(),
            capacity: capacity.max(1),
        }
    }

    /// Configured capacity in samples.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of samples waiting to be played.
    pub fn len(&self) -> usize {
        self.lock().samples.len()
    }

    /// Whether the queue currently holds no samples.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Append as many samples as fit, returning how many were accepted.
    pub fn push(&self, samples: &[f32]) -> usize {
        let mut state = self.lock();
        let free = self.capacity.saturating_sub(state.samples.len());
        let accepted = free.min(samples.len());
        state.samples.extend(&samples[..accepted]);
        accepted
    }

    /// Append `samples`, waiting for space and honouring `cancel`.
    pub fn push_blocking(&self, samples: &[f32], cancel: &CancelToken) -> Result<()> {
        let mut written = 0;
        while written < samples.len() {
            if cancel.is_cancelled() {
                return Err(NativeError::Aborted);
            }

            let accepted = self.push(&samples[written..]);
            written += accepted;

            if written < samples.len() {
                // Wait for the device to drain, waking regularly to observe cancellation.
                let state = self.lock();
                let _unused = self
                    .space
                    .wait_timeout(state, std::time::Duration::from_millis(20));
            }
        }
        Ok(())
    }

    /// Fill `out` from the queue, returning the number of samples written.
    pub fn pop(&self, out: &mut [f32]) -> usize {
        let mut state = self.lock();
        let taken = state.samples.len().min(out.len());
        for slot in out.iter_mut().take(taken) {
            *slot = state.samples.pop_front().unwrap_or(0.0);
        }
        if taken > 0 {
            drop(state);
            self.space.notify_all();
        }
        taken
    }

    /// Non-blocking variant for audio callbacks: `None` means the lock was contended.
    pub fn try_pop(&self, out: &mut [f32]) -> Option<usize> {
        let mut state = self.inner.try_lock().ok()?;
        let taken = state.samples.len().min(out.len());
        for slot in out.iter_mut().take(taken) {
            *slot = state.samples.pop_front().unwrap_or(0.0);
        }
        drop(state);
        if taken > 0 {
            self.space.notify_all();
        }
        Some(taken)
    }

    /// Drop all buffered samples.
    pub fn clear(&self) {
        let mut state = self.lock();
        state.samples.clear();
        drop(state);
        self.space.notify_all();
    }

    /// Mark the queue closed and wake blocked producers.
    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        drop(state);
        self.space.notify_all();
    }

    /// Whether [`PcmQueue::close`] has been called.
    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, QueueState> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn push_is_bounded_and_reports_accepted_samples() {
        let queue = PcmQueue::with_capacity(4);
        assert_eq!(queue.push(&[1.0, 2.0, 3.0]), 3);
        assert_eq!(queue.push(&[4.0, 5.0, 6.0]), 1);
        assert_eq!(queue.len(), 4);
    }

    #[test]
    fn pop_drains_in_order() {
        let queue = PcmQueue::with_capacity(8);
        queue.push(&[1.0, 2.0, 3.0]);

        let mut out = [0.0f32; 2];
        assert_eq!(queue.pop(&mut out), 2);
        assert_eq!(out, [1.0, 2.0]);

        let mut rest = [0.0f32; 2];
        assert_eq!(queue.pop(&mut rest), 1);
        assert_eq!(rest[0], 3.0);
        assert!(queue.is_empty());
    }

    #[test]
    fn push_blocking_waits_for_a_consumer() {
        let queue = Arc::new(PcmQueue::with_capacity(4));
        let token = CancelToken::new();

        let consumer = {
            let queue = queue.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(20));
                let mut out = [0.0f32; 4];
                queue.pop(&mut out)
            })
        };

        queue.push_blocking(&[1.0, 2.0, 3.0, 4.0, 5.0], &token).unwrap();
        assert_eq!(consumer.join().unwrap(), 4);
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn push_blocking_aborts_when_cancelled() {
        let queue = PcmQueue::with_capacity(2);
        let token = CancelToken::new();
        token.cancel();

        let err = queue
            .push_blocking(&[1.0, 2.0, 3.0], &token)
            .unwrap_err();
        assert!(matches!(err, NativeError::Aborted));
    }

    #[test]
    fn clear_and_close() {
        let queue = PcmQueue::with_capacity(4);
        queue.push(&[1.0, 2.0]);
        queue.clear();
        assert!(queue.is_empty());

        assert!(!queue.is_closed());
        queue.close();
        assert!(queue.is_closed());
    }
}
