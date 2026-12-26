//! Bounded authority ledger for managed physical frames. Addresses are never
//! release authority: a grant identifies its owner, allocation and ledger slot.
use crate::physmem::PAGE_SIZE;

pub const GRANT_CAPACITY: usize = 8192;
/// Global bound on outstanding CPU leases and device pins, independent of RAM.
pub const BUFFER_USE_CAPACITY: usize = 4;
/// Global bound on imported read-only, non-executable user mappings.
pub const SHARED_MAPPING_CAPACITY: usize = 4;
/// Tables and leaves both consume the owner's budget. General heap growth must
/// explicitly revise this versioned resource contract, not bypass admission.
pub const USER_FRAME_LIMIT: usize = 64;
pub const KERNEL_FRAME_RESERVE: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Owner(u64);
impl Owner {
    pub const KERNEL: Self = Self(0);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Table,
    User,
    /// Unmapped kernel buffer. Only this kind admits explicit CPU/device use.
    Buffer,
}

/// Copies retain the same authority, not a second allocation. Every operation
/// revalidates the identity; old copies cannot authorize reuse of a slot/frame.
/// Safe callers cannot construct authority from a physical address:
///
/// ```compile_fail
/// use kernel::frame_grant::Grant;
/// let forged = Grant { address: 0x1000 };
/// ```
///
/// Nor can an address stand in for a grant at the release boundary:
///
/// ```compile_fail
/// use kernel::frame_grant::Ledger;
/// let mut ledger = Ledger::<1>::new();
/// ledger.release(0x1000, |_| true);
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Grant {
    address: u64,
    generation: u64,
    owner: Owner,
    slot: usize,
    kind: Kind,
}
impl Grant {
    pub const fn address(self) -> u64 {
        self.address
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BufferUseKind {
    Shared,
    Device,
}

/// Sealed, independently generated use identity. Copying does not create another
/// lease. Retirement requires this exact token and its designated peer identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BufferUse {
    grant: Grant,
    peer: Owner,
    generation: u64,
    kind: BufferUseKind,
}
impl BufferUse {
    pub const fn address(self) -> u64 {
        self.grant.address
    }

    pub(crate) const fn allocation(self) -> Grant {
        self.grant
    }

    pub(crate) const fn peer(self) -> Owner {
        self.peer
    }
}

/// Two split queues and four RX pages share one reset lifetime. The token
/// never exposes its leader pin or grants while the group is bound.
pub const QUEUE_PAGES: usize = 6;
#[derive(Debug)]
pub struct QueuePin {
    leader: BufferUse,
    pages: [Grant; QUEUE_PAGES],
}
impl QueuePin {
    pub fn address(&self, index: usize) -> u64 {
        self.pages[index].address()
    }
    pub fn peer(&self) -> Owner {
        self.leader.peer
    }
}

/// Exact imported mapping authority; copying does not create another mapping.
/// Hardware admission must restrict both aliases to read-only, non-executable.
/// A location is not authority to retire a later import at the same VA:
///
/// ```compile_fail
/// use kernel::frame_grant::Ledger;
/// let mut ledger = Ledger::<1>::new();
/// ledger.cancel_shared_mapping(0x8000);
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SharedMapping {
    grant: Grant,
    borrower_root: Grant,
    virtual_address: u64,
    generation: u64,
}
impl SharedMapping {
    pub const fn borrower_root(self) -> Grant {
        self.borrower_root
    }
    pub const fn owner(self) -> Owner {
        self.borrower_root.owner
    }
    pub const fn virtual_address(self) -> u64 {
        self.virtual_address
    }
    pub const fn address(self) -> u64 {
        self.grant.address
    }
    pub const fn allocation(self) -> Grant {
        self.grant
    }
}

#[derive(Clone, Copy)]
struct Record {
    address: u64,
    generation: u64,
    owner: Owner,
    // An aligned mapping leaves two bits for kind, keeping each record 32 bytes.
    binding: u64,
}
impl Record {
    const EMPTY: Self = Self {
        address: 0,
        generation: 0,
        owner: Owner::KERNEL,
        binding: 0,
    };
    fn kind(self) -> Kind {
        match self.binding & 3 {
            0 => Kind::Table,
            1 => Kind::User,
            2 => Kind::Buffer,
            _ => unreachable!("invalid record kind"),
        }
    }
    fn mapped_at(self) -> u64 {
        self.binding & !3
    }
    fn grant(self, slot: usize) -> Grant {
        Grant {
            address: self.address,
            generation: self.generation,
            owner: self.owner,
            slot,
            kind: self.kind(),
        }
    }
}

fn queue_binding(leader: BufferUse, index: usize) -> u64 {
    ((leader.grant.slot as u64 + 1) << 8) | ((index as u64 + 1) << 2)
}

pub struct Ledger<const N: usize> {
    records: [Record; N],
    buffer_uses: [Option<BufferUse>; BUFFER_USE_CAPACITY],
    shared_mappings: [Option<SharedMapping>; SHARED_MAPPING_CAPACITY],
    next_generation: u64,
    next_owner: u64,
    live: usize,
    pub denied: u64,
    pub exhausted: u64,
    pub quota_denials: u64,
}
impl<const N: usize> Default for Ledger<N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize> Ledger<N> {
    pub const fn new() -> Self {
        Self {
            records: [Record::EMPTY; N],
            buffer_uses: [None; BUFFER_USE_CAPACITY],
            shared_mappings: [None; SHARED_MAPPING_CAPACITY],
            next_generation: 1,
            next_owner: 1,
            live: 0,
            denied: 0,
            exhausted: 0,
            quota_denials: 0,
        }
    }

    /// Owner identities never wrap or recycle, including after a failed build.
    pub fn new_owner(&mut self) -> Option<Owner> {
        let next = self.next_owner.checked_add(1)?;
        let owner = Owner(self.next_owner);
        self.next_owner = next;
        Some(owner)
    }

    /// Capacity/generation admission happens before the physical allocator runs.
    pub fn allocate(
        &mut self,
        owner: Owner,
        kind: Kind,
        allocate: impl FnOnce() -> Option<u64>,
    ) -> Option<Grant> {
        if kind == Kind::Buffer && owner != Owner::KERNEL {
            self.denied = self.denied.saturating_add(1);
            return None;
        }
        if owner != Owner::KERNEL
            && (self.owner_charges(owner) >= USER_FRAME_LIMIT
                || self.live >= N - KERNEL_FRAME_RESERVE.min(N / 4))
        {
            self.quota_denials = self.quota_denials.saturating_add(1);
            return None;
        }
        let slot = self.records.iter().position(|record| record.address == 0);
        let next = self.next_generation.checked_add(1);
        let (Some(slot), Some(next)) = (slot, next) else {
            self.exhausted = self.exhausted.saturating_add(1);
            return None;
        };
        let address = allocate()?;
        // The adapter must supply an exclusive aligned live bitmap frame.
        assert!(address != 0 && address.is_multiple_of(PAGE_SIZE));
        assert!(!self.records.iter().any(|record| record.address == address));
        let record = Record {
            address,
            generation: self.next_generation,
            owner,
            binding: match kind {
                Kind::Table => 0,
                Kind::User => 1,
                Kind::Buffer => 2,
            },
        };
        self.records[slot] = record;
        self.next_generation = next;
        self.live += 1;
        Some(record.grant(slot))
    }

