//! Bounded, unidirectional byte streams over the unified handle registry.
//!
//! A caller owns and serializes this pool and supplies the exact process registry
//! and immutable process incarnation on every operation. No globals, user pointers,
//! scheduler access, allocation, message framing or handle transfer live here.
use crate::capability::{HandleKind, HandleTable};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamError {
    InvalidHandle,
    InvalidOwner,
    Exhausted,
    WouldBlock,
    BrokenPeer,
    Busy,
    InvalidWait,
    CopyFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Readiness {
    Pending,
    Ready,
    Eof,
    BrokenPeer,
    Closed,
}

/// Exact one-shot readiness registration. Cancellation retires it without I/O.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WaitToken {
    handle: u64,
    owner: u64,
    request: u64,
}

#[derive(Clone, Copy)]
struct End {
    handle: u64,
    owner: u64,
    open: bool,
    wait: Option<u64>,
}

struct Pipe<const B: usize> {
    ends: [End; 2],
    bytes: [u8; B],
    head: usize,
    len: usize,
}

/// P streams, B bytes each, one reader and one writer per stream, one wait per
/// end. Identifiers are monotonic across slot reuse and fail closed on overflow.
pub struct StreamPool<const P: usize, const B: usize> {
    pipes: [Option<Pipe<B>>; P],
    next_handle: u64,
    next_request: u64,
}

fn kind(end: usize) -> HandleKind {
    if end == 0 {
        HandleKind::StreamRead
    } else {
        HandleKind::StreamWrite
    }
}

impl<const P: usize, const B: usize> Default for StreamPool<P, B> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const P: usize, const B: usize> StreamPool<P, B> {
    pub const fn new() -> Self {
        Self {
            pipes: [const { None }; P],
            next_handle: 1,
            next_request: 1,
        }
    }

    /// Registers both ends atomically in two distinct process registries. Owner
    /// values must be immutable process-instance keys, not recyclable raw PIDs.
    pub fn create<const R: usize, const W: usize>(
        &mut self,
        reader: (u64, &mut HandleTable<R>),
        writer: (u64, &mut HandleTable<W>),
    ) -> Result<(u64, u64), StreamError> {
        if reader.0 == writer.0 {
            return Err(StreamError::InvalidOwner);
        }
        let slot = self
            .pipes
            .iter()
            .position(Option::is_none)
            .ok_or(StreamError::Exhausted)?;
        if B == 0 || self.next_handle > (1u64 << 56) - 2 {
            return Err(StreamError::Exhausted);
        }
        let read = (0xea << 56) | self.next_handle;
        let write = read + 1;
        self.next_handle += 2;
        if !reader.1.register(read, kind(0), 1) {
            return Err(StreamError::Exhausted);
        }
        if !writer.1.register(write, kind(1), 1) {
            let removed = reader.1.unregister(read, kind(0));
            debug_assert!(removed);
            return Err(StreamError::Exhausted);
        }
        self.pipes[slot] = Some(Pipe {
            ends: [
                End {
                    handle: read,
                    owner: reader.0,
                    open: true,
                    wait: None,
                },
                End {
                    handle: write,
                    owner: writer.0,
                    open: true,
                    wait: None,
                },
            ],
            bytes: [0; B],
            head: 0,
            len: 0,
        });
        Ok((read, write))
    }

    /// Create both ends in one registry. They remain distinct, exclusive handles
    /// and can later be moved to peers without aliasing either end.
    pub fn create_local<const N: usize>(
        &mut self,
        owner: u64,
        registry: &mut HandleTable<N>,
    ) -> Result<(u64, u64), StreamError> {
        let slot = self
            .pipes
            .iter()
            .position(Option::is_none)
            .ok_or(StreamError::Exhausted)?;
        if B == 0 || self.next_handle > (1u64 << 56) - 2 {
            return Err(StreamError::Exhausted);
        }
        let read = (0xea << 56) | self.next_handle;
        let write = read + 1;
        self.next_handle += 2;
        if !registry.register(read, kind(0), 1) {
            return Err(StreamError::Exhausted);
        }
        if !registry.register(write, kind(1), 1) {
            assert!(registry.unregister(read, kind(0)));
            return Err(StreamError::Exhausted);
        }
        self.pipes[slot] = Some(Pipe {
            ends: [
                End {
                    handle: read,
                    owner,
                    open: true,
                    wait: None,
                },
                End {
                    handle: write,
                    owner,
                    open: true,
                    wait: None,
                },
            ],
            bytes: [0; B],
            head: 0,
            len: 0,
        });
        Ok((read, write))
    }

