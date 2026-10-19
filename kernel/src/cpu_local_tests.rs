//! Deterministic host schedules, with no claim about physical IRQ delivery.

use crate::{
    capability::HandleTable,
    context_slot::Error as ContextError,
    cpu_local::{CpuLocal, CpuScheduler},
    endpoint::{EndpointState, PendingReceive, QueueResult},
    execution_state::{Rejected, Scope},
    frame_grant::{Kind, Ledger, Owner},
    physmem::{FrameAllocator, PAGE_SIZE},
    tick_clock::Clock,
    tx_queue::{TxError, TxQueue},
};
use core::{ptr::NonNull, sync::atomic::Ordering};
use genos_abi::{MemoryRegion, MemoryRegionKind, UserChannelMessage};

fn frames() -> FrameAllocator<1> {
    let mut frames = FrameAllocator::new();
    assert!(frames.add_region(MemoryRegion {
        start: PAGE_SIZE,
        size: 2 * PAGE_SIZE,
        kind: MemoryRegionKind::Usable,
    }));
    frames
}

fn timer<P>(cpu: &CpuLocal<P>) {
    cpu.execution
        .try_irq(true, || {
            assert_eq!(
                cpu.execution.try_irq(true, || panic!("nested IRQ")),
                Err(Rejected::Context)
            );
            assert_eq!(
                cpu.execution
                    .try_with(Scope::Memory, true, || panic!("IRQ allocation")),
                Err(Rejected::Context)
            );
            cpu.execution
                .try_with(Scope::Clock, true, || {
                    cpu.interrupts.clock.try_with(Clock::hardware_tick).unwrap();
                })
                .unwrap();
            cpu.interrupts.ticks.fetch_add(1, Ordering::Relaxed);
        })
        .unwrap();
}

#[test]
fn delayed_timer_after_exhausted_allocation_preserves_frames_and_progress() {
    let cpu = CpuLocal::<u64>::new();
    let mut frames = frames();
    let mut ledger = Ledger::<2>::new();
    for _ in 0..16 {
        let grants = cpu
            .execution
            .try_with(Scope::Memory, true, || {
                // An interrupt with IF set is denied; delivery is modeled below,
                // after this masked scope retires, rather than executing it here.
                assert_eq!(
                    cpu.execution.try_irq(false, || panic!("unmasked entry")),
                    Err(Rejected::Mask)
                );
                let a = ledger
                    .allocate(Owner::KERNEL, Kind::Table, || frames.alloc_frame())
                    .unwrap();
                let b = ledger
                    .allocate(Owner::KERNEL, Kind::Table, || frames.alloc_frame())
                    .unwrap();
                assert_eq!(frames.alloc_frame(), None);
                assert!(ledger
                    .allocate(Owner::KERNEL, Kind::Table, || panic!(
                        "full ledger allocated"
                    ))
                    .is_none());
                [a, b]
            })
            .unwrap();
        timer(&cpu);
        for grant in grants {
            assert!(ledger.release(grant, |address| frames.free_frame(address)));
            assert!(!ledger.release(grant, |_| panic!("stale release")));
        }
        assert_eq!(frames.stats().live, 0);
        assert_eq!(frames.stats().free, 2);
    }
    assert_eq!(cpu.interrupts.clock.try_with(|clock| clock.ticks()), Ok(16));
    assert_eq!(cpu.interrupts.ticks.load(Ordering::Relaxed), 16);
    assert_eq!(frames.stats().allocations, frames.stats().releases);
}