    pub fn is_live(&self, grant: Grant) -> bool {
        self.records
            .get(grant.slot)
            .is_some_and(|record| record.address != 0 && record.grant(grant.slot) == grant)
    }

    /// Only an owning address-space identity may recover authority while walking
    /// its private page tables. A stale root grant must be rejected before walks.
    /// Buffer authority cannot be recovered from an address.
    pub fn find(&self, owner: Owner, address: u64, kind: Kind) -> Option<Grant> {
        self.records
            .iter()
            .enumerate()
            .find(|(_, record)| {
                kind != Kind::Buffer
                    && record.address == address
                    && address != 0
                    && record.owner == owner
                    && record.kind() == kind
            })
            .map(|(slot, record)| record.grant(slot))
    }

    /// Publishing the first user PTE pins its frame. Sharing/aliasing is denied.
    pub fn bind(&mut self, grant: Grant, owner: Owner, virtual_address: u64) -> bool {
        if !self.is_live(grant)
            || grant.owner != owner
            || grant.kind != Kind::User
            || virtual_address == 0
            || !virtual_address.is_multiple_of(PAGE_SIZE)
            || self.records[grant.slot].mapped_at() != 0
        {
            self.denied = self.denied.saturating_add(1);
            return false;
        }
        self.records[grant.slot].binding |= virtual_address;
        true
    }

    pub fn can_bind(&self, grant: Grant, owner: Owner) -> bool {
        self.is_live(grant)
            && grant.owner == owner
            && grant.kind == Kind::User
            && self.records[grant.slot].mapped_at() == 0
    }

    pub fn mapping_matches(&self, owner: Owner, address: u64, virtual_address: u64) -> bool {
        self.find(owner, address, Kind::User).is_some_and(|grant| {
            virtual_address != 0 && self.records[grant.slot].mapped_at() == virtual_address
        })
    }

    /// Hardware adapter must first unlink the PTE and retire its translation.
    /// Exact owner + address + virtual binding are required; no bare unpin exists.
    pub fn retire(&mut self, owner: Owner, address: u64, virtual_address: u64) -> Option<Grant> {
        let grant = self.find(owner, address, Kind::User)?;
        if virtual_address == 0
            || self.records[grant.slot].mapped_at() != virtual_address
            || self
                .shared_mappings
                .iter()
                .flatten()
                .any(|token| token.grant == grant)
        {
            return None;
        }
        self.records[grant.slot].binding &= 3;
        Some(grant)
    }

    /// Reserve an imported mapping before PTE publication. The adapter validates
    /// inactive roots and read-only NX permissions; exact cancellation rolls back
    /// failed publication. Both backing allocation and borrower root stay pinned.
    pub fn begin_shared_mapping(
        &mut self,
        grant: Grant,
        borrower_root: Grant,
        virtual_address: u64,
    ) -> Option<SharedMapping> {
        if !self.is_live(grant)
            || grant.kind != Kind::User
            || grant.owner == Owner::KERNEL
            || self.records[grant.slot].mapped_at() == 0
            || !self.is_live(borrower_root)
            || borrower_root.kind != Kind::Table
            || borrower_root.owner == Owner::KERNEL
            || borrower_root.owner == grant.owner
            || virtual_address == 0
            || !virtual_address.is_multiple_of(PAGE_SIZE)
            || self.shared_mappings.iter().flatten().any(|token| {
                token.owner() == borrower_root.owner && token.virtual_address == virtual_address
            })
        {
            self.denied = self.denied.saturating_add(1);
            return None;
        }
        if self.owner_charges(borrower_root.owner) >= USER_FRAME_LIMIT {
            self.quota_denials = self.quota_denials.saturating_add(1);
            return None;
        }
        let slot = self.shared_mappings.iter().position(Option::is_none);
        let next = self.next_generation.checked_add(1);
        let (Some(slot), Some(next)) = (slot, next) else {
            self.exhausted = self.exhausted.saturating_add(1);
            return None;
        };
        let token = SharedMapping {
            grant,
            borrower_root,
            virtual_address,
            generation: self.next_generation,
        };
        self.shared_mappings[slot] = Some(token);
        self.next_generation = next;
        Some(token)
    }

    pub fn shared_mapping_at(
        &self,
        borrower: Owner,
        physical: u64,
        address: u64,
    ) -> Option<SharedMapping> {
        self.shared_mappings
            .iter()
            .flatten()
            .copied()
            .find(|token| {
                token.owner() == borrower
                    && token.address() == physical
                    && token.virtual_address == address
                    && self.is_live(token.grant)
                    && self.is_live(token.borrower_root)
            })
    }

    pub fn shared_mapping_matches(&self, borrower: Owner, physical: u64, address: u64) -> bool {
        self.shared_mapping_at(borrower, physical, address)
            .is_some()
    }

    pub fn shared_mappings_from(
        &self,
        owner: Owner,
    ) -> [Option<SharedMapping>; SHARED_MAPPING_CAPACITY] {
        self.shared_mappings
            .map(|entry| entry.filter(|token| token.grant.owner == owner))
    }

    /// Cancel only this exact reservation, after rollback or hardware retirement.
    pub fn cancel_shared_mapping(&mut self, token: SharedMapping) -> bool {
        let Some(slot) = self
            .shared_mappings
            .iter()
            .position(|entry| *entry == Some(token))
        else {
            self.denied = self.denied.saturating_add(1);
            return false;
        };
        self.shared_mappings[slot] = None;
        true
    }

    /// CPU leases permit explicit sharing among cooperating kernel components;
    /// they create no page-table alias or Rust reference. Each peer gets one lease.
    pub fn share_buffer(&mut self, grant: Grant, borrower: Owner) -> Option<BufferUse> {
        self.begin_buffer_use(grant, borrower, BufferUseKind::Shared)
    }

    /// A device pin is exclusive of all other leases/pins for this buffer.
    pub fn pin_device_buffer(&mut self, grant: Grant, device: Owner) -> Option<BufferUse> {
        self.begin_buffer_use(grant, device, BufferUseKind::Device)
    }

