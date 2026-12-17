//! GPU frame time from timestamp queries, read back a few frames late so the CPU
//! never waits on the GPU.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Readback slots in flight.
const SLOTS: usize = 4;

struct Slot {
    readback: wgpu::Buffer,
    ready: Arc<AtomicBool>,
    pending: bool,
}

/// Measures the GPU time between [`GpuTimer::begin`] and [`GpuTimer::end`].
pub struct GpuTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    slots: Vec<Slot>,
    next: usize,
    period_ns: f64,
    /// Finished measurements, ms, oldest first. The caller drains it.
    pub samples: Vec<f64>,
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
            })
            .collect();
        Self {
            queries,
            resolve,
            slots,
            next: 0,
            period_ns: f64::from(queue.get_timestamp_period()),
            samples: Vec::new(),
        }
    }

    /// Marks the start of the frame's GPU work.
    pub fn begin(&self, encoder: &mut wgpu::CommandEncoder) {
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
                        self.samples
                            .push((t[1] - t[0]) as f64 * self.period_ns / 1e6);
                    }
                }
                slot.readback.unmap();
                slot.pending = false;
            }
        }
    }
}
