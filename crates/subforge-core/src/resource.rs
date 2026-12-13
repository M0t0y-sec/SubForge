use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::types::TaskPriority;

/// Resource requirements declared by a DAG node before execution.
#[derive(Debug, Clone, Copy)]
pub struct ResourceRequirement {
    pub vram_mb: u64,
    pub cpu_slots: usize,
    pub api_slots: usize,
    pub priority: TaskPriority,
}

impl ResourceRequirement {
    pub fn asr_local(vram_mb: u64, priority: TaskPriority) -> Self {
        Self {
            vram_mb,
            cpu_slots: 1,
            api_slots: 0,
            priority,
        }
    }

    pub fn api_call(priority: TaskPriority) -> Self {
        Self {
            vram_mb: 0,
            cpu_slots: 0,
            api_slots: 1,
            priority,
        }
    }

    pub fn cpu_work(slots: usize, priority: TaskPriority) -> Self {
        Self {
            vram_mb: 0,
            cpu_slots: slots.max(1),
            api_slots: 0,
            priority,
        }
    }
}

/// Snapshot of live resource usage for telemetry and scheduling decisions.
#[derive(Debug, Clone)]
pub struct ResourceSnapshot {
    pub vram_budget_mb: u64,
    pub vram_allocated_mb: u64,
    pub cpu_total_slots: usize,
    pub cpu_in_use_slots: usize,
    pub api_max_concurrency: usize,
    pub api_in_use_slots: usize,
}

/// RAII lease returned by `ResourceManager::acquire`. Releases VRAM/CPU/API quotas on drop.
pub struct ResourceLease {
    vram_mb: u64,
    cpu_slots: usize,
    api_slots: usize,
    manager: Arc<ResourceManagerInner>,
    _vram_permit: Option<OwnedSemaphorePermit>,
    _cpu_permit: Option<OwnedSemaphorePermit>,
    _api_permit: Option<OwnedSemaphorePermit>,
}

impl Drop for ResourceLease {
    fn drop(&mut self) {
        if self.vram_mb > 0 {
            self.manager
                .vram_allocated_mb
                .fetch_sub(self.vram_mb, Ordering::SeqCst);
        }
        if self.cpu_slots > 0 {
            self.manager
                .cpu_in_use
                .fetch_sub(self.cpu_slots, Ordering::SeqCst);
        }
        if self.api_slots > 0 {
            self.manager
                .api_in_use
                .fetch_sub(self.api_slots, Ordering::SeqCst);
        }
    }
}

struct ResourceManagerInner {
    vram_budget_mb: u64,
    vram_allocated_mb: AtomicU64,
    vram_semaphore: Arc<Semaphore>,
    cpu_total_slots: usize,
    cpu_in_use: AtomicUsize,
    cpu_semaphore: Arc<Semaphore>,
    api_max_concurrency: usize,
    api_in_use: AtomicUsize,
    api_semaphore: Arc<Semaphore>,
}

/// Coordinates VRAM MB budget, CPU thread permits, and API concurrency slots
/// so concurrent jobs never overload GPU VRAM or API rate quotas.
#[derive(Clone)]
pub struct ResourceManager {
    inner: Arc<ResourceManagerInner>,
}

impl ResourceManager {
    pub fn new(vram_budget_mb: u64, cpu_slots: usize, api_max_concurrency: usize) -> Self {
        let vram_budget_mb = vram_budget_mb.max(512);
        let cpu_slots = cpu_slots.max(1);
        let api_max_concurrency = api_max_concurrency.max(1);
        // Scale VRAM permits in 64 MB blocks so semaphore counts stay compact.
        let vram_blocks = ((vram_budget_mb + 63) / 64).max(1) as usize;
        Self {
            inner: Arc::new(ResourceManagerInner {
                vram_budget_mb,
                vram_allocated_mb: AtomicU64::new(0),
                vram_semaphore: Arc::new(Semaphore::new(vram_blocks)),
                cpu_total_slots: cpu_slots,
                cpu_in_use: AtomicUsize::new(0),
                cpu_semaphore: Arc::new(Semaphore::new(cpu_slots)),
                api_max_concurrency,
                api_in_use: AtomicUsize::new(0),
                api_semaphore: Arc::new(Semaphore::new(api_max_concurrency)),
            }),
        }
    }

    /// Acquires all requested resource quotas atomically (ordered VRAM -> CPU -> API to prevent deadlock).
    pub async fn acquire(&self, req: ResourceRequirement) -> ResourceLease {
        let vram_mb = req.vram_mb.min(self.inner.vram_budget_mb);
        let vram_permit = if vram_mb > 0 {
            let blocks = ((vram_mb + 63) / 64).max(1) as u32;
            let max_blocks = ((self.inner.vram_budget_mb + 63) / 64).max(1) as u32;
            let permit = self
                .inner
                .vram_semaphore
                .clone()
                .acquire_many_owned(blocks.min(max_blocks))
                .await
                .expect("vram semaphore closed");
            self.inner
                .vram_allocated_mb
                .fetch_add(vram_mb, Ordering::SeqCst);
            Some(permit)
        } else {
            None
        };

        let cpu_slots = req.cpu_slots.min(self.inner.cpu_total_slots);
        let cpu_permit = if cpu_slots > 0 {
            let permit = self
                .inner
                .cpu_semaphore
                .clone()
                .acquire_many_owned(cpu_slots as u32)
                .await
                .expect("cpu semaphore closed");
            self.inner.cpu_in_use.fetch_add(cpu_slots, Ordering::SeqCst);
            Some(permit)
        } else {
            None
        };

        let api_slots = req.api_slots.min(self.inner.api_max_concurrency);
        let api_permit = if api_slots > 0 {
            let permit = self
                .inner
                .api_semaphore
                .clone()
                .acquire_many_owned(api_slots as u32)
                .await
                .expect("api semaphore closed");
            self.inner.api_in_use.fetch_add(api_slots, Ordering::SeqCst);
            Some(permit)
        } else {
            None
        };

        ResourceLease {
            vram_mb,
            cpu_slots,
            api_slots,
            manager: self.inner.clone(),
            _vram_permit: vram_permit,
            _cpu_permit: cpu_permit,
            _api_permit: api_permit,
        }
    }

    pub fn snapshot(&self) -> ResourceSnapshot {
        ResourceSnapshot {
            vram_budget_mb: self.inner.vram_budget_mb,
            vram_allocated_mb: self.inner.vram_allocated_mb.load(Ordering::Relaxed),
            cpu_total_slots: self.inner.cpu_total_slots,
            cpu_in_use_slots: self.inner.cpu_in_use.load(Ordering::Relaxed),
            api_max_concurrency: self.inner.api_max_concurrency,
            api_in_use_slots: self.inner.api_in_use.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn resource_lease_tracks_and_releases_quotas() {
        let rm = ResourceManager::new(4096, 4, 3);
        let lease = rm
            .acquire(ResourceRequirement {
                vram_mb: 1024,
                cpu_slots: 2,
                api_slots: 1,
                priority: TaskPriority::LiveWatch,
            })
            .await;

        let snap = rm.snapshot();
        assert_eq!(snap.vram_allocated_mb, 1024);
        assert_eq!(snap.cpu_in_use_slots, 2);
        assert_eq!(snap.api_in_use_slots, 1);

        drop(lease);

        let after = rm.snapshot();
        assert_eq!(after.vram_allocated_mb, 0);
        assert_eq!(after.cpu_in_use_slots, 0);
        assert_eq!(after.api_in_use_slots, 0);
    }
}