    /// Bind a fixed set to one device-use slot. Secondary records encode
    /// the leader slot and position in the otherwise unused buffer binding.
    /// One queue set per peer, in addition to its ordinary TX use.
    pub fn pin_queues(&mut self, pages: [Grant; QUEUE_PAGES], peer: Owner) -> Option<QueuePin> {
        for (i, &page) in pages.iter().enumerate() {
            if !self.is_live(page)
                || page.kind != Kind::Buffer
                || pages[..i].contains(&page)
                || self.records[page.slot].mapped_at() != 0
                || self.buffer_uses.iter().flatten().any(|u| {
                    u.grant == page
                        || (u.peer == peer && self.records[u.grant.slot].mapped_at() != 0)
                })
            {
                self.denied = self.denied.saturating_add(1);
                return None;
            }
        }
        if self.owner_charges(peer) > USER_FRAME_LIMIT - QUEUE_PAGES {
            self.quota_denials = self.quota_denials.saturating_add(1);
            return None;
        }
        let leader = self.pin_device_buffer(pages[0], peer)?;
        for (i, page) in pages.iter().enumerate() {
            self.records[page.slot].binding |= queue_binding(leader, i);
        }
        Some(QueuePin { leader, pages })
    }

    /// Caller must first retire all device and CPU accesses to every page.
    pub fn retire_queues(&mut self, pin: &QueuePin, peer: Owner) -> Option<[Grant; QUEUE_PAGES]> {
        if !self.buffer_use_is_live(pin.leader, peer)
            || pin.pages[0] != pin.leader.grant
            || pin.pages.iter().enumerate().any(|(i, &page)| {
                !self.is_live(page)
                    || page.kind != Kind::Buffer
                    || self.records[page.slot].mapped_at() != queue_binding(pin.leader, i)
            })
        {
            self.denied = self.denied.saturating_add(1);
            return None;
        }
        for page in pin.pages {
            self.records[page.slot].binding &= 3;
        }
        assert!(self.retire_buffer_use(pin.leader, peer));
        Some(pin.pages)
    }

    fn begin_buffer_use(
        &mut self,
        grant: Grant,
        peer: Owner,
        kind: BufferUseKind,
    ) -> Option<BufferUse> {
        if !self.is_live(grant)
            || grant.owner != Owner::KERNEL
            || grant.kind != Kind::Buffer
            || self.records[grant.slot].mapped_at() != 0
            || peer == grant.owner
            || self.buffer_uses.iter().flatten().any(|existing| {
                existing.grant == grant
                    && (kind == BufferUseKind::Device
                        || existing.kind == BufferUseKind::Device
                        || existing.peer == peer)
            })
        {
            self.denied = self.denied.saturating_add(1);
            return None;
        }
        if self.owner_charges(peer) >= USER_FRAME_LIMIT {
            self.quota_denials = self.quota_denials.saturating_add(1);
            return None;
        }
        let slot = self.buffer_uses.iter().position(Option::is_none);
        // Allocation and use identities consume the same never-wrapping clock.
        let next = self.next_generation.checked_add(1);
        let (Some(slot), Some(next)) = (slot, next) else {
            self.exhausted = self.exhausted.saturating_add(1);
            return None;
        };
        let token = BufferUse {
            grant,
            peer,
            generation: self.next_generation,
            kind,
        };
        self.buffer_uses[slot] = Some(token);
        self.next_generation = next;
        Some(token)
    }

    pub fn buffer_use_is_live(&self, token: BufferUse, peer: Owner) -> bool {
        token.peer == peer && self.is_live(token.grant) && self.buffer_uses.contains(&Some(token))
    }

    /// The adapter must retire every reference/device access for this exact use
    /// before calling. No address-based retirement or implicit timeout release.
    pub fn retire_buffer_use(&mut self, token: BufferUse, peer: Owner) -> bool {
        if !self.buffer_use_is_live(token, peer) || self.records[token.grant.slot].mapped_at() != 0
        {
            self.denied = self.denied.saturating_add(1);
            return false;
        }
        let slot = self
            .buffer_uses
            .iter()
            .position(|entry| *entry == Some(token))
            .unwrap();
        self.buffer_uses[slot] = None;
        true
    }

    /// Denial never reaches memory preparation. Failed preparation retains all
    /// authority. Pinned grants cannot be scrubbed or returned to the bitmap.
    pub fn release(&mut self, grant: Grant, prepare_and_free: impl FnOnce(u64) -> bool) -> bool {
        if !self.is_live(grant)
            || self.records[grant.slot].mapped_at() != 0
            || self
                .shared_mappings
                .iter()
                .flatten()
                .any(|token| token.grant == grant || token.borrower_root == grant)
            || self
                .buffer_uses
                .iter()
                .flatten()
                .any(|token| token.grant == grant)
        {
            self.denied = self.denied.saturating_add(1);
            return false;
        }
        if !prepare_and_free(grant.address) {
            return false;
        }
        self.records[grant.slot] = Record::EMPTY;
        self.live -= 1;
        true
    }