    fn locate<const N: usize>(
        &self,
        registry: &HandleTable<N>,
        owner: u64,
        handle: u64,
    ) -> Result<(usize, usize), StreamError> {
        for (slot, pipe) in self.pipes.iter().enumerate() {
            if let Some(pipe) = pipe {
                for (end, authority) in pipe.ends.iter().enumerate() {
                    if authority.open
                        && authority.owner == owner
                        && authority.handle == handle
                        && registry.allows(handle, kind(end), 1)
                    {
                        return Ok((slot, end));
                    }
                }
            }
        }
        Err(StreamError::InvalidHandle)
    }

    pub fn read<const N: usize>(
        &mut self,
        registry: &HandleTable<N>,
        owner: u64,
        handle: u64,
        output: &mut [u8],
    ) -> Result<usize, StreamError> {
        self.read_copy(registry, owner, handle, output.len(), |bytes| {
            output[..bytes.len()].copy_from_slice(bytes);
            true
        })
    }

    /// Offer one contiguous bounded prefix to a copy-out operation. No queued
    /// byte is consumed unless the copy succeeds. The callback may partially
    /// modify its own destination on failure; a retry sees the same stream bytes.
    pub fn read_copy<const N: usize>(
        &mut self,
        registry: &HandleTable<N>,
        owner: u64,
        handle: u64,
        capacity: usize,
        copy: impl FnOnce(&[u8]) -> bool,
    ) -> Result<usize, StreamError> {
        let (slot, end) = self.locate(registry, owner, handle)?;
        if end != 0 {
            return Err(StreamError::InvalidHandle);
        }
        let pipe = self.pipes[slot].as_mut().unwrap();
        if capacity == 0 {
            return Ok(0);
        }
        if pipe.len == 0 && pipe.ends[1].open {
            return Err(StreamError::WouldBlock);
        }
        let count = capacity.min(pipe.len);
        let mut bytes = [0; B];
        for (offset, byte) in bytes[..count].iter_mut().enumerate() {
            *byte = pipe.bytes[(pipe.head + offset) % B];
        }
        if !copy(&bytes[..count]) {
            return Err(StreamError::CopyFailed);
        }
        for _ in 0..count {
            pipe.bytes[pipe.head] = 0;
            pipe.head = (pipe.head + 1) % B;
            pipe.len -= 1;
        }
        Ok(count)
    }

    pub fn write<const N: usize>(
        &mut self,
        registry: &HandleTable<N>,
        owner: u64,
        handle: u64,
        input: &[u8],
    ) -> Result<usize, StreamError> {
        let (slot, end) = self.locate(registry, owner, handle)?;
        if end != 1 {
            return Err(StreamError::InvalidHandle);
        }
        let pipe = self.pipes[slot].as_mut().unwrap();
        if input.is_empty() {
            return Ok(0);
        }
        if !pipe.ends[0].open {
            return Err(StreamError::BrokenPeer);
        }
        if pipe.len == B {
            return Err(StreamError::WouldBlock);
        }
        let count = input.len().min(B - pipe.len);
        for byte in &input[..count] {
            pipe.bytes[(pipe.head + pipe.len) % B] = *byte;
            pipe.len += 1;
        }
        Ok(count)
    }

    pub fn readiness<const N: usize>(
        &self,
        registry: &HandleTable<N>,
        owner: u64,
        handle: u64,
    ) -> Result<Readiness, StreamError> {
        let (slot, end) = self.locate(registry, owner, handle)?;
        let pipe = self.pipes[slot].as_ref().unwrap();
        Ok(if end == 0 {
            if pipe.len > 0 {
                Readiness::Ready
            } else if !pipe.ends[1].open {
                Readiness::Eof
            } else {
                Readiness::Pending
            }
        } else if !pipe.ends[0].open {
            Readiness::BrokenPeer
        } else if pipe.len < B {
            Readiness::Ready
        } else {
            Readiness::Pending
        })
    }

    /// Register before descheduling; polling rechecks level readiness, including
    /// changes made between registration and scheduler parking. Never replaces a wait.
    pub fn wait<const N: usize>(
        &mut self,
        registry: &HandleTable<N>,
        owner: u64,
        handle: u64,
    ) -> Result<WaitToken, StreamError> {
        let (slot, end) = self.locate(registry, owner, handle)?;
        let authority = &mut self.pipes[slot].as_mut().unwrap().ends[end];
        if authority.wait.is_some() {
            return Err(StreamError::Busy);
        }
        let request = self.next_request;
        self.next_request = request.checked_add(1).ok_or(StreamError::Exhausted)?;
        authority.wait = Some(request);
        Ok(WaitToken {
            handle,
            owner,
            request,
        })
    }

    pub fn poll<const N: usize>(
        &mut self,
        registry: &HandleTable<N>,
        token: WaitToken,
    ) -> Result<Readiness, StreamError> {
        let Ok((slot, end)) = self.locate(registry, token.owner, token.handle) else {
            return Ok(Readiness::Closed);
        };
        if self.pipes[slot].as_ref().unwrap().ends[end].wait != Some(token.request) {
            return Err(StreamError::InvalidWait);
        }
        let ready = self.readiness(registry, token.owner, token.handle)?;
        if ready != Readiness::Pending {
            self.pipes[slot].as_mut().unwrap().ends[end].wait = None;
        }
        Ok(ready)
    }

