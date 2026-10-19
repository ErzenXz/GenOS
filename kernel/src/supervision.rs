//! Bounded service-group lifecycle with an explicit serialized backend.
use crate::{
    process_handle::ProcessKey,
    restart::{Budget, Decision, Policy},
};

pub const SERVICE_CAPACITY: usize = 3;
pub const MEMBER_CAPACITY: u8 = 3;
pub const NAME_CAPACITY: usize = 24;

/// Supervisor-local bookkeeping, not authority or a cross-supervisor identifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ServiceId(u64);

/// Discovery snapshot. Resolve it again before use; it confers no endpoint or
/// process authority. Both fields remain private to prevent accidental PID use.
/// Like ServiceId, it is valid only within the issuing supervisor's lifetime;
/// separate supervisors may issue identical values. Never share their namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Instance {
    service: ServiceId,
    generation: u64,
}

impl Instance {
    pub fn service(self) -> ServiceId {
        self.service
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    Running,
    /// Any member's terminal outcome ends the whole group. Zero is clean stop;
    /// nonzero requests restart after the entire old group has been reclaimed.
    Exit(u8),
}

/// Trusted adapter contract: all calls are bounded and nonblocking. start owns
/// every partial allocation under the exact instance, admits at most `members`
/// fresh processes and returns success only after the whole group is ready.
/// It must never adopt existing processes, grant console/lifecycle authority,
/// or use the recovery shell's reserved process slot/resources. poll reports
/// the first member exit/fault. stop synchronously cancels requests, revokes
/// handles, kills/reaps all members and releases partial construction resources;
/// it is infallible, including after failed start. No callback may reenter this
/// supervisor. The running manager's proofs are in SERVICE_SUPERVISION.md;
/// another adapter must establish these obligations independently.
pub trait Backend {
    fn start(
        &mut self,
        owner: ProcessKey,
        name: &[u8],
        instance: Instance,
        members: u8,
    ) -> Result<(), u8>;
    fn poll(&mut self, instance: Instance) -> Progress;
    fn stop(&mut self, instance: Instance);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Waiting,
    Running,
    /// No restart is admitted now. The rolling window may admit one later.
    Exhausted,
    Stopped,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidOwner,
    InvalidName,
    InvalidPolicy,
    InvalidMembers,
    DuplicateName,
    Full,
    IdExhausted,
    UnknownService,
    ClockReversed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Event {
    pub service: ServiceId,
    pub state: State,
    pub status: Option<u8>,
}

struct Record {
    id: ServiceId,
    owner: ProcessKey,
    name: [u8; NAME_CAPACITY],
    name_len: usize,
    members: u8,
    budget: Budget,
    initial: bool,
    instance: Option<Instance>,
    state: State,
}

/// At most three optional groups and three reserved member slots in total.
/// Capacity is reserved even while stopped/backing off: a storm cannot consume
/// another registered group's allocation. Console resources are outside this
/// table. Serialized kernel callers authenticate the owner; ProcessKey alone is
/// not a userspace capability. Keep this table alive across owner/slot reuse.
pub struct Supervisor<B: Backend> {
    records: [Option<Record>; SERVICE_CAPACITY],
    backend: B,
    next_id: Option<u64>,
    next_instance: Option<u64>,
    cursor: usize,
    last_tick: Option<u64>,
}

impl<B: Backend> Supervisor<B> {
    pub fn new(backend: B) -> Self {
        Self {
            records: core::array::from_fn(|_| None),
            backend,
            next_id: Some(1),
            next_instance: Some(1),
            cursor: 0,
            last_tick: None,
        }
    }

    /// Trusted coordinator access for ordinary process dispatch. Callers must
    /// preserve the backend's group ownership and serialization invariants.
    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn is_empty(&self) -> bool {
        self.records.iter().all(Option::is_none)
    }