    pub const fn live(&self) -> usize {
        self.live
    }
    pub fn owner_frames(&self, owner: Owner) -> usize {
        self.records
            .iter()
            .filter(|record| record.address != 0 && record.owner == owner)
            .count()
    }
    pub fn owner_charges(&self, owner: Owner) -> usize {
        self.owner_frames(owner) + self.owner_imports(owner) + self.borrowed_buffers(owner)
    }
    pub fn borrowed_buffers(&self, peer: Owner) -> usize {
        self.buffer_uses
            .iter()
            .flatten()
            .filter(|u| u.peer == peer)
            .map(|u| {
                if self.records[u.grant.slot].mapped_at() == 0 {
                    1
                } else {
                    QUEUE_PAGES
                }
            })
            .sum()
    }
    pub fn owner_imports(&self, owner: Owner) -> usize {
        self.shared_mappings
            .iter()
            .flatten()
            .filter(|token| token.owner() == owner)
            .count()
    }
    pub fn is_consistent(&self, bitmap_live: u64, contains: impl Fn(u64) -> bool) -> bool {
        self.shared_mappings.iter().flatten().all(|token| {
            self.is_live(token.grant)
                && self.is_live(token.borrower_root)
                && token.grant.kind == Kind::User
                && token.borrower_root.kind == Kind::Table
                && self.records[token.grant.slot].mapped_at() != 0
                && token.owner() != token.grant.owner
                && token.owner() != Owner::KERNEL
                && token.virtual_address != 0
                && token.virtual_address.is_multiple_of(PAGE_SIZE)
        }) && self.buffer_uses.iter().flatten().all(|token| {
            token.grant.kind == Kind::Buffer
                && token.grant.owner == Owner::KERNEL
                && token.peer != Owner::KERNEL
                && self.is_live(token.grant)
        }) && self.live as u64 == bitmap_live
            && self
                .records
                .iter()
                .filter(|record| record.address != 0)
                .count()
                == self.live
            && self
                .records
                .iter()
                .filter(|record| record.address != 0)
                .all(|record| contains(record.address))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn denied(_: u64) -> bool {
        panic!("denied authority touched physical memory")
    }

    #[test]
    fn peer_budget_counts_every_page_before_grant_lease_or_queue_publication() {
        for remaining in 0..=QUEUE_PAGES + 1 {
            let mut ledger = Ledger::<128>::new();
            let peer = ledger.new_owner().unwrap();
            let other = ledger.new_owner().unwrap();
            let mut owned = std::vec::Vec::new();
            for i in 0..USER_FRAME_LIMIT - remaining {
                owned.push(
                    ledger
                        .allocate(peer, Kind::User, || Some((i as u64 + 1) * 4096))
                        .unwrap(),
                );
            }
            let pages = core::array::from_fn(|i| {
                ledger
                    .allocate(Owner::KERNEL, Kind::Buffer, || {
                        Some((100 + i as u64) * 4096)
                    })
                    .unwrap()
            });
            let tx = ledger
                .allocate(Owner::KERNEL, Kind::Buffer, || Some(200 * 4096))
                .unwrap();
            for _ in 0..2 {
                let pin = ledger.pin_queues(pages, peer);
                assert_eq!(pin.is_some(), remaining >= QUEUE_PAGES);
                let charge = if pin.is_some() { QUEUE_PAGES } else { 0 };
                assert_eq!(ledger.borrowed_buffers(peer), charge);
                for device in [false, true] {
                    let token = if device {
                        ledger.pin_device_buffer(tx, peer)
                    } else {
                        ledger.share_buffer(tx, peer)
                    };
                    assert_eq!(token.is_some(), remaining > charge);
                    if ledger.owner_charges(peer) == USER_FRAME_LIMIT {
                        assert!(ledger
                            .allocate(peer, Kind::Table, || panic!("budget bypass"))
                            .is_none());
                    }
                    if let Some(token) = token {
                        assert!(ledger.retire_buffer_use(token, peer));
                    }
                    let witness = ledger.pin_device_buffer(tx, other).unwrap();
                    assert!(ledger.retire_buffer_use(witness, other));
                }
                if let Some(pin) = pin {
                    ledger.retire_queues(&pin, peer).unwrap();
                }
                assert_eq!(ledger.owner_charges(peer), owned.len());
            }
            for grant in owned.into_iter().chain(pages).chain([tx]) {
                assert!(ledger.release(grant, |_| true));
            }
            assert_eq!(ledger.live(), 0);
        }
    }

    #[test]
    fn queue_group_checks_every_member_before_pin_or_retirement() {
        let mut ledger = Ledger::<12>::new();
        let peer = ledger.new_owner().unwrap();
        let foreign = ledger.new_owner().unwrap();
        let pages = core::array::from_fn(|i| {
            ledger
                .allocate(Owner::KERNEL, Kind::Buffer, || Some((i as u64 + 1) * 4096))
                .unwrap()
        });
        for i in 0..QUEUE_PAGES {
            let mut duplicate = pages;
            duplicate[i] = pages[(i + 1) % QUEUE_PAGES];
            assert!(ledger.pin_queues(duplicate, peer).is_none());
            let lease = ledger.share_buffer(pages[i], foreign).unwrap();
            assert!(ledger.pin_queues(pages, peer).is_none());
            assert!(ledger.retire_buffer_use(lease, foreign));
        }
        let pin = ledger.pin_queues(pages, peer).unwrap();
        assert!(ledger.retire_queues(&pin, foreign).is_none());
        assert!(!ledger.retire_buffer_use(pin.leader, peer));
        for i in 0..QUEUE_PAGES {
            let mut bad = QueuePin {
                leader: pin.leader,
                pages,
            };
            bad.pages[i].generation += 1;
            assert!(ledger.retire_queues(&bad, peer).is_none());
            bad.pages[i] = pages[(i + 1) % QUEUE_PAGES];
            assert!(ledger.retire_queues(&bad, peer).is_none());
            for page in pages {
                assert!(ledger.share_buffer(page, foreign).is_none());
                assert!(ledger.pin_device_buffer(page, foreign).is_none());
                assert!(!ledger.release(page, denied));
            }
        }
        assert_eq!(ledger.retire_queues(&pin, peer), Some(pages));
        let fresh = ledger.pin_queues(pages, peer).unwrap();
        assert!(ledger.retire_queues(&pin, peer).is_none());
        for page in ledger.retire_queues(&fresh, peer).unwrap() {
            assert!(ledger.release(page, |_| true));
        }
        assert!(ledger.retire_queues(&fresh, peer).is_none());
        assert_eq!(ledger.live(), 0);
    }

    #[test]
    fn reuse_rejects_stale_grant_before_memory_access() {
        let mut ledger = Ledger::<2>::new();
        let owner = ledger.new_owner().unwrap();
        let old = ledger.allocate(owner, Kind::User, || Some(0x1000)).unwrap();
        assert!(ledger.release(old, |_| true));
        let fresh = ledger.allocate(owner, Kind::User, || Some(0x1000)).unwrap();
        assert_ne!(old, fresh);
        assert!(!ledger.release(old, denied));
        assert!(!ledger.bind(old, owner, 0x4000));
        assert!(ledger.is_live(fresh));
        assert!(ledger.release(fresh, |_| true));
        assert!(!ledger.release(fresh, denied));
    }

    #[test]
    fn owner_kind_slot_and_address_forgery_cannot_release() {
        let mut ledger = Ledger::<2>::new();
        let owner = ledger.new_owner().unwrap();
        let other = ledger.new_owner().unwrap();
        let grant = ledger.allocate(owner, Kind::User, || Some(0x1000)).unwrap();
        for forged in [
            Grant {
                owner: other,
                ..grant
            },
            Grant {
                address: 0,
                ..grant
            },
            Grant {
                address: 0x1001,
                ..grant
            },
            Grant {
                kind: Kind::Table,
                ..grant
            },
            Grant {
                slot: usize::MAX,
                ..grant
            },
        ] {
            assert!(!ledger.release(forged, denied));
        }
        assert_eq!(ledger.find(other, 0x1000, Kind::User), None);
        assert!(!ledger.bind(grant, other, 0x4000));
        assert_eq!(ledger.owner_frames(owner), 1);
        assert_eq!(ledger.owner_frames(other), 0);
        assert!(ledger.is_live(grant));
    }

    #[test]
    fn mapping_pins_deny_release_and_aliases_until_exact_retirement() {
        let mut ledger = Ledger::<2>::new();
        let owner = ledger.new_owner().unwrap();
        let other = ledger.new_owner().unwrap();
        let grant = ledger.allocate(owner, Kind::User, || Some(0x1000)).unwrap();
        assert!(ledger.bind(grant, owner, 0x4000));
        assert!(!ledger.release(grant, denied));
        assert!(!ledger.bind(grant, owner, 0x5000));
        assert!(!ledger.bind(grant, other, 0x4000));
        assert_eq!(ledger.retire(other, 0x1000, 0x4000), None);
        assert_eq!(ledger.retire(owner, 0x1000, 0x5000), None);
        assert!(!ledger.release(grant, denied));
        assert_eq!(ledger.retire(owner, 0x1000, 0x4000), Some(grant));
        assert!(ledger.release(grant, |_| true));
        assert_eq!(ledger.owner_frames(owner), 0);
    }

    #[test]
    fn exhaustion_precedes_physical_allocation_and_recovers() {
        let mut ledger = Ledger::<1>::new();
        let a = ledger
            .allocate(Owner::KERNEL, Kind::Table, || Some(0x1000))
            .unwrap();
        assert!(ledger
            .allocate(Owner::KERNEL, Kind::Table, || panic!(
                "capacity exhaustion allocated"
            ))
            .is_none());
        assert_eq!(ledger.exhausted, 1);
        assert!(ledger.release(a, |_| true));
        assert!(ledger
            .allocate(Owner::KERNEL, Kind::Table, || None)
            .is_none());
        assert_eq!(ledger.live(), 0);
        assert!(ledger
            .allocate(Owner::KERNEL, Kind::Table, || Some(0x1000))
            .is_some());
    }

    #[test]
    fn failed_preparation_preserves_identity_and_accounting() {
        let mut ledger = Ledger::<1>::new();
        let grant = ledger
            .allocate(Owner::KERNEL, Kind::Table, || Some(0x1000))
            .unwrap();
        assert!(!ledger.release(grant, |_| false));
        assert!(ledger.is_live(grant));
        assert!(ledger.is_consistent(1, |address| address == 0x1000));
        assert!(!ledger.is_consistent(0, |_| true));
        assert!(!ledger.is_consistent(1, |_| false));
    }

    #[test]
    fn identity_counters_never_wrap() {
        let mut ledger = Ledger::<1>::new();
        ledger.next_owner = u64::MAX;
        assert_eq!(ledger.new_owner(), None);
        ledger.next_generation = u64::MAX;
        assert!(ledger
            .allocate(Owner::KERNEL, Kind::Table, || panic!(
                "generation exhaustion allocated"
            ))
            .is_none());
        assert_eq!(ledger.live(), 0);
    }

    #[test]
    fn kernel_metadata_budget_is_explicit() {
        assert!(core::mem::size_of::<Ledger<GRANT_CAPACITY>>() <= 328_000);
    }

    #[test]
    fn owner_quota_counts_tables_and_leaves_and_denial_never_allocates() {
        let mut ledger = Ledger::<128>::new();
        let owner = ledger.new_owner().unwrap();
        let other = ledger.new_owner().unwrap();
        let mut grants = std::vec::Vec::new();
        for index in 0..USER_FRAME_LIMIT {
            grants.push(
                ledger
                    .allocate(
                        owner,
                        if index % 2 == 0 {
                            Kind::Table
                        } else {
                            Kind::User
                        },
                        || Some((index as u64 + 1) * PAGE_SIZE),
                    )
                    .unwrap(),
            );
        }
        assert!(ledger
            .allocate(owner, Kind::User, || panic!("quota allocated"))
            .is_none());
        assert_eq!(ledger.quota_denials, 1);
        assert_eq!(ledger.owner_frames(owner), USER_FRAME_LIMIT);
        let witness = ledger
            .allocate(other, Kind::User, || Some(0x100000))
            .unwrap();
        let returned = grants.pop().unwrap();
        assert!(ledger.release(returned, |_| true));
        let replacement = ledger
            .allocate(owner, Kind::User, || Some(returned.address()))
            .unwrap();
        assert_ne!(returned, replacement);
        assert!(!ledger.release(returned, denied));
        assert!(ledger.release(replacement, |_| true));
        assert!(ledger.release(witness, |_| true));
        for grant in grants {
            assert!(ledger.release(grant, |_| true));
        }
        assert_eq!(ledger.live(), 0);
    }

    #[test]
    fn kernel_reserve_remains_available_when_user_admission_is_full() {
        let mut ledger = Ledger::<16>::new();
        let owner = ledger.new_owner().unwrap();
        for index in 0..12 {
            assert!(ledger
                .allocate(owner, Kind::User, || Some((index + 1) * PAGE_SIZE))
                .is_some());
        }
        assert!(ledger
            .allocate(owner, Kind::Table, || panic!("reserve consumed"))
            .is_none());
        for index in 12..16 {
            assert!(ledger
                .allocate(Owner::KERNEL, Kind::Table, || Some((index + 1) * PAGE_SIZE))
                .is_some());
        }
        assert!(ledger
            .allocate(Owner::KERNEL, Kind::Table, || panic!("ledger overflow"))
            .is_none());
        assert_eq!((ledger.quota_denials, ledger.exhausted), (1, 1));
    }

    #[test]
    fn shared_buffer_requires_each_exact_lease_before_release() {
        let mut ledger = Ledger::<2>::new();
        let a = ledger.new_owner().unwrap();
        let b = ledger.new_owner().unwrap();
        let grant = ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || Some(0x1000))
            .unwrap();
        let first = ledger.share_buffer(grant, a).unwrap();
        let second = ledger.share_buffer(grant, b).unwrap();
        assert!(!ledger.can_bind(grant, Owner::KERNEL));
        assert!(!ledger.bind(grant, Owner::KERNEL, 0x4000));
        assert!(ledger.share_buffer(grant, a).is_none());
        assert!(ledger.pin_device_buffer(grant, b).is_none());
        assert!(!ledger.release(grant, denied));
        assert!(!ledger.retire_buffer_use(first, b));
        assert!(ledger.buffer_use_is_live(first, a));
        assert!(ledger.retire_buffer_use(first, a));
        assert!(!ledger.retire_buffer_use(first, a));
        assert!(!ledger.release(grant, denied));
        let replacement = ledger.share_buffer(grant, a).unwrap();
        assert_ne!(first, replacement);
        assert!(!ledger.retire_buffer_use(first, a));
        assert!(ledger.retire_buffer_use(second, b));
        assert!(!ledger.release(grant, denied));
        assert!(ledger.retire_buffer_use(replacement, a));
        assert!(ledger.release(grant, |_| true));
        assert_eq!(ledger.live(), 0);
    }