#[test]
fn context_changes_deny_nested_ownership_and_retire_before_next_dispatch() {
    let cpu = CpuLocal::<u64>::new();
    cpu.paging.initialize(0x1000, 0x1000).unwrap();
    cpu.paging.seal_kernel(0x1000).unwrap();
    let mut schedule = CpuScheduler::<2>::new();
    let mut processes = [0u64; 2];
    for turn in 0..32 {
        let index = schedule.scan().next().unwrap();
        let pointer = NonNull::from(&mut processes[index]);
        // SAFETY: one synchronous host thread owns stationary process storage;
        // the owner is unused until publication ends. There is no assembly,
        // external IRQ delivery or other access to these process values.
        unsafe {
            cpu.current_process
                .run(pointer, || {
                    let root = 0x2000 + index as u64 * PAGE_SIZE;
                    cpu.paging.record_switch(root, root).unwrap();
                    assert_eq!(
                        cpu.current_process
                            .run(pointer, || panic!("nested publication")),
                        Err(ContextError::AlreadyActive)
                    );
                    cpu.current_process
                        .with_current(|process| {
                            *process += 1;
                            assert_eq!(
                                cpu.current_process
                                    .with_current(|_| panic!("nested borrow")),
                                Err(ContextError::ReentrantAccess)
                            );
                        })
                        .unwrap();
                    timer(&cpu);
                    cpu.paging.record_switch(0x1000, 0x1000).unwrap();
                })
                .unwrap();
            assert_eq!(
                cpu.current_process
                    .with_current::<()>(|_| panic!("retired process")),
                Ok(None)
            );
        }
        assert!(schedule.selected(index));
        assert!(schedule.wait_selected(index));
        assert_eq!(schedule.wait_scan().next(), Some(1 - index));
        assert_eq!(cpu.paging.active_root(), Some(0x1000));
        assert_eq!(processes.iter().sum::<u64>(), turn + 1);
    }
    assert_eq!(processes, [16, 16]);
    assert!(!schedule.selected(2));
    assert!(!schedule.wait_selected(2));
}

#[test]
fn delayed_delivery_after_receive_cancellation_cannot_reuse_stale_waiter() {
    let cpu = CpuLocal::<u64>::new();
    let mut endpoint = EndpointState::new(7);
    let mut handles = HandleTable::<20>::new();
    for cycle in 0..16 {
        let handle = endpoint.create(&mut handles).unwrap();
        let generation = endpoint.published_generation().unwrap();
        let pending = PendingReceive {
            handle,
            generation,
            address: 0x4000,
            length: genos_abi::USER_CHANNEL_MESSAGE_SIZE,
        };
        assert!(endpoint.park_receive(&handles, pending));
        for sender_pid in 1..=genos_abi::USER_ENDPOINT_QUEUE_CAPACITY as u64 {
            assert!(matches!(
                endpoint.enqueue(UserChannelMessage {
                    sender_pid,
                    value: cycle
                }),
                QueueResult::Queued(_)
            ));
        }
        assert_eq!(
            endpoint.enqueue(UserChannelMessage {
                sender_pid: 100,
                value: cycle
            }),
            QueueResult::Full
        );
        assert!(endpoint.close(&mut handles, handle).is_some());
        timer(&cpu);
        assert_eq!(endpoint.pending_receive(), None);
        assert_eq!(endpoint.pop_message(), None);
        assert_eq!(
            endpoint.enqueue(UserChannelMessage {
                sender_pid: 1,
                value: cycle
            }),
            QueueResult::Unpublished
        );
        let replacement = endpoint.create(&mut handles).unwrap();
        assert_ne!(replacement, handle);
        assert!(!endpoint.park_receive(&handles, pending));
        assert_eq!(endpoint.receive_generation(&handles, handle), None);
        assert!(endpoint.registry_is_consistent(&handles));
        endpoint.clear(&mut handles);
        assert!(endpoint.resources_are_revoked());
    }
    assert_eq!(cpu.interrupts.ticks.load(Ordering::Relaxed), 16);
}