    /// Admission has no backend side effects. Names are private to the exact
    /// owner incarnation; two owners can register the same name independently.
    pub fn register(
        &mut self,
        owner: ProcessKey,
        name: &[u8],
        members: u8,
        policy: Policy,
    ) -> Result<ServiceId, Error> {
        if owner.incarnation == 0 {
            return Err(Error::InvalidOwner);
        }
        if name.is_empty()
            || name.len() > NAME_CAPACITY
            || !name
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        {
            return Err(Error::InvalidName);
        }
        if members == 0 || members > MEMBER_CAPACITY {
            return Err(Error::InvalidMembers);
        }
        let budget = Budget::new(policy).ok_or(Error::InvalidPolicy)?;
        if self
            .records
            .iter()
            .flatten()
            .any(|r| r.owner == owner && &r.name[..r.name_len] == name)
        {
            return Err(Error::DuplicateName);
        }
        let used: u8 = self.records.iter().flatten().map(|r| r.members).sum();
        if used + members > MEMBER_CAPACITY {
            return Err(Error::Full);
        }
        let slot = self
            .records
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Full)?;
        let id = ServiceId(self.next_id.ok_or(Error::IdExhausted)?);
        let mut bytes = [0; NAME_CAPACITY];
        bytes[..name.len()].copy_from_slice(name);
        self.next_id = id.0.checked_add(1);
        self.records[slot] = Some(Record {
            id,
            owner,
            name: bytes,
            name_len: name.len(),
            members,
            budget,
            initial: true,
            instance: None,
            state: State::Waiting,
        });
        Ok(id)
    }

    fn index(&self, owner: ProcessKey, id: ServiceId) -> Result<usize, Error> {
        self.records
            .iter()
            .position(|r| r.as_ref().is_some_and(|r| r.owner == owner && r.id == id))
            .ok_or(Error::UnknownService)
    }

    pub fn state(&self, owner: ProcessKey, id: ServiceId) -> Result<State, Error> {
        Ok(self.records[self.index(owner, id)?].as_ref().unwrap().state)
    }

    pub fn discover(&self, owner: ProcessKey, name: &[u8]) -> Option<Instance> {
        self.records
            .iter()
            .flatten()
            .find(|r| r.owner == owner && &r.name[..r.name_len] == name)?
            .instance
    }

    pub fn resolve(&self, owner: ProcessKey, instance: Instance) -> bool {
        self.records
            .iter()
            .flatten()
            .any(|r| r.owner == owner && r.instance == Some(instance))
    }

    /// Unpublish before cleanup. A failed member never leaves peers discoverable.
    fn stop_at(&mut self, index: usize) {
        let record = self.records[index].as_mut().unwrap();
        if let Some(instance) = record.instance.take() {
            self.backend.stop(instance);
        }
    }

    /// Explicit stop is permanent, even if a retry was pending or throttled.
    pub fn stop(&mut self, owner: ProcessKey, id: ServiceId) -> Result<(), Error> {
        let index = self.index(owner, id)?;
        self.stop_at(index);
        self.records[index].as_mut().unwrap().state = State::Stopped;
        Ok(())
    }

    pub fn remove(&mut self, owner: ProcessKey, id: ServiceId) -> Result<(), Error> {
        let index = self.index(owner, id)?;
        self.stop_at(index);
        self.records[index] = None;
        Ok(())
    }

    pub fn close_owner(&mut self, owner: ProcessKey) {
        for i in 0..SERVICE_CAPACITY {
            if self.records[i].as_ref().is_some_and(|r| r.owner == owner) {
                self.stop_at(i);
                self.records[i] = None;
            }
        }
    }