    #[test]
    fn device_pin_is_exclusive_and_stale_pin_cannot_retire_repin() {
        let mut ledger = Ledger::<1>::new();
        let device = ledger.new_owner().unwrap();
        let other = ledger.new_owner().unwrap();
        let grant = ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || Some(0x1000))
            .unwrap();
        let old = ledger.pin_device_buffer(grant, device).unwrap();
        assert_eq!(old.address(), grant.address());
        assert!(ledger.pin_device_buffer(grant, device).is_none());
        assert!(ledger.pin_device_buffer(grant, other).is_none());
        assert!(ledger.share_buffer(grant, other).is_none());
        assert!(!ledger.release(grant, denied));
        assert!(!ledger.retire_buffer_use(old, other));
        for forged in [
            BufferUse { peer: other, ..old },
            BufferUse {
                generation: old.generation + 1,
                ..old
            },
            BufferUse {
                kind: BufferUseKind::Shared,
                ..old
            },
            BufferUse {
                grant: Grant {
                    generation: grant.generation + 1,
                    ..grant
                },
                ..old
            },
        ] {
            assert!(!ledger.retire_buffer_use(forged, forged.peer));
            assert!(ledger.buffer_use_is_live(old, device));
        }
        assert!(ledger.retire_buffer_use(old, device));
        let current = ledger.pin_device_buffer(grant, device).unwrap();
        assert_ne!(old, current);
        assert!(!ledger.retire_buffer_use(old, device));
        assert!(!ledger.release(grant, denied));
        assert!(ledger.retire_buffer_use(current, device));
        assert!(ledger.release(grant, |_| true));
        let fresh = ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || Some(0x1000))
            .unwrap();
        let pin = ledger.pin_device_buffer(fresh, device).unwrap();
        assert!(!ledger.retire_buffer_use(current, device));
        assert!(ledger.pin_device_buffer(grant, device).is_none());
        assert!(!ledger.release(grant, denied));
        assert!(ledger.buffer_use_is_live(pin, device));
        assert!(ledger.retire_buffer_use(pin, device));
        assert!(ledger.release(fresh, |_| true));
        assert_eq!(ledger.live(), 0);
    }

    #[test]
    fn buffer_use_exhaustion_preserves_live_leases_and_recovers() {
        let mut ledger = Ledger::<1>::new();
        let grant = ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || Some(0x1000))
            .unwrap();
        let mut leases = [None; BUFFER_USE_CAPACITY];
        for lease in &mut leases {
            let peer = ledger.new_owner().unwrap();
            *lease = Some((ledger.share_buffer(grant, peer).unwrap(), peer));
        }
        let extra = ledger.new_owner().unwrap();
        let generation = ledger.next_generation;
        assert!(ledger.share_buffer(grant, extra).is_none());
        assert_eq!(ledger.next_generation, generation);
        assert_eq!(ledger.exhausted, 1);
        let (old, peer) = leases[0].take().unwrap();
        assert!(ledger.retire_buffer_use(old, peer));
        let new = ledger.share_buffer(grant, extra).unwrap();
        assert!(!ledger.retire_buffer_use(old, peer));
        assert!(ledger.retire_buffer_use(new, extra));
        ledger.next_generation = u64::MAX;
        assert!(ledger.share_buffer(grant, extra).is_none());
        assert_eq!(ledger.exhausted, 2);
        for (lease, peer) in leases.into_iter().flatten() {
            assert!(ledger.buffer_use_is_live(lease, peer));
            assert!(ledger.retire_buffer_use(lease, peer));
        }
        assert!(ledger.pin_device_buffer(grant, extra).is_none());
        assert!(ledger.release(grant, |_| true));
        assert_eq!(ledger.live(), 0);
    }

    #[test]
    fn device_pin_capacity_is_global_and_cleanup_reuses_every_slot() {
        let mut ledger = Ledger::<5>::new();
        let peer = ledger.new_owner().unwrap();
        let mut grants = [None; 5];
        let mut pins = [None; BUFFER_USE_CAPACITY];
        for (index, grant) in grants.iter_mut().enumerate() {
            *grant = ledger.allocate(Owner::KERNEL, Kind::Buffer, || {
                Some((index as u64 + 1) * PAGE_SIZE)
            });
        }
        for (pin, grant) in pins.iter_mut().zip(grants) {
            *pin = ledger.pin_device_buffer(grant.unwrap(), peer);
            assert!(pin.is_some());
        }
        let extra = grants[4].unwrap();
        assert!(ledger.pin_device_buffer(extra, peer).is_none());
        assert!(ledger.share_buffer(extra, peer).is_none());
        assert_eq!(ledger.live(), 5);
        for (pin, grant) in pins.into_iter().zip(grants) {
            let grant = grant.unwrap();
            assert!(!ledger.release(grant, denied));
            assert!(ledger.retire_buffer_use(pin.unwrap(), peer));
            assert!(ledger.release(grant, |_| true));
        }
        let pin = ledger.pin_device_buffer(extra, peer).unwrap();
        assert!(ledger.retire_buffer_use(pin, peer));
        assert!(ledger.release(extra, |_| true));
        assert_eq!(ledger.live(), 0);
        assert!(ledger.buffer_uses.iter().all(Option::is_none));
    }

    #[test]
    fn buffer_uses_reject_foreign_owner_kind_and_mapped_frames() {
        let mut ledger = Ledger::<4>::new();
        let owner = ledger.new_owner().unwrap();
        let device = ledger.new_owner().unwrap();
        assert!(ledger
            .allocate(owner, Kind::Buffer, || panic!("foreign buffer allocated"))
            .is_none());
        let user = ledger.allocate(owner, Kind::User, || Some(0x1000)).unwrap();
        let table = ledger
            .allocate(Owner::KERNEL, Kind::Table, || Some(0x2000))
            .unwrap();
        let buffer = ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || Some(0x3000))
            .unwrap();
        assert!(ledger.bind(user, owner, 0x4000));
        for grant in [
            user,
            table,
            Grant { owner, ..buffer },
            Grant {
                slot: usize::MAX,
                ..buffer
            },
        ] {
            assert!(ledger.share_buffer(grant, device).is_none());
            assert!(ledger.pin_device_buffer(grant, device).is_none());
        }
        assert_eq!(
            ledger.find(Owner::KERNEL, buffer.address(), Kind::Buffer),
            None
        );
        assert!(ledger.share_buffer(buffer, Owner::KERNEL).is_none());
        assert!(ledger.pin_device_buffer(buffer, Owner::KERNEL).is_none());
        assert!(ledger.mapping_matches(owner, user.address(), 0x4000));
        assert_eq!(ledger.live(), 3);
        assert!(ledger.buffer_uses.iter().all(Option::is_none));
        assert_eq!(ledger.retire(owner, user.address(), 0x4000), Some(user));
        for grant in [user, table, buffer] {
            assert!(ledger.release(grant, |_| true));
        }
        assert_eq!(ledger.live(), 0);
    }

    #[test]
    fn denied_buffer_releases_preserve_bitmap_identity_and_every_byte() {
        use crate::physmem::{scrub_page, FrameAllocator};
        use genos_abi::{MemoryRegion, MemoryRegionKind};
        let mut bitmap = FrameAllocator::<1>::new();
        assert!(bitmap.add_region(MemoryRegion {
            start: PAGE_SIZE,
            size: PAGE_SIZE,
            kind: MemoryRegionKind::Usable,
        }));
        let mut ledger = Ledger::<1>::new();
        let peer = ledger.new_owner().unwrap();
        let grant = ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || bitmap.alloc_frame())
            .unwrap();
        let mut bytes = [0xa5; PAGE_SIZE as usize];
        let share = ledger.share_buffer(grant, peer).unwrap();
        {
            let token = share;
            assert!(!ledger.release(grant, |_| {
                bitmap.free_frame_with(grant.address(), |_| {
                    scrub_page(&mut bytes);
                    true
                })
            }));
            assert_eq!(bytes, [0xa5; PAGE_SIZE as usize]);
            assert!(ledger.is_consistent(1, |frame| bitmap.contains_live(frame)));
            assert!(ledger.retire_buffer_use(token, peer));
        }
        let pin = ledger.pin_device_buffer(grant, peer).unwrap();
        assert!(!ledger.release(grant, |_| {
            bitmap.free_frame_with(grant.address(), |_| {
                scrub_page(&mut bytes);
                true
            })
        }));
        assert_eq!(bytes, [0xa5; PAGE_SIZE as usize]);
        assert!(ledger.retire_buffer_use(pin, peer));
        assert!(!ledger.release(grant, |_| false));
        assert_eq!(bytes, [0xa5; PAGE_SIZE as usize]);
        assert!(ledger.is_consistent(1, |frame| bitmap.contains_live(frame)));
        assert!(ledger.release(grant, |frame| {
            bitmap.free_frame_with(frame, |_| {
                scrub_page(&mut bytes);
                true
            })
        }));
        assert_eq!(bytes, [0; PAGE_SIZE as usize]);
        assert!(ledger.is_consistent(0, |_| false));
        let fresh = ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || bitmap.alloc_frame())
            .unwrap();
        bytes.fill(0x5a);
        assert!(!ledger.release(grant, denied));
        assert!(!ledger.retire_buffer_use(pin, peer));
        assert_eq!(bytes, [0x5a; PAGE_SIZE as usize]);
        assert!(ledger.is_consistent(1, |frame| bitmap.contains_live(frame)));
        assert!(
            ledger.release(fresh, |frame| bitmap.free_frame_with(frame, |_| {
                scrub_page(&mut bytes);
                true
            }))
        );
        assert!(ledger.is_consistent(0, |_| false));
    }
    fn sharing_fixture<const N: usize>() -> (Ledger<N>, Owner, Grant, Owner, Grant) {
        let mut ledger = Ledger::<N>::new();
        let owner = ledger.new_owner().unwrap();
        let borrower = ledger.new_owner().unwrap();
        let grant = ledger
            .allocate(owner, Kind::User, || Some(PAGE_SIZE))
            .unwrap();
        let root = ledger
            .allocate(borrower, Kind::Table, || Some(2 * PAGE_SIZE))
            .unwrap();
        assert!(ledger.bind(grant, owner, 0x4000));
        (ledger, owner, grant, borrower, root)
    }

    #[test]
    fn imported_mapping_pins_source_and_root_until_exact_retirement() {
        let (mut ledger, owner, grant, borrower, root) = sharing_fixture::<16>();
        let token = ledger.begin_shared_mapping(grant, root, 0x8000).unwrap();
        assert_eq!(token.borrower_root(), root);
        assert_eq!(token.owner(), borrower);
        assert_eq!(token.allocation(), grant);
        assert_eq!(token.virtual_address(), 0x8000);
        assert_eq!(ledger.owner_frames(borrower), 1);
        assert_eq!(ledger.owner_charges(borrower), 2);
        assert!(ledger.shared_mapping_matches(borrower, grant.address(), 0x8000));
        assert!(!ledger.shared_mapping_matches(owner, grant.address(), 0x8000));
        assert!(!ledger.release(grant, denied));
        assert!(!ledger.release(root, denied));
        assert_eq!(ledger.retire(owner, grant.address(), 0x4000), None);
        assert!(!ledger.cancel_shared_mapping(SharedMapping {
            borrower_root: Grant { owner, ..root },
            ..token
        }));
        assert!(!ledger.cancel_shared_mapping(SharedMapping {
            virtual_address: 0x9000,
            ..token
        }));
        assert_eq!(ledger.shared_mappings_from(owner)[0], Some(token));
        for forged in [
            SharedMapping {
                generation: token.generation + 1,
                ..token
            },
            SharedMapping {
                virtual_address: 0x9000,
                ..token
            },
            SharedMapping {
                borrower_root: grant,
                ..token
            },
            SharedMapping {
                grant: root,
                ..token
            },
        ] {
            assert!(!ledger.cancel_shared_mapping(forged));
        }
        assert!(ledger.cancel_shared_mapping(token));
        let fresh = ledger.begin_shared_mapping(grant, root, 0x8000).unwrap();
        assert_ne!(fresh, token);
        assert!(!ledger.cancel_shared_mapping(token));
        assert!(ledger.shared_mapping_matches(borrower, grant.address(), 0x8000));
        assert!(ledger.cancel_shared_mapping(fresh));
        assert_eq!(ledger.owner_charges(borrower), 1);
        assert_eq!(ledger.retire(owner, grant.address(), 0x4000), Some(grant));
        assert!(ledger.release(grant, |_| true));
        assert!(ledger.release(root, |_| true));
        assert_eq!(ledger.live(), 0);
        assert!(ledger.is_consistent(0, |_| false));
    }

    #[test]
    fn imported_mapping_denies_foreign_kind_unmapped_and_reused_identity() {
        let (mut ledger, owner, grant, borrower, root) = sharing_fixture::<16>();
        for (source, target, address) in [
            (root, root, 0x8000),
            (grant, grant, 0x8000),
            (
                Grant {
                    owner: borrower,
                    ..grant
                },
                root,
                0x8000,
            ),
            (grant, Grant { owner, ..root }, 0x8000),
            (grant, root, 0),
            (grant, root, 0x8001),
        ] {
            assert!(ledger
                .begin_shared_mapping(source, target, address)
                .is_none());
        }
        let token = ledger.begin_shared_mapping(grant, root, 0x8000).unwrap();
        assert!(ledger.begin_shared_mapping(grant, root, 0x8000).is_none());
        assert!(ledger.cancel_shared_mapping(token));
        assert_eq!(ledger.retire(owner, grant.address(), 0x4000), Some(grant));
        assert!(ledger.begin_shared_mapping(grant, root, 0x8000).is_none());
        assert!(ledger.release(grant, |_| true));
        let reused = ledger
            .allocate(owner, Kind::User, || Some(grant.address()))
            .unwrap();
        assert!(ledger.bind(reused, owner, 0x4000));
        assert!(ledger.begin_shared_mapping(grant, root, 0x8000).is_none());
        let current = ledger.begin_shared_mapping(reused, root, 0x8000).unwrap();
        assert!(!ledger.cancel_shared_mapping(token));
        assert!(ledger.cancel_shared_mapping(current));
        assert!(ledger.release(root, |_| true));
        let new_root = ledger
            .allocate(borrower, Kind::Table, || Some(root.address()))
            .unwrap();
        assert!(ledger.begin_shared_mapping(reused, root, 0x8000).is_none());
        let last = ledger
            .begin_shared_mapping(reused, new_root, 0x8000)
            .unwrap();
        assert!(ledger.cancel_shared_mapping(last));
        assert_eq!(ledger.retire(owner, reused.address(), 0x4000), Some(reused));
        assert!(ledger.release(reused, |_| true));
        assert!(ledger.release(new_root, |_| true));
        assert_eq!(ledger.live(), 0);
    }

    #[test]
    fn imported_mapping_capacity_generation_and_quota_fail_before_publication() {
        let (mut ledger, owner, grant, borrower, root) = sharing_fixture::<128>();
        let mut tokens = [None; SHARED_MAPPING_CAPACITY];
        for (index, token) in tokens.iter_mut().enumerate() {
            *token = ledger.begin_shared_mapping(grant, root, 0x8000 + index as u64 * PAGE_SIZE);
            assert!(token.is_some());
        }
        let generation = ledger.next_generation;
        assert!(ledger.begin_shared_mapping(grant, root, 0xc000).is_none());
        assert_eq!(ledger.next_generation, generation);
        assert_eq!(ledger.owner_charges(borrower), 5);
        assert!(ledger.cancel_shared_mapping(tokens[0].unwrap()));
        ledger.next_generation = u64::MAX;
        assert!(ledger.begin_shared_mapping(grant, root, 0xc000).is_none());
        assert_eq!(ledger.next_generation, u64::MAX);
        for token in tokens.into_iter().skip(1).flatten() {
            assert!(ledger.cancel_shared_mapping(token));
        }
        ledger.next_generation = generation;
        let mut allocations = [None; USER_FRAME_LIMIT - 1];
        for (index, allocation) in allocations.iter_mut().enumerate() {
            *allocation = ledger.allocate(borrower, Kind::Table, || {
                Some((index as u64 + 3) * PAGE_SIZE)
            });
            assert!(allocation.is_some());
        }
        assert!(ledger.begin_shared_mapping(grant, root, 0x8000).is_none());
        assert_eq!(ledger.owner_charges(borrower), USER_FRAME_LIMIT);
        let freed = allocations[0].take().unwrap();
        assert!(ledger.release(freed, |_| true));
        let token = ledger.begin_shared_mapping(grant, root, 0x8000).unwrap();
        assert!(ledger
            .allocate(borrower, Kind::User, || panic!("import bypassed quota"))
            .is_none());
        assert!(ledger.cancel_shared_mapping(token));
        for allocation in allocations.into_iter().flatten() {
            assert!(ledger.release(allocation, |_| true));
        }
        assert_eq!(ledger.retire(owner, grant.address(), 0x4000), Some(grant));
        assert!(ledger.release(grant, |_| true));
        assert!(ledger.release(root, |_| true));
        assert_eq!(ledger.live(), 0);
    }

    #[test]
    fn imported_capacity_is_global_and_cleanup_reuses_every_slot() {
        let (mut ledger, owner, grant, borrower, root) = sharing_fixture::<32>();
        let other_owner = ledger.new_owner().unwrap();
        let other = ledger
            .allocate(other_owner, Kind::User, || Some(3 * PAGE_SIZE))
            .unwrap();
        assert!(ledger.bind(other, other_owner, 0x5000));
        let own_root = ledger
            .allocate(owner, Kind::Table, || Some(4 * PAGE_SIZE))
            .unwrap();
        assert!(ledger
            .begin_shared_mapping(grant, own_root, 0x8000)
            .is_none());
        for _ in 0..2 {
            let mut tokens = [None; SHARED_MAPPING_CAPACITY];
            for (index, token) in tokens.iter_mut().enumerate() {
                let source = if index % 2 == 0 { grant } else { other };
                *token =
                    ledger.begin_shared_mapping(source, root, 0x8000 + index as u64 * PAGE_SIZE);
                assert!(token.is_some());
            }
            let generation = ledger.next_generation;
            assert!(ledger.begin_shared_mapping(other, root, 0xc000).is_none());
            assert_eq!(ledger.next_generation, generation);
            assert_eq!(
                ledger
                    .shared_mappings_from(owner)
                    .into_iter()
                    .flatten()
                    .count(),
                2
            );
            assert_eq!(
                ledger
                    .shared_mappings_from(other_owner)
                    .into_iter()
                    .flatten()
                    .count(),
                2
            );
            assert_eq!(ledger.owner_charges(borrower), 5);
            for token in tokens.into_iter().flatten() {
                assert!(ledger.cancel_shared_mapping(token));
            }
            assert_eq!(ledger.owner_charges(borrower), 1);
            assert!(ledger.shared_mappings.iter().all(Option::is_none));
        }
        for (source_owner, source, address) in
            [(owner, grant, 0x4000), (other_owner, other, 0x5000)]
        {
            assert_eq!(
                ledger.retire(source_owner, source.address(), address),
                Some(source)
            );
            assert!(ledger.release(source, |_| true));
        }
        assert!(ledger.release(root, |_| true));
        assert!(ledger.release(own_root, |_| true));
        assert!(ledger.is_consistent(0, |_| false));
    }

    #[test]
    fn imported_mapping_denials_preserve_bitmap_identity_and_every_byte() {
        use crate::physmem::{scrub_page, FrameAllocator};
        use genos_abi::{MemoryRegion, MemoryRegionKind};
        let mut bitmap = FrameAllocator::<1>::new();
        assert!(bitmap.add_region(MemoryRegion {
            start: PAGE_SIZE,
            size: 2 * PAGE_SIZE,
            kind: MemoryRegionKind::Usable,
        }));
        let mut ledger = Ledger::<4>::new();
        let owner = ledger.new_owner().unwrap();
        let borrower = ledger.new_owner().unwrap();
        let grant = ledger
            .allocate(owner, Kind::User, || bitmap.alloc_frame())
            .unwrap();
        let root = ledger
            .allocate(borrower, Kind::Table, || bitmap.alloc_frame())
            .unwrap();
        assert!(ledger.bind(grant, owner, 0x4000));
        let token = ledger.begin_shared_mapping(grant, root, 0x8000).unwrap();
        let mut bytes = [0xa5; PAGE_SIZE as usize];
        assert!(
            !ledger.release(grant, |frame| bitmap.free_frame_with(frame, |_| {
                scrub_page(&mut bytes);
                true
            }))
        );
        assert_eq!(ledger.retire(owner, grant.address(), 0x4000), None);
        assert_eq!(bytes, [0xa5; PAGE_SIZE as usize]);
        assert!(ledger.is_consistent(2, |frame| bitmap.contains_live(frame)));
        assert!(ledger.cancel_shared_mapping(token));
        assert_eq!(ledger.retire(owner, grant.address(), 0x4000), Some(grant));
        assert!(
            ledger.release(grant, |frame| bitmap.free_frame_with(frame, |_| {
                scrub_page(&mut bytes);
                true
            }))
        );
        assert_eq!(bytes, [0; PAGE_SIZE as usize]);
        assert!(ledger.release(root, |frame| bitmap.free_frame_with(frame, |_| true)));
        assert!(ledger.is_consistent(0, |frame| bitmap.contains_live(frame)));
    }
}