    /// On true, the caller completes exactly this request as canceled. No bytes
    /// have been consumed or produced by the readiness wait.
    pub fn cancel<const N: usize>(&mut self, registry: &HandleTable<N>, token: WaitToken) -> bool {
        let Ok((slot, end)) = self.locate(registry, token.owner, token.handle) else {
            return false;
        };
        let wait = &mut self.pipes[slot].as_mut().unwrap().ends[end].wait;
        if *wait != Some(token.request) {
            return false;
        }
        *wait = None;
        true
    }

    pub fn close<const N: usize>(
        &mut self,
        registry: &mut HandleTable<N>,
        owner: u64,
        handle: u64,
    ) -> Result<(), StreamError> {
        let (slot, end) = self.locate(registry, owner, handle)?;
        let removed = registry.unregister(handle, kind(end));
        debug_assert!(removed);
        let pipe = self.pipes[slot].as_mut().unwrap();
        pipe.ends[end].open = false;
        pipe.ends[end].wait = None;
        if end == 0 {
            pipe.bytes.fill(0);
            pipe.len = 0;
            pipe.head = 0;
        }
        if pipe.ends.iter().all(|end| !end.open) {
            self.pipes[slot] = None;
        }
        Ok(())
    }

    /// Exit/fault/kill hook: invoke before clearing this owner's registry. The
    /// peer keeps authority and observes drained EOF or BrokenPeer on its wait.
    pub fn close_owner<const N: usize>(&mut self, registry: &mut HandleTable<N>, owner: u64) {
        for slot in 0..P {
            for end in 0..2 {
                let handle = self.pipes[slot].as_ref().and_then(|pipe| {
                    let authority = pipe.ends[end];
                    (authority.open && authority.owner == owner).then_some(authority.handle)
                });
                if let Some(handle) = handle {
                    self.close(registry, owner, handle)
                        .expect("owner registry must remain consistent");
                }
            }
        }
    }

    pub fn live_streams(&self) -> usize {
        self.pipes.iter().flatten().count()
    }

    pub fn has_owner(&self, owner: u64) -> bool {
        self.pipes
            .iter()
            .flatten()
            .any(|pipe| pipe.ends.iter().any(|end| end.open && end.owner == owner))
    }

    pub fn owner_end_count(&self, owner: u64) -> usize {
        self.pipes
            .iter()
            .flatten()
            .flat_map(|pipe| pipe.ends.iter())
            .filter(|end| end.open && end.owner == owner)
            .count()
    }

    /// Validate pool-owned authority before the caller combines this count with
    /// other handle kinds to check its unified registry's exact total.
    pub fn owner_registry_is_consistent<const N: usize>(
        &self,
        registry: &HandleTable<N>,
        owner: u64,
    ) -> bool {
        self.pipes.iter().flatten().all(|pipe| {
            pipe.ends.iter().enumerate().all(|(index, end)| {
                !end.open || end.owner != owner || registry.allows(end.handle, kind(index), 1)
            })
        })
    }

    /// Preflight an exclusive endpoint move. Active waits must be completed or
    /// canceled first. Duplicate grants are rejected rather than aliased.
    pub fn validate_move<const R: usize, const W: usize>(
        &self,
        source: (u64, &HandleTable<R>),
        target: (u64, &HandleTable<W>),
        grants: &[(u64, HandleKind)],
    ) -> Result<(), StreamError> {
        if source.0 == target.0 {
            return Err(StreamError::InvalidOwner);
        }
        if grants.len() > target.1.remaining_capacity() {
            return Err(StreamError::Exhausted);
        }
        for (index, &(handle, expected)) in grants.iter().enumerate() {
            let (slot, end) = self.locate(source.1, source.0, handle)?;
            if kind(end) != expected
                || grants[..index].iter().any(|grant| grant.0 == handle)
                || target.1.contains(handle)
            {
                return Err(StreamError::InvalidHandle);
            }
            if self.pipes[slot].as_ref().unwrap().ends[end].wait.is_some() {
                return Err(StreamError::Busy);
            }
        }
        Ok(())
    }

