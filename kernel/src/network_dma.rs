//! Physical allocator adapter for the driver's pinned split rings, RX and TX pages.
use kernel::{
    dma_buffer::BufferMemory,
    frame_grant::{BufferUse, Grant, Kind, Owner, QueuePin, QUEUE_PAGES},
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
struct Page(core::mem::MaybeUninit<[u8; 4096]>);

#[cfg(test)]
pub(super) struct DriverFrames {
    ledger: kernel::frame_grant::Ledger<8>,
    pages: [std::boxed::Box<Page>; QUEUE_PAGES + 1],
    live: [bool; QUEUE_PAGES + 1],
    pub cutoff: usize,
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
            pages: core::array::from_fn(|_| {
                std::boxed::Box::new(Page(core::mem::MaybeUninit::new([0; 4096])))
            }),
            live: [false; QUEUE_PAGES + 1],
            cutoff: usize::MAX,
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
        // SAFETY: TX-only fixtures use an initialized byte array in slot
        // zero. Queue tests never inspect typed storage using this helper.
        unsafe { self.pages[0].0.assume_init_ref() }
    }
}

#[cfg(test)]
// SAFETY: this host fixture owns separate aligned pages and refuses duplicate
// allocation. Its ledger creates fresh grants and atomic pin admission; denied
// pins publish nothing. No device runs, and release scrubs only the exact grant.
unsafe impl BufferMemory for DriverFrames {
    fn allocate_buffer(&mut self) -> Option<Grant> {
        if self.ledger.live() >= self.cutoff || self.deny_allocation {
            return None;
        }
        let index = self.live.iter().position(|&used| !used)?;
        self.pages[index].0.write([0; 4096]);
        let address = self.pages[index].0.as_mut_ptr() as u64;
        let grant = self
            .ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || Some(address))?;
        self.live[index] = true;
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
        self.ledger.release(grant, |address| {
            let index = self
                .pages
                .iter()
                .position(|page| page.0.as_ptr() as u64 == address)
                .unwrap();
            // SAFETY: ledger release validated the exact aligned page,
            // and the driver has retired all queue and device accesses.
            unsafe {
                kernel::physmem::scrub_raw_page(self.pages[index].0.as_mut_ptr().cast());
            }
            self.live[index] = false;
            self.allocated = self.live.contains(&true);
            self.frees += 1;
            true
        })
    }
}

impl DriverFrames {
    pub fn allocate_queues(&mut self) -> Option<QueuePin> {
        let peer = self.new_peer()?;
        let mut pages = [None; QUEUE_PAGES];
        for page in &mut pages {
            *page = self.allocate_buffer();
            if page.is_none() {
                break;
            }
        }
        if pages.iter().all(Option::is_some) {
            let grants = pages.map(Option::unwrap);
            #[cfg(test)]
            let pin = if self.deny_pin {
                None
            } else {
                self.ledger.pin_queues(grants, peer)
            };
            #[cfg(not(test))]
            let pin = crate::memory::pin_queues(grants, peer);
            if pin.is_some() {
                return pin;
            }
        }
        for page in pages.into_iter().rev().flatten() {
            // SAFETY: no pin or descriptor was published on this path.
            assert!(unsafe { self.free_buffer(page) });
        }
        None
    }

    /// # Safety
    /// Terminal reset observed, all descriptors cleared and CPU access ended.
    pub unsafe fn release_queues(&mut self, pin: QueuePin) {
        #[cfg(test)]
        let pages = self.ledger.retire_queues(&pin, pin.peer());
        #[cfg(not(test))]
        // SAFETY: caller has stopped hardware and retired every access.
        let pages = unsafe { crate::memory::retire_queues(&pin) };
        for page in pages.expect("queue retirement lost ownership") {
            // SAFETY: exact group retirement succeeded before any page scrub.
            assert!(unsafe { self.free_buffer(page) });
        }
    }
    #[cfg(test)]
    pub fn scrubbed(&self) -> bool {
        self.ledger.live() == 0
            && self.pages.iter().all(|page| {
                // SAFETY: no live page remains. Initial zeroing or release scrub
                // has initialized every byte, including former queue padding.
                unsafe { page.0.assume_init_ref() == &[0; 4096] }
            })
    }
}