    /// Scan at most three records; perform at most one start or poll and its
    /// associated cleanup. Never wait/sleep or recursively retry. The runtime
    /// must yield to input/process dispatch between calls. Calls with reversed
    /// time perform no backend operation and preserve the entire table.
    pub fn step(&mut self, now: u64) -> Result<Option<Event>, Error> {
        if self.last_tick.is_some_and(|previous| now < previous) {
            return Err(Error::ClockReversed);
        }
        self.last_tick = Some(now);
        for _ in 0..SERVICE_CAPACITY {
            let index = self.cursor;
            self.cursor = (self.cursor + 1) % SERVICE_CAPACITY;
            let Some(record) = self.records[index].as_mut() else {
                continue;
            };
            if record.state == State::Stopped {
                continue;
            }
            if let Some(instance) = record.instance {
                if let Progress::Exit(status) = self.backend.poll(instance) {
                    record.instance = None;
                    self.backend.stop(instance);
                    record.state = if status == 0 {
                        State::Stopped
                    } else {
                        State::Waiting
                    };
                    return Ok(Some(Event {
                        service: record.id,
                        state: record.state,
                        status: Some(status),
                    }));
                }
                return Ok(None);
            }
            if !record.initial {
                match record.budget.reserve(now) {
                    Decision::Allowed => {}
                    Decision::Backoff { .. } => {
                        record.state = State::Waiting;
                        continue;
                    }
                    Decision::Exhausted => {
                        record.state = State::Exhausted;
                        continue;
                    }
                }
            }
            let Some(generation) = self.next_instance else {
                record.state = State::Stopped;
                return Err(Error::IdExhausted);
            };
            self.next_instance = generation.checked_add(1);
            record.initial = false;
            let instance = Instance {
                service: record.id,
                generation,
            };
            let status = self.backend.start(
                record.owner,
                &record.name[..record.name_len],
                instance,
                record.members,
            );
            if let Err(status) = status {
                // Failed construction belongs to the same exact cleanup path.
                self.backend.stop(instance);
                record.state = State::Waiting;
                return Ok(Some(Event {
                    service: record.id,
                    state: record.state,
                    status: Some(status),
                }));
            }
            record.instance = Some(instance);
            record.state = State::Running;
            return Ok(Some(Event {
                service: record.id,
                state: record.state,
                status: None,
            }));
        }
        Ok(None)
    }
}

impl<B: Backend> Drop for Supervisor<B> {
    fn drop(&mut self) {
        for i in 0..SERVICE_CAPACITY {
            if self.records[i].is_some() {
                self.stop_at(i);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        capability::{HandleKind, HandleTable},
        stream::StreamPool,
    };
    use std::{cell::RefCell, rc::Rc, vec::Vec};

    const OWNER: ProcessKey = ProcessKey {
        slot: 0,
        incarnation: 1,
    };
    const OTHER: ProcessKey = ProcessKey {
        slot: 1,
        incarnation: 2,
    };

    fn policy() -> Policy {
        Policy {
            max_restarts: 2,
            window: 100,
            initial_backoff: 10,
            max_backoff: 20,
        }
    }

    struct Group {
        instance: Instance,
        owners: [u64; 6],
        handles: [HandleTable<1>; 6],
        pairs: [Option<(u64, u64)>; 3],
    }

    struct Audit {
        pool: StreamPool<3, 8>,
        groups: [Option<Group>; 3],
        console: HandleTable<2>,
        starts: Vec<Instance>,
        stops: Vec<Instance>,
        polls: Vec<Instance>,
        fail_after: Option<usize>,
        exit: Option<(ServiceId, u8)>,
        next_owner: u64,
    }

    struct Adapter(Rc<RefCell<Audit>>);

    impl Backend for Adapter {
        fn start(
            &mut self,
            _: ProcessKey,
            _: &[u8],
            instance: Instance,
            members: u8,
        ) -> Result<(), u8> {
            let mut audit = self.0.borrow_mut();
            audit.starts.push(instance);
            let slot = audit.groups.iter().position(Option::is_none).unwrap();
            let mut group = Group {
                instance,
                owners: core::array::from_fn(|i| audit.next_owner + i as u64),
                handles: core::array::from_fn(|_| HandleTable::new()),
                pairs: [None; 3],
            };
            audit.next_owner += 6;
            let mut result = Ok(());
            for i in 0..usize::from(members) {
                if audit.fail_after == Some(i) {
                    result = Err(12);
                    break;
                }
                let (left, right) = group.handles.split_at_mut(2 * i + 1);
                let pair = audit
                    .pool
                    .create(
                        (group.owners[2 * i], &mut left[2 * i]),
                        (group.owners[2 * i + 1], &mut right[0]),
                    )
                    .unwrap();
                audit
                    .pool
                    .write(&right[0], group.owners[2 * i + 1], pair.1, b"ready")
                    .unwrap();
                group.pairs[i] = Some(pair);
            }
            if audit.fail_after == Some(usize::from(members)) {
                result = Err(12);
            }
            // Retain all partial state so the coordinator's failed-start stop
            // actually has to revoke real typed handles and pool resources.
            audit.groups[slot] = Some(group);
            result
        }

        fn poll(&mut self, instance: Instance) -> Progress {
            let mut audit = self.0.borrow_mut();
            audit.polls.push(instance);
            if let Some((id, status)) = audit.exit {
                if id == instance.service {
                    return Progress::Exit(status);
                }
            }
            Progress::Running
        }

        fn stop(&mut self, instance: Instance) {
            let mut audit = self.0.borrow_mut();
            assert!(!audit.stops.contains(&instance), "duplicate cleanup");
            audit.stops.push(instance);
            let slot = audit
                .groups
                .iter()
                .position(|g| g.as_ref().is_some_and(|g| g.instance == instance))
                .expect("cleanup exact constructed group");
            let mut group = audit.groups[slot].take().unwrap();
            for (registry, owner) in group.handles.iter_mut().zip(group.owners) {
                audit.pool.close_owner(registry, owner);
                assert!(registry.is_empty());
            }
        }
    }

    fn fixture() -> (Supervisor<Adapter>, Rc<RefCell<Audit>>) {
        let mut console = HandleTable::new();
        assert!(console.register(77, HandleKind::Console, 1));
        assert!(console.register(78, HandleKind::Lifecycle, 1));
        let audit = Rc::new(RefCell::new(Audit {
            pool: StreamPool::new(),
            groups: core::array::from_fn(|_| None),
            console,
            starts: Vec::new(),
            stops: Vec::new(),
            polls: Vec::new(),
            fail_after: None,
            exit: None,
            next_owner: 100,
        }));
        (Supervisor::new(Adapter(audit.clone())), audit)
    }

    fn clean(audit: &Audit) {
        assert!(audit.groups.iter().all(Option::is_none));
        assert_eq!(audit.pool.live_streams(), 0);
        assert_eq!(audit.starts.len(), audit.stops.len());
        assert!(audit.console.allows(77, HandleKind::Console, 1));
        assert!(audit.console.allows(78, HandleKind::Lifecycle, 1));
    }

    #[test]
    fn crash_storm_preserves_other_group_bytes_and_console_authority() {
        let (mut supervisor, audit) = fixture();
        let crash = supervisor.register(OWNER, b"crash", 1, policy()).unwrap();
        let stable = supervisor.register(OTHER, b"stable", 2, policy()).unwrap();
        supervisor.step(0).unwrap();
        let old = supervisor.discover(OWNER, b"crash").unwrap();
        supervisor.step(0).unwrap();
        let unrelated = supervisor.discover(OTHER, b"stable").unwrap();
        audit.borrow_mut().exit = Some((crash, 9));
        for tick in 0..100 {
            for _ in 0..4 {
                let before = audit.borrow().starts.len() + audit.borrow().polls.len();
                supervisor.step(tick).unwrap();
                let after = audit.borrow().starts.len() + audit.borrow().polls.len();
                assert!(after - before <= 1);
            }
            assert!(supervisor.resolve(OTHER, unrelated));
            assert_eq!(supervisor.state(OTHER, stable), Ok(State::Running));
            assert!(!supervisor.resolve(OWNER, old));
        }
        assert_eq!(supervisor.state(OWNER, crash), Ok(State::Exhausted));
        let mut audit_ref = audit.borrow_mut();
        assert_eq!(
            audit_ref
                .starts
                .iter()
                .filter(|i| i.service == crash)
                .count(),
            3
        );
        assert!(audit_ref.polls.contains(&unrelated));
        assert_eq!(audit_ref.pool.live_streams(), 2);
        let group = audit_ref
            .groups
            .iter_mut()
            .find_map(|g| {
                if g.as_ref().is_some_and(|g| g.instance == unrelated) {
                    g.take()
                } else {
                    None
                }
            })
            .unwrap();
        for i in 0..2 {
            let mut bytes = [0; 8];
            assert_eq!(
                audit_ref.pool.read(
                    &group.handles[2 * i],
                    group.owners[2 * i],
                    group.pairs[i].unwrap().0,
                    &mut bytes
                ),
                Ok(5)
            );
            assert_eq!(&bytes[..5], b"ready");
        }
        audit_ref.groups[0] = Some(group);
        drop(audit_ref);
        drop(supervisor);
        clean(&audit.borrow());
    }

    #[test]
    fn every_partial_group_construction_failure_reclaims_streams_and_spends_retry() {
        for failed in 0..=3 {
            let (mut supervisor, audit) = fixture();
            audit.borrow_mut().fail_after = Some(failed);
            let id = supervisor.register(OWNER, b"service", 3, policy()).unwrap();
            for (tick, count) in [(0, 1), (0, 2), (9, 2), (10, 3), (99, 3)] {
                supervisor.step(tick).unwrap();
                assert_eq!(audit.borrow().starts.len(), count);
                assert_eq!(supervisor.discover(OWNER, b"service"), None);
                clean(&audit.borrow());
            }
            assert_eq!(supervisor.state(OWNER, id), Ok(State::Exhausted));
            supervisor.step(100).unwrap(); // exact rolling-window expiration
            assert_eq!(audit.borrow().starts.len(), 4);
            supervisor.stop(OWNER, id).unwrap();
            for tick in 101..300 {
                supervisor.step(tick).unwrap();
            }
            assert_eq!(audit.borrow().starts.len(), 4);
            clean(&audit.borrow());
        }
    }

    #[test]
    fn discovery_scopes_exact_owner_and_rejects_stale_instances_after_restart_and_reuse() {
        let (mut supervisor, audit) = fixture();
        let id = supervisor.register(OWNER, b"same", 1, policy()).unwrap();
        supervisor.register(OTHER, b"same", 1, policy()).unwrap();
        supervisor.step(0).unwrap();
        let old = supervisor.discover(OWNER, b"same").unwrap();
        assert!(!supervisor.resolve(OTHER, old));
        let reused_owner = ProcessKey {
            incarnation: 2,
            ..OWNER
        };
        assert_eq!(supervisor.discover(reused_owner, b"same"), None);
        assert_eq!(
            supervisor.stop(reused_owner, id),
            Err(Error::UnknownService)
        );
        assert_eq!(supervisor.remove(OTHER, id), Err(Error::UnknownService));
        supervisor.step(0).unwrap();
        let other = supervisor.discover(OTHER, b"same").unwrap();
        audit.borrow_mut().exit = Some((id, 3));
        supervisor.step(1).unwrap();
        assert_eq!(supervisor.discover(OWNER, b"same"), None);
        assert!(!supervisor.resolve(OWNER, old));
        supervisor.step(1).unwrap(); // other poll
        supervisor.step(1).unwrap(); // replacement
        let fresh = supervisor.discover(OWNER, b"same").unwrap();
        assert_ne!(fresh, old);
        assert!(!supervisor.resolve(OWNER, old));
        supervisor.close_owner(reused_owner);
        assert!(supervisor.resolve(OWNER, fresh));
        supervisor.close_owner(OWNER);
        assert!(!supervisor.resolve(OWNER, fresh));
        assert!(supervisor.resolve(OTHER, other));
        let next = supervisor.register(OWNER, b"same", 1, policy()).unwrap();
        assert_ne!(id, next);
        assert_eq!(supervisor.stop(OWNER, id), Err(Error::UnknownService));
        drop(supervisor);
        clean(&audit.borrow());
    }

    #[test]
    fn clean_exit_explicit_stop_and_drop_cancel_without_restart_or_double_cleanup() {
        let (mut supervisor, audit) = fixture();
        let id = supervisor.register(OWNER, b"service", 3, policy()).unwrap();
        supervisor.step(0).unwrap();
        audit.borrow_mut().exit = Some((id, 0));
        assert_eq!(supervisor.step(1).unwrap().unwrap().status, Some(0));
        assert_eq!(supervisor.state(OWNER, id), Ok(State::Stopped));
        for tick in 2..120 {
            supervisor.step(tick).unwrap();
        }
        supervisor.stop(OWNER, id).unwrap();
        supervisor.stop(OWNER, id).unwrap();
        clean(&audit.borrow());
        supervisor.remove(OWNER, id).unwrap();
        let second = supervisor.register(OWNER, b"second", 3, policy()).unwrap();
        supervisor.step(120).unwrap();
        supervisor.stop(OWNER, second).unwrap();
        supervisor.step(1000).unwrap();
        assert_eq!(audit.borrow().starts.len(), 2);
        supervisor.remove(OWNER, second).unwrap();
        supervisor.register(OWNER, b"third", 3, policy()).unwrap();
        supervisor.step(1000).unwrap();
        drop(supervisor);
        clean(&audit.borrow());
    }

    #[test]
    fn running_remove_and_backoff_stop_withdraw_discovery_and_cancel_retries() {
        let (mut supervisor, audit) = fixture();
        let id = supervisor.register(OWNER, b"service", 3, policy()).unwrap();
        supervisor.step(0).unwrap();
        let removed = supervisor.discover(OWNER, b"service").unwrap();
        supervisor.remove(OWNER, id).unwrap();
        assert!(!supervisor.resolve(OWNER, removed));
        assert_eq!(supervisor.state(OWNER, id), Err(Error::UnknownService));
        clean(&audit.borrow());

        let id = supervisor.register(OWNER, b"service", 3, policy()).unwrap();
        audit.borrow_mut().exit = Some((id, 7));
        supervisor.step(0).unwrap(); // initial start
        supervisor.step(0).unwrap(); // first crash
        supervisor.step(0).unwrap(); // first replacement reserves a retry
        supervisor.step(0).unwrap(); // replacement crashes
        supervisor.step(1).unwrap(); // retry denied until tick 10
        assert_eq!(supervisor.state(OWNER, id), Ok(State::Waiting));
        assert_eq!(supervisor.discover(OWNER, b"service"), None);
        assert_eq!(audit.borrow().starts.len(), 3);
        supervisor.stop(OWNER, id).unwrap();
        for tick in 1..200 {
            supervisor.step(tick).unwrap();
        }
        assert_eq!(audit.borrow().starts.len(), 3);
        assert_eq!(supervisor.state(OWNER, id), Ok(State::Stopped));
        drop(supervisor);
        clean(&audit.borrow());
    }

    #[test]
    fn invalid_admission_and_reserved_capacity_never_start_or_evict_groups() {
        let (mut supervisor, audit) = fixture();
        for name in [b"".as_slice(), b"UPPER", b"a/b", b"a\0b", &[b'a'; 25]] {
            assert_eq!(
                supervisor.register(OWNER, name, 1, policy()),
                Err(Error::InvalidName)
            );
        }
        assert_eq!(
            supervisor.register(
                ProcessKey {
                    incarnation: 0,
                    ..OWNER
                },
                b"valid",
                1,
                policy()
            ),
            Err(Error::InvalidOwner)
        );
        for members in [0, 4, 255] {
            assert_eq!(
                supervisor.register(OWNER, b"valid", members, policy()),
                Err(Error::InvalidMembers)
            );
        }
        assert_eq!(
            supervisor.register(
                OWNER,
                b"valid",
                1,
                Policy {
                    window: 0,
                    ..policy()
                }
            ),
            Err(Error::InvalidPolicy)
        );
        let id = supervisor.register(OWNER, b"valid", 3, policy()).unwrap();
        assert_eq!(
            supervisor.register(OWNER, b"valid", 1, policy()),
            Err(Error::DuplicateName)
        );
        assert_eq!(
            supervisor.register(OTHER, b"other", 1, policy()),
            Err(Error::Full)
        );
        supervisor.stop(OWNER, id).unwrap(); // stopped reservations also count
        assert_eq!(
            supervisor.register(OTHER, b"other", 1, policy()),
            Err(Error::Full)
        );
        assert!(audit.borrow().starts.is_empty());
        supervisor.remove(OWNER, id).unwrap();
        for name in [b"one".as_slice(), b"two", b"three"] {
            supervisor.register(OWNER, name, 1, policy()).unwrap();
        }
        assert_eq!(
            supervisor.register(OWNER, b"four", 1, policy()),
            Err(Error::Full)
        );
        for _ in 0..3 {
            supervisor.step(0).unwrap();
        }
        assert_eq!(audit.borrow().starts.len(), 3);
        drop(supervisor);
        clean(&audit.borrow());
    }

    #[test]
    fn backward_time_and_identifier_exhaustion_preserve_live_authority() {
        let (mut supervisor, audit) = fixture();
        supervisor.next_id = Some(u64::MAX);
        let id = supervisor.register(OWNER, b"last", 1, policy()).unwrap();
        assert_eq!(
            supervisor.register(OWNER, b"extra", 1, policy()),
            Err(Error::IdExhausted)
        );
        supervisor.next_instance = Some(u64::MAX);
        supervisor.step(10).unwrap();
        let instance = supervisor.discover(OWNER, b"last").unwrap();
        assert_eq!(supervisor.step(9), Err(Error::ClockReversed));
        assert!(supervisor.resolve(OWNER, instance));
        assert!(audit.borrow().polls.is_empty());
        audit.borrow_mut().exit = Some((id, 5));
        supervisor.step(10).unwrap();
        assert_eq!(supervisor.step(10), Err(Error::IdExhausted));
        assert_eq!(supervisor.state(OWNER, id), Ok(State::Stopped));
        assert!(!supervisor.resolve(OWNER, instance));
        for _ in 0..100 {
            supervisor.step(u64::MAX).unwrap();
        }
        assert_eq!(audit.borrow().starts.len(), 1);
        clean(&audit.borrow());
    }
}
