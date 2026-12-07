//! The uplink frame pool: a fixed number of frame buffers handed out and
//! given back, so the uplink never allocates and the 18th frame has nowhere
//! to go (`NoBufferAvailable`).

use crate::config::UPLINK_FRAME_BUFFERS;
use grc_ccsds::MAX_TC_FRAME_LEN;

/// A buffer taken from the pool.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Handle(usize);

/// `UPLINK_FRAME_BUFFERS` buffers of `MAX_TC_FRAME_LEN` bytes.
#[derive(Debug)]
pub struct FramePool {
    frames: [[u8; MAX_TC_FRAME_LEN]; UPLINK_FRAME_BUFFERS],
    lengths: [usize; UPLINK_FRAME_BUFFERS],
    in_use: [bool; UPLINK_FRAME_BUFFERS],
}

impl Default for FramePool {
    fn default() -> Self {
        Self::new()
    }
}

impl FramePool {
    /// A pool with every buffer free.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            frames: [[0; MAX_TC_FRAME_LEN]; UPLINK_FRAME_BUFFERS],
            lengths: [0; UPLINK_FRAME_BUFFERS],
            in_use: [false; UPLINK_FRAME_BUFFERS],
        }
    }

    /// Copies `frame` into a free buffer. `None` when every buffer is in use
    /// or the frame is longer than a buffer.
    pub fn store(&mut self, frame: &[u8]) -> Option<Handle> {
        let index = self.in_use.iter().position(|used| !used)?;
        let slot = self.frames.get_mut(index)?.get_mut(..frame.len())?;
        slot.copy_from_slice(frame);
        *self.lengths.get_mut(index)? = frame.len();
        *self.in_use.get_mut(index)? = true;
        Some(Handle(index))
    }

    /// The frame in a buffer, or an empty slice for a buffer that is not in use.
    #[must_use]
    pub fn get(&self, handle: Handle) -> &[u8] {
        let len = self.lengths.get(handle.0).copied().unwrap_or(0);
        if self.in_use.get(handle.0).copied().unwrap_or(false) {
            self.frames
                .get(handle.0)
                .and_then(|frame| frame.get(..len))
                .unwrap_or(&[])
        } else {
            &[]
        }
    }

    /// Gives a buffer back. Releasing one that is free changes nothing.
    pub fn release(&mut self, handle: Handle) {
        if let Some(used) = self.in_use.get_mut(handle.0) {
            *used = false;
        }
    }

    /// How many buffers are in use.
    #[must_use]
    pub fn in_use(&self) -> usize {
        self.in_use.iter().filter(|used| **used).count()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)] // tests may panic
mod tests {
    use super::*;

    #[test]
    fn it_holds_seventeen_frames_and_refuses_the_eighteenth() {
        let mut pool = FramePool::new();
        for n in 0..17_u8 {
            assert!(pool.store(&[n; 10]).is_some(), "frame {n}");
        }
        assert!(pool.store(&[0; 10]).is_none());
    }

    #[test]
    fn it_counts_the_buffers_in_use() {
        let mut pool = FramePool::new();
        assert_eq!(pool.in_use(), 0);
        pool.store(&[1]).unwrap();
        pool.store(&[2]).unwrap();
        assert_eq!(pool.in_use(), 2);
    }

    #[test]
    fn a_released_buffer_can_be_used_again() {
        let mut pool = FramePool::new();
        let handles: Vec<_> = (0..17_u8).map(|n| pool.store(&[n]).unwrap()).collect();
        pool.release(handles[3]);
        assert!(pool.store(&[99]).is_some());
        assert!(pool.store(&[99]).is_none());
    }

    #[test]
    fn a_stored_frame_reads_back() {
        let mut pool = FramePool::new();
        let handle = pool.store(&[1, 2, 3]).unwrap();
        assert_eq!(pool.get(handle), &[1, 2, 3]);
    }

    #[test]
    fn a_frame_longer_than_a_buffer_is_refused() {
        assert!(FramePool::new().store(&[0; 249]).is_none());
        assert!(FramePool::new().store(&[0; 248]).is_some());
    }

    #[test]
    fn releasing_twice_is_harmless() {
        let mut pool = FramePool::new();
        let handle = pool.store(&[1]).unwrap();
        pool.release(handle);
        pool.release(handle);
        assert_eq!(pool.in_use(), 0);
        assert_eq!(pool.get(handle), &[] as &[u8]);
    }
}
