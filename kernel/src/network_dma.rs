//! Physical allocator adapter for the driver's one dynamically pinned TX page.
use kernel::{
    dma_buffer::BufferMemory,
    frame_grant::{BufferUse, Grant, Kind, Owner},
};

#[cfg(not(test))]
pub(super) struct DriverFrames;

#[cfg(not(test))]
impl DriverFrames {
    pub fn new() -> Self {
        Self
    }
    pub fn new_peer(&mut self) -> Option<Owner> {
        crate::memory::new_owner()
    }
}

#[cfg(not(test))]
// SAFETY: memory allocates a fresh exclusive zeroed Buffer grant; pin failure
// publishes no device authority. Exact ledger checks protect retirement/release,
// and callers separately establish that all CPU/device accesses have retired.
unsafe impl BufferMemory for DriverFrames {
    fn allocate_buffer(&mut self) -> Option<Grant> {
        crate::memory::alloc_frame(Owner::KERNEL, Kind::Buffer)
    }
    fn pin_buffer(&mut self, grant: Grant, peer: Owner) -> Option<BufferUse> {
        crate::memory::pin_device_buffer(grant, peer)
    }
    unsafe fn retire_pin(&mut self, token: BufferUse, peer: Owner) -> bool {
        // SAFETY: the driver observed terminal reset before invoking this adapter.
        unsafe { crate::memory::retire_buffer_use(token, peer) }
    }
    unsafe fn free_buffer(&mut self, grant: Grant) -> bool {
        // SAFETY: unpublished construction rollback or reset-retired TX page;
        // no raw byte reference escapes the driver's synchronous operations.
        unsafe { crate::memory::free_frame(grant) }
    }
}

// Host tests run the same buffer wrapper/ledger against an aligned page. The
// common-config fixture controls reset observation; it does not emulate DMA.
#[cfg(test)]
#[repr(align(4096))]
struct Page([u8; 4096]);

#[cfg(test)]
pub(super) struct DriverFrames {
    ledger: kernel::frame_grant::Ledger<8>,
    page: std::boxed::Box<Page>,
    pub allocated: bool,
    pub frees: usize,
    pub deny_pin: bool,
    pub deny_allocation: bool,
}

#[cfg(test)]
impl DriverFrames {
    pub fn new() -> Self {
        Self {
            ledger: kernel::frame_grant::Ledger::new(),
            page: std::boxed::Box::new(Page([0; 4096])),
            allocated: false,
            frees: 0,
            deny_pin: false,
            deny_allocation: false,
        }
    }
    pub fn new_peer(&mut self) -> Option<Owner> {
        self.ledger.new_owner()
    }
    pub fn bytes(&self) -> &[u8; 4096] {
        &self.page.0
    }
}

#[cfg(test)]
// SAFETY: this host fixture owns one live aligned page and refuses a second
// allocation. Its ledger creates fresh grants and atomic pin admission; denied
// pins publish nothing. No device runs, and release scrubs only the exact grant.
unsafe impl BufferMemory for DriverFrames {
    fn allocate_buffer(&mut self) -> Option<Grant> {
        if self.allocated || self.deny_allocation {
            return None;
        }
        let address = self.page.0.as_mut_ptr() as u64;
        let grant = self
            .ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || Some(address))?;
        self.page.0.fill(0);
        self.allocated = true;
        Some(grant)
    }
    fn pin_buffer(&mut self, grant: Grant, peer: Owner) -> Option<BufferUse> {
        if self.deny_pin {
            return None;
        }
        self.ledger.pin_device_buffer(grant, peer)
    }
    unsafe fn retire_pin(&mut self, token: BufferUse, peer: Owner) -> bool {
        self.ledger.retire_buffer_use(token, peer)
    }
    unsafe fn free_buffer(&mut self, grant: Grant) -> bool {
        self.ledger.release(grant, |_| {
            self.page.0.fill(0);
            self.allocated = false;
            self.frees += 1;
            true
        })
    }
}