    /// Move a batch atomically, retaining queued bytes and peer authority. The
    /// mutable pool/tables serialize validation and commit; no fallible step
    /// remains after preflight. No endpoint or identifier is allocated here.
    pub fn move_ends<const R: usize, const W: usize>(
        &mut self,
        source: (u64, &mut HandleTable<R>),
        target: (u64, &mut HandleTable<W>),
        grants: &[(u64, HandleKind)],
    ) -> Result<(), StreamError> {
        self.validate_move((source.0, source.1), (target.0, target.1), grants)?;
        for &(handle, expected) in grants {
            let (slot, end) = self.locate(source.1, source.0, handle).unwrap();
            assert!(target.1.register(handle, expected, 1));
            assert!(source.1.unregister(handle, expected));
            self.pipes[slot].as_mut().unwrap().ends[end].owner = target.0;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type Pool = StreamPool<2, 4>;
    type Registry = HandleTable<4>;

    fn pair() -> (Pool, Registry, Registry, u64, u64) {
        let mut pool = Pool::new();
        let mut reader = Registry::new();
        let mut writer = Registry::new();
        let (r, w) = pool.create((11, &mut reader), (22, &mut writer)).unwrap();
        (pool, reader, writer, r, w)
    }

    #[test]
    fn local_creation_is_atomic_bounded_and_reclaims_both_ends() {
        let mut pool = Pool::new();
        let mut narrow = HandleTable::<1>::new();
        assert_eq!(
            pool.create_local(11, &mut narrow),
            Err(StreamError::Exhausted)
        );
        assert!(narrow.is_empty());
        assert_eq!(pool.live_streams(), 0);
        assert_eq!(pool.owner_end_count(11), 0);

        let mut registry = Registry::new();
        let (read, write) = pool.create_local(11, &mut registry).unwrap();
        assert_eq!(pool.owner_end_count(11), 2);
        assert_eq!(pool.owner_end_count(22), 0);
        assert!(pool.owner_registry_is_consistent(&registry, 11));
        pool.write(&registry, 11, write, b"abc").unwrap();
        assert_eq!(pool.read(&registry, 11, read, &mut [0; 2]), Ok(2));
        let wait = pool.wait(&registry, 11, read).unwrap();
        pool.close_owner(&mut registry, 11);
        assert_eq!(pool.poll(&registry, wait), Ok(Readiness::Closed));
        assert_eq!(pool.owner_end_count(11), 0);
        assert_eq!(pool.live_streams(), 0);
        assert!(registry.is_empty());

        let (next_read, _) = pool.create_local(11, &mut registry).unwrap();
        assert_ne!(next_read, read);
        assert_eq!(
            pool.read(&registry, 11, read, &mut [0]),
            Err(StreamError::InvalidHandle)
        );
        pool.create_local(22, &mut registry).unwrap();
        assert_eq!(
            pool.create_local(11, &mut registry),
            Err(StreamError::Exhausted)
        );
        assert_eq!(registry.len(), 4);
        pool.close_owner(&mut registry, 11);
        pool.close_owner(&mut registry, 22);
        assert!(registry.is_empty());
        assert_eq!(pool.live_streams(), 0);
    }

    #[test]
    fn local_admission_collisions_zero_budgets_and_identifier_exhaustion_roll_back() {
        let mut pool = Pool::new();
        let mut registry = Registry::new();
        let first = (0xea << 56) | 1;
        assert!(registry.register(first + 1, HandleKind::File, 1));
        assert_eq!(
            pool.create_local(11, &mut registry),
            Err(StreamError::Exhausted)
        );
        assert_eq!(registry.len(), 1);
        assert!(!registry.contains(first));
        assert!(registry.allows(first + 1, HandleKind::File, 1));
        assert_eq!(pool.live_streams(), 0);
        registry.clear();
        pool.next_handle = (1u64 << 56) - 2;
        pool.create_local(11, &mut registry).unwrap();
        pool.close_owner(&mut registry, 11);
        assert_eq!(
            pool.create_local(11, &mut registry),
            Err(StreamError::Exhausted)
        );
        assert!(registry.is_empty());
        assert_eq!(
            StreamPool::<0, 4>::new().create_local(11, &mut registry),
            Err(StreamError::Exhausted)
        );
        assert_eq!(
            StreamPool::<1, 0>::new().create_local(11, &mut registry),
            Err(StreamError::Exhausted)
        );
        assert_eq!(pool.live_streams(), 0);
        assert!(registry.is_empty());
    }

    #[test]
    fn copy_failure_preserves_wrapped_prefix_and_eof_until_successful_scrub() {
        let (mut pool, reader, mut writer, r, w) = pair();
        pool.write(&writer, 22, w, b"abcd").unwrap();
        pool.read(&reader, 11, r, &mut [0; 3]).unwrap();
        pool.write(&writer, 22, w, b"efg").unwrap();
        pool.close_owner(&mut writer, 22);
        let snapshot = pool.pipes[0].as_ref().unwrap().bytes;
        assert_eq!(
            pool.read_copy(&reader, 11, r, 3, |bytes| {
                assert_eq!(bytes, b"def");
                false
            }),
            Err(StreamError::CopyFailed)
        );
        let pipe = pool.pipes[0].as_ref().unwrap();
        assert_eq!(pipe.bytes, snapshot);
        assert_eq!((pipe.head, pipe.len), (3, 4));
        assert_eq!(pool.readiness(&reader, 11, r), Ok(Readiness::Ready));
        assert_eq!(
            pool.read_copy(&reader, 11, r, 3, |bytes| {
                assert_eq!(bytes, b"def");
                true
            }),
            Ok(3)
        );
        assert_eq!(pool.pipes[0].as_ref().unwrap().bytes, [0, 0, b'g', 0]);
        assert_eq!(
            pool.read_copy(&reader, 11, r, 8, |bytes| {
                assert_eq!(bytes, b"g");
                false
            }),
            Err(StreamError::CopyFailed)
        );
        let mut output = [99; 4];
        assert_eq!(pool.read(&reader, 11, r, &mut output), Ok(1));
        assert_eq!(output, [b'g', 99, 99, 99]);
        assert_eq!(pool.pipes[0].as_ref().unwrap().bytes, [0; 4]);
        assert_eq!(pool.readiness(&reader, 11, r), Ok(Readiness::Eof));
        assert_eq!(
            pool.read_copy(&reader, 11, r, 8, |bytes| bytes.is_empty()),
            Ok(0)
        );
    }

    #[test]
    fn copy_authority_and_backpressure_are_checked_before_callback() {
        let (mut pool, mut reader, writer, r, w) = pair();
        assert_eq!(
            pool.read_copy(&reader, 11, r, 1, |_| panic!("empty live stream")),
            Err(StreamError::WouldBlock)
        );
        assert_eq!(
            pool.read_copy(&reader, 11, r, 0, |_| panic!("zero capacity")),
            Ok(0)
        );
        for (owner, handle) in [(22, r), (11, w), (11, 0)] {
            assert_eq!(
                pool.read_copy(&reader, owner, handle, 1, |_| panic!("denied authority")),
                Err(StreamError::InvalidHandle)
            );
        }
        assert!(reader.unregister(r, HandleKind::StreamRead));
        assert!(!pool.owner_registry_is_consistent(&reader, 11));
        assert!(reader.register(r, HandleKind::StreamRead, 0));
        assert!(!pool.owner_registry_is_consistent(&reader, 11));
        assert_eq!(
            pool.read_copy(&reader, 11, r, 1, |_| panic!("wrong rights")),
            Err(StreamError::InvalidHandle)
        );
        assert!(reader.unregister(r, HandleKind::StreamRead));
        assert!(reader.register(r, HandleKind::StreamRead, 1));
        assert!(pool.owner_registry_is_consistent(&reader, 11));
        assert!(pool.owner_registry_is_consistent(&writer, 22));
    }

    #[test]
    fn moves_and_creation_respect_attenuated_registry_capacity_atomically() {
        let (mut pool, mut reader, mut writer, r, w) = pair();
        let mut child = Registry::new();
        assert!(child.set_limit(1));
        assert!(child.register(1, HandleKind::File, 1));
        assert_eq!(
            pool.move_ends(
                (11, &mut reader),
                (33, &mut child),
                &[(r, HandleKind::StreamRead)]
            ),
            Err(StreamError::Exhausted)
        );
        assert!(reader.allows(r, HandleKind::StreamRead, 1));
        assert_eq!(
            pool.create((33, &mut child), (22, &mut writer)),
            Err(StreamError::Exhausted)
        );
        assert_eq!(pool.live_streams(), 1);
        assert!(child.unregister(1, HandleKind::File));
        pool.move_ends(
            (11, &mut reader),
            (33, &mut child),
            &[(r, HandleKind::StreamRead)],
        )
        .unwrap();
        assert!(!child.has_capacity());
        pool.write(&writer, 22, w, b"x").unwrap();
        let mut out = [0];
        assert_eq!(pool.read(&child, 33, r, &mut out), Ok(1));
        assert_eq!(out, *b"x");
        pool.close_owner(&mut child, 33);
        assert_eq!(child.remaining_capacity(), 1);
        pool.close_owner(&mut writer, 22);
        assert_eq!(pool.live_streams(), 0);
    }

    #[test]
    fn endpoint_moves_preserve_bytes_revoke_donor_and_close_old_wait_tokens() {
        let (mut pool, mut reader, mut writer, r, w) = pair();
        let mut child = Registry::new();
        let wait = pool.wait(&reader, 11, r).unwrap();
        assert!(pool.cancel(&reader, wait));
        pool.write(&writer, 22, w, b"abcd").unwrap();
        pool.move_ends(
            (11, &mut reader),
            (33, &mut child),
            &[(r, HandleKind::StreamRead)],
        )
        .unwrap();
        assert!(reader.is_empty());
        assert_eq!(pool.poll(&reader, wait), Ok(Readiness::Closed));
        assert_eq!(pool.poll(&child, wait), Ok(Readiness::Closed));
        assert!(!pool.cancel(&child, wait));
        let child_wait = pool.wait(&child, 33, r).unwrap();
        assert!(!pool.cancel(&child, wait));
        assert_eq!(pool.poll(&child, child_wait), Ok(Readiness::Ready));
        pool.move_ends(
            (33, &mut child),
            (11, &mut reader),
            &[(r, HandleKind::StreamRead)],
        )
        .unwrap();
        let new_wait = pool.wait(&reader, 11, r).unwrap();
        assert_eq!(pool.poll(&reader, wait), Err(StreamError::InvalidWait));
        assert!(!pool.cancel(&reader, wait));
        assert!(pool.cancel(&reader, new_wait));
        pool.move_ends(
            (11, &mut reader),
            (33, &mut child),
            &[(r, HandleKind::StreamRead)],
        )
        .unwrap();
        let mut out = [0; 4];
        assert_eq!(
            pool.read(&child, 11, r, &mut out),
            Err(StreamError::InvalidHandle)
        );
        assert_eq!(pool.read(&child, 33, r, &mut out), Ok(4));
        assert_eq!(&out, b"abcd");
        pool.close_owner(&mut child, 33);
        assert_eq!(
            pool.write(&writer, 22, w, b"x"),
            Err(StreamError::BrokenPeer)
        );
        pool.close_owner(&mut writer, 22);
        assert_eq!(pool.live_streams(), 0);
    }

    #[test]
    fn batch_move_exhaustion_collision_and_late_invalid_grants_leave_all_authority() {
        let (mut pool, mut reader, mut writer, r, w) = pair();
        let mut full = HandleTable::<0>::new();
        assert_eq!(
            pool.move_ends(
                (11, &mut reader),
                (33, &mut full),
                &[(r, HandleKind::StreamRead)]
            ),
            Err(StreamError::Exhausted)
        );
        let mut occupied = HandleTable::<1>::new();
        assert!(occupied.register(123, HandleKind::Console, 1));
        assert_eq!(
            pool.move_ends(
                (11, &mut reader),
                (33, &mut occupied),
                &[(r, HandleKind::StreamRead)]
            ),
            Err(StreamError::Exhausted)
        );
        assert_eq!(occupied.len(), 1);
        assert!(occupied.allows(123, HandleKind::Console, 1));
        let mut target = Registry::new();
        assert!(target.register(r, HandleKind::Console, 0));
        assert_eq!(
            pool.move_ends(
                (11, &mut reader),
                (33, &mut target),
                &[(r, HandleKind::StreamRead)]
            ),
            Err(StreamError::InvalidHandle)
        );
        assert_eq!(target.len(), 1);
        assert!(target.unregister(r, HandleKind::Console));
        for grants in [
            [(r, HandleKind::StreamRead), (w, HandleKind::StreamWrite)],
            [(r, HandleKind::StreamRead), (r, HandleKind::StreamRead)],
        ] {
            assert_eq!(
                pool.move_ends((11, &mut reader), (33, &mut target), &grants),
                Err(StreamError::InvalidHandle)
            );
            assert!(target.is_empty());
            assert_eq!(reader.len(), 1);
        }
        pool.write(&writer, 22, w, b"ok").unwrap();
        let mut bytes = [0; 2];
        assert_eq!(pool.read(&reader, 11, r, &mut bytes), Ok(2));
        assert_eq!(&bytes, b"ok");
        pool.close_owner(&mut reader, 11);
        pool.close_owner(&mut writer, 22);
        assert_eq!(pool.live_streams(), 0);
    }

    #[test]
    fn partial_io_wraparound_and_backpressure_preserve_exact_bytes() {
        let (mut pool, reader, writer, r, w) = pair();
        let mut out = [99; 8];
        assert_eq!(
            pool.read(&reader, 11, r, &mut out),
            Err(StreamError::WouldBlock)
        );
        assert_eq!(out, [99; 8]);
        assert_eq!(pool.write(&writer, 22, w, b"abcdef"), Ok(4));
        assert_eq!(
            pool.write(&writer, 22, w, b"x"),
            Err(StreamError::WouldBlock)
        );
        assert_eq!(pool.read(&reader, 11, r, &mut out[..2]), Ok(2));
        assert_eq!(&out[..2], b"ab");
        assert_eq!(pool.write(&writer, 22, w, b"efg"), Ok(2));
        assert_eq!(pool.read(&reader, 11, r, &mut out), Ok(4));
        assert_eq!(&out[..4], b"cdef");
        assert_eq!(&out[4..], &[99; 4]);
        assert_eq!(pool.write(&writer, 22, w, &[]), Ok(0));
        assert_eq!(pool.read(&reader, 11, r, &mut []), Ok(0));
    }

    #[test]
    fn waits_are_exact_one_shot_cancelable_and_recheck_readiness() {
        let (mut pool, reader, writer, r, w) = pair();
        let first = pool.wait(&reader, 11, r).unwrap();
        assert_eq!(pool.poll(&reader, first), Ok(Readiness::Pending));
        assert_eq!(pool.wait(&reader, 11, r), Err(StreamError::Busy));
        assert!(pool.cancel(&reader, first));
        assert!(!pool.cancel(&reader, first));
        let second = pool.wait(&reader, 11, r).unwrap();
        assert_ne!(first, second);
        assert_eq!(pool.poll(&reader, first), Err(StreamError::InvalidWait));
        assert!(!pool.cancel(&reader, first));
        pool.write(&writer, 22, w, b"1234").unwrap();
        assert_eq!(pool.poll(&reader, second), Ok(Readiness::Ready));
        assert_eq!(pool.poll(&reader, second), Err(StreamError::InvalidWait));
        let blocked = pool.wait(&writer, 22, w).unwrap();
        assert_eq!(pool.poll(&writer, blocked), Ok(Readiness::Pending));
        assert!(pool.cancel(&writer, blocked));
        assert_eq!(
            pool.write(&writer, 22, w, b"z"),
            Err(StreamError::WouldBlock)
        );
        let blocked = pool.wait(&writer, 22, w).unwrap();
        pool.read(&reader, 11, r, &mut [0; 1]).unwrap();
        assert_eq!(pool.poll(&writer, blocked), Ok(Readiness::Ready));
    }

    #[test]
    fn writer_death_drains_bytes_before_eof_and_wakes_empty_reader() {
        let (mut pool, mut reader, mut writer, r, w) = pair();
        pool.write(&writer, 22, w, b"abc").unwrap();
        pool.close_owner(&mut writer, 22);
        assert!(writer.is_empty());
        assert_eq!(pool.readiness(&reader, 11, r), Ok(Readiness::Ready));
        let mut out = [0; 4];
        assert_eq!(pool.read(&reader, 11, r, &mut out), Ok(3));
        assert_eq!(&out[..3], b"abc");
        let wait = pool.wait(&reader, 11, r).unwrap();
        assert_eq!(pool.poll(&reader, wait), Ok(Readiness::Eof));
        assert_eq!(pool.read(&reader, 11, r, &mut out), Ok(0));
        pool.close_owner(&mut reader, 11);
        assert_eq!(pool.live_streams(), 0);
        let (r, _) = pool.create((11, &mut reader), (22, &mut writer)).unwrap();
        let wait = pool.wait(&reader, 11, r).unwrap();
        pool.close_owner(&mut writer, 22);
        assert_eq!(pool.poll(&reader, wait), Ok(Readiness::Eof));
    }

    #[test]
    fn reader_death_wakes_full_writer_with_broken_peer_and_reclaims() {
        let (mut pool, mut reader, mut writer, r, w) = pair();
        pool.write(&writer, 22, w, b"abcd").unwrap();
        let wait = pool.wait(&writer, 22, w).unwrap();
        pool.close_owner(&mut reader, 11);
        assert!(reader.is_empty());
        assert_eq!(pool.poll(&writer, wait), Ok(Readiness::BrokenPeer));
        assert_eq!(
            pool.write(&writer, 22, w, b"a"),
            Err(StreamError::BrokenPeer)
        );
        assert_eq!(pool.pipes[0].as_ref().unwrap().bytes, [0; 4]);
        assert_eq!(
            pool.close(&mut reader, 11, r),
            Err(StreamError::InvalidHandle)
        );
        pool.close_owner(&mut writer, 22);
        assert!(writer.is_empty());
        assert_eq!(pool.live_streams(), 0);
    }

    #[test]
    fn close_while_blocked_retires_wait_and_reuse_never_revives_it() {
        let (mut pool, mut reader, mut writer, r, w) = pair();
        let read_wait = pool.wait(&reader, 11, r).unwrap();
        pool.write(&writer, 22, w, b"abcd").unwrap();
        let write_wait = pool.wait(&writer, 22, w).unwrap();
        pool.close(&mut reader, 11, r).unwrap();
        assert_eq!(pool.poll(&reader, read_wait), Ok(Readiness::Closed));
        pool.close(&mut writer, 22, w).unwrap();
        assert_eq!(pool.poll(&writer, write_wait), Ok(Readiness::Closed));
        assert!(!pool.cancel(&writer, write_wait));
        let (new_r, new_w) = pool.create((11, &mut reader), (22, &mut writer)).unwrap();
        assert_ne!(r, new_r);
        assert_ne!(w, new_w);
        assert_eq!(pool.poll(&reader, read_wait), Ok(Readiness::Closed));
        assert_eq!(
            pool.read(&reader, 11, r, &mut [0]),
            Err(StreamError::InvalidHandle)
        );
        assert_eq!(
            pool.read(&reader, 11, new_r, &mut [0]),
            Err(StreamError::WouldBlock)
        );
    }

    #[test]
    fn wrong_owner_registry_kind_rights_and_direction_fail_without_io() {
        let (mut pool, mut reader, writer, r, w) = pair();
        for (registry, owner, handle) in [
            (&reader, 12, r),
            (&writer, 11, r),
            (&reader, 11, r ^ 1),
            (&reader, 11, 0),
        ] {
            assert_eq!(
                pool.read(registry, owner, handle, &mut [0]),
                Err(StreamError::InvalidHandle)
            );
        }
        assert_eq!(
            pool.write(&reader, 11, r, b"a"),
            Err(StreamError::InvalidHandle)
        );
        assert_eq!(
            pool.read(&writer, 22, w, &mut [0]),
            Err(StreamError::InvalidHandle)
        );
        assert!(reader.unregister(r, HandleKind::StreamRead));
        for (kind, rights) in [
            (HandleKind::File, 1),
            (HandleKind::StreamWrite, 1),
            (HandleKind::StreamRead, 0),
        ] {
            assert!(reader.register(r, kind, rights));
            assert_eq!(pool.wait(&reader, 11, r), Err(StreamError::InvalidHandle));
            assert!(reader.unregister(r, kind));
        }
        assert!(reader.register(r, HandleKind::StreamRead, 1));
        assert_eq!(pool.readiness(&reader, 11, r), Ok(Readiness::Pending));
    }

    #[test]
    fn exhaustion_rolls_back_both_registries_and_never_wraps_identifiers() {
        let mut pool = Pool::new();
        let mut reader = Registry::new();
        let mut full = HandleTable::<0>::new();
        assert_eq!(
            pool.create((11, &mut reader), (22, &mut full)),
            Err(StreamError::Exhausted)
        );
        assert!(reader.is_empty());
        assert_eq!(
            pool.create((11, &mut full), (22, &mut reader)),
            Err(StreamError::Exhausted)
        );
        assert!(reader.is_empty());
        assert_eq!(pool.live_streams(), 0);
        let mut writer = Registry::new();
        assert_eq!(
            pool.create((11, &mut reader), (11, &mut writer)),
            Err(StreamError::InvalidOwner)
        );
        assert!(reader.is_empty() && writer.is_empty());
        pool.create((11, &mut reader), (22, &mut writer)).unwrap();
        pool.create((11, &mut reader), (22, &mut writer)).unwrap();
        let counts = (reader.len(), writer.len());
        assert_eq!(
            pool.create((11, &mut reader), (22, &mut writer)),
            Err(StreamError::Exhausted)
        );
        assert_eq!((reader.len(), writer.len()), counts);
        pool.close_owner(&mut reader, 11);
        pool.close_owner(&mut writer, 22);
        pool.next_handle = (1u64 << 56) - 2;
        let (r, _) = pool.create((11, &mut reader), (22, &mut writer)).unwrap();
        pool.next_request = u64::MAX;
        assert_eq!(pool.wait(&reader, 11, r), Err(StreamError::Exhausted));
        assert_eq!(pool.pipes[0].as_ref().unwrap().ends[0].wait, None);
        pool.close_owner(&mut reader, 11);
        pool.close_owner(&mut writer, 22);
        assert_eq!(
            pool.create((11, &mut reader), (22, &mut writer)),
            Err(StreamError::Exhausted)
        );
        assert!(reader.is_empty() && writer.is_empty());
        let mut zero = StreamPool::<1, 0>::new();
        assert_eq!(
            zero.create((11, &mut reader), (22, &mut writer)),
            Err(StreamError::Exhausted)
        );
        let mut zero = StreamPool::<0, 4>::new();
        assert_eq!(
            zero.create((11, &mut reader), (22, &mut writer)),
            Err(StreamError::Exhausted)
        );
    }

    #[test]
    fn repeated_transfer_larger_than_buffer_and_cleanup_is_lossless() {
        let (mut pool, mut reader, mut writer, mut r, mut w) = pair();
        for cycle in 0..64 {
            let input = core::array::from_fn::<_, 100, _>(|n| n as u8);
            let mut output = [0; 100];
            let (mut sent, mut received) = (0, 0);
            while received < input.len() {
                if sent < input.len() {
                    sent += pool.write(&writer, 22, w, &input[sent..]).unwrap();
                }
                let end = (received + 3).min(output.len());
                received += pool
                    .read(&reader, 11, r, &mut output[received..end])
                    .unwrap();
            }
            assert_eq!(sent, input.len());
            assert_eq!(output, input);
            pool.close_owner(&mut reader, 11);
            pool.close_owner(&mut writer, 22);
            assert_eq!(pool.live_streams(), 0);
            assert!(reader.is_empty() && writer.is_empty());
            if cycle < 63 {
                (r, w) = pool.create((11, &mut reader), (22, &mut writer)).unwrap();
            }
        }
    }
}