#[test]
fn deferred_device_completion_retires_exact_pin_and_timeout_retains_ownership() {
    let cpu = CpuLocal::<u64>::new();
    let mut ledger = Ledger::<2>::new();
    let mut frames = frames();
    let device = ledger.new_owner().unwrap();
    let wrong_device = ledger.new_owner().unwrap();
    let mut queue = TxQueue::new();
    for _ in 0..16 {
        let grant = ledger
            .allocate(Owner::KERNEL, Kind::Buffer, || frames.alloc_frame())
            .unwrap();
        let pin = ledger.pin_device_buffer(grant, device).unwrap();
        let publication = queue.begin().unwrap();
        assert!(matches!(queue.begin(), Err(TxError::Busy)));
        assert!(!ledger.release(grant, |_| panic!("pinned release")));
        assert!(!ledger.retire_buffer_use(pin, wrong_device));
        cpu.execution
            .try_with(Scope::Network, false, || {
                timer(&cpu);
                // IRQ notification does not transfer descriptor or pin ownership.
                assert!(ledger.buffer_use_is_live(pin, device));
                assert!(matches!(queue.begin(), Err(TxError::Busy)));
            })
            .unwrap();
        queue.complete(publication.available_index, 0).unwrap();
        assert!(ledger.retire_buffer_use(pin, device));
        assert!(!ledger.retire_buffer_use(pin, device));
        assert!(ledger.release(grant, |address| frames.free_frame(address)));
        assert!(!ledger.is_live(grant));
        assert_eq!(frames.stats().live, 0);
    }
    let grant = ledger
        .allocate(Owner::KERNEL, Kind::Buffer, || frames.alloc_frame())
        .unwrap();
    let pin = ledger.pin_device_buffer(grant, device).unwrap();
    let publication = queue.begin().unwrap();
    queue.quarantine();
    timer(&cpu);
    assert_eq!(
        queue.complete(publication.available_index, 0),
        Err(TxError::Quarantined)
    );
    assert!(!ledger.release(grant, |_| panic!("timeout release")));
    assert!(ledger.buffer_use_is_live(pin, device));
    assert_eq!(frames.stats().live, 1);
    assert!(matches!(queue.begin(), Err(TxError::Quarantined)));
}

#[test]
fn records_and_scheduler_cursors_are_independent_and_unwind_releases_scopes() {
    let first = CpuLocal::<u64>::new();
    let second = CpuLocal::<u64>::new();
    first.paging.initialize(0x1000, 0x1000).unwrap();
    timer(&first);
    assert_eq!(second.paging.active_root(), None);
    assert_eq!(second.interrupts.ticks.load(Ordering::Relaxed), 0);
    assert_eq!(
        second.interrupts.clock.try_with(|clock| clock.ticks()),
        Ok(0)
    );
    let mut schedule = CpuScheduler::<3>::new();
    assert!(schedule.selected(1));
    assert_eq!(schedule.scan().next(), Some(2));
    assert_eq!(schedule.wait_scan().next(), Some(1));
    assert!(schedule.wait_selected(2));
    assert_eq!(schedule.wait_scan().next(), Some(0));
    assert_eq!(schedule.scan().next(), Some(2));
    assert!(!schedule.selected(usize::MAX));
    assert!(!schedule.wait_selected(3));
    assert_eq!(schedule.scan().next(), Some(2));
    assert_eq!(schedule.wait_scan().next(), Some(0));
    let mut empty = CpuScheduler::<0>::new();
    assert_eq!(empty.scan().next(), None);
    assert_eq!(empty.wait_scan().next(), None);
    assert!(!empty.selected(0));
    assert!(!empty.wait_selected(0));
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        first
            .execution
            .try_with(Scope::Network, false, || {
                first
                    .execution
                    .try_irq(true, || {
                        first
                            .execution
                            .try_with(Scope::Clock, true, || {
                                first
                                    .interrupts
                                    .clock
                                    .try_with(|_| panic!("scope unwind"))
                                    .unwrap();
                            })
                            .unwrap();
                    })
                    .unwrap();
            })
            .unwrap();
    }));
    assert!(panic.is_err());
    timer(&first);
    first
        .execution
        .try_with(Scope::Network, false, || ())
        .unwrap();
    assert_eq!(first.interrupts.ticks.load(Ordering::Relaxed), 2);
}
