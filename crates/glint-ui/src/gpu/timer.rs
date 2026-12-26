//! GPU frame time from timestamp queries, read back a few frames late so the CPU
//! never waits on the GPU.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Readback slots in flight.
const SLOTS: usize = 4;
/// The most measurements kept for a caller that takes none: the newest.
const KEPT: usize = 1024;

struct Slot {
    readback: wgpu::Buffer,
    ready: Arc<AtomicBool>,
    pending: bool,
    /// The frame it holds.
    frame: u64,
}

/// What a frame took the GPU, from its first pass to its last: what it waited for
/// before that is not in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    /// Which of the timed frames, counted from 1.
    pub frame: u64,
    /// Milliseconds.
    pub ms: f64,
}

/// Measures the GPU time between [`GpuTimer::begin`] and [`GpuTimer::end`].
pub struct GpuTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    slots: Vec<Slot>,
    next: usize,
    period_ns: f64,
    /// Frames timed so far.
    frame: u64,
    /// Finished measurements, oldest first.
    samples: VecDeque<Timing>,
}

impl GpuTimer {
    /// Needs `Features::TIMESTAMP_QUERY`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("frame time"),
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("timestamps"),
            size: 16,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let slots = (0..SLOTS)
            .map(|_| Slot {
                readback: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("timestamps readback"),
                    size: 16,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                ready: Arc::new(AtomicBool::new(false)),
                pending: false,
                frame: 0,
            })
            .collect();
        Self {
            queries,
            resolve,
            slots,
            next: 0,
            period_ns: f64::from(queue.get_timestamp_period()),
            frame: 0,
            samples: VecDeque::new(),
        }
    }

    /// The frame timed last.
    pub fn last(&self) -> u64 {
        self.frame
    }

    /// Takes the finished measurements, oldest first.
    pub fn take(&mut self) -> impl Iterator<Item = Timing> + '_ {
        self.samples.drain(..)
    }

    /// Marks the start of the frame's GPU work.
    pub fn begin(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.frame += 1;
        encoder.write_timestamp(&self.queries, 0);
    }

    /// Marks the end and queues a readback if a slot is free.
    pub fn end(&mut self, encoder: &mut wgpu::CommandEncoder) {
        encoder.write_timestamp(&self.queries, 1);
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolve, 0);
        let slot = &mut self.slots[self.next];
        if !slot.pending {
            encoder.copy_buffer_to_buffer(&self.resolve, 0, &slot.readback, 0, 16);
        }
    }

    /// Starts mapping this frame's slot and collects any finished ones.
    pub fn after_submit(&mut self, device: &wgpu::Device) {
        let slot = &mut self.slots[self.next];
        if !slot.pending {
            slot.pending = true;
            slot.frame = self.frame;
            let ready = slot.ready.clone();
            slot.readback
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    ready.store(result.is_ok(), Ordering::Release);
                });
        }
        self.next = (self.next + 1) % SLOTS;
        let _ = device.poll(wgpu::PollType::Poll);
        for slot in &mut self.slots {
            if slot.pending && slot.ready.swap(false, Ordering::Acquire) {
                if let Ok(view) = slot.readback.slice(..).get_mapped_range() {
                    let t: &[u64] = bytemuck::cast_slice(&view);
                    if t[1] > t[0] {
                        let ms = (t[1] - t[0]) as f64 * self.period_ns / 1e6;
                        let frame = slot.frame;
                        keep(&mut self.samples, Timing { frame, ms });
                    }
                }
                slot.readback.unmap();
                slot.pending = false;
            }
        }
    }
}

/// Adds `timing` to those not taken yet, the oldest going once there are too many.
fn keep(samples: &mut VecDeque<Timing>, timing: Timing) {
    if samples.len() == KEPT {
        samples.pop_front();
    }
    samples.push_back(timing);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app drew frames for hours and took none: the list only ever grew.
    #[test]
    fn timings_nobody_takes_do_not_pile_up() {
        let mut samples = VecDeque::new();
        for frame in 1..=10_000 {
            keep(&mut samples, Timing { frame, ms: 0.25 });
        }
        assert_eq!(samples.len(), KEPT);
        assert_eq!(samples.back().map(|t| t.frame), Some(10_000));
    }
}
