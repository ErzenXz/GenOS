//! Read-only snapshots for the separately labeled measured release image.
//! No clock conversion: TCG TSC values are raw emulated cycles, not hardware time.
use core::fmt::Write;
use kernel::memory_report::Report;

pub fn report() -> Result<Report, core::fmt::Error> {
    let (masked, irq) = crate::arch::without_interrupts(|| {
        (
            crate::arch::masked_latency(false),
            crate::arch::irq_latency(false),
        )
    });
    let activity = crate::cpu::BSP
        .interrupts
        .terminal
        .try_with(|a| *a)
        .map_err(|_| core::fmt::Error)?;
    let stats = crate::interrupts::stats();
    let (stack, streams, syns, buffered) = crate::network::performance_snapshot();
    let mut out = Report::empty();
    writeln!(
        out,
        "PERF_CLOCK ticks={} timer_irqs={}\nPERF_DEVICE keyboard_irqs={} mouse_irqs={} network_irqs={}",
        stats.ticks,
        crate::interrupts::hardware_ticks(),
        stats.keyboard_irqs,
        stats.mouse_irqs,
        stats.network_irqs
    )?;
    writeln!(
        out,
        "PERF_MASKED samples={} max_tsc={}\nPERF_IRQ irq_samples={} irq_max_tsc={}",
        masked.0, masked.1, irq.0, irq.1
    )?;
    writeln!(
        out,
        "PERF_MEMORY stack_bytes={} reserved_dma_bytes={}",
        stack,
        crate::network_device::reserved_dma_bytes()
    )?;
    writeln!(
        out,
        "PERF_NET active_streams={} pending_syns={} max_buffered={} queue_capacity=8",
        streams, syns, buffered
    )?;
    writeln!(
        out,
        "PERF_IDLE polls={} wakes={}\nPERF_TIME poll={} total={}",
        activity.polls, activity.wakes, activity.poll_tsc, activity.total_tsc
    )?;
    let (rx, tx) = crate::network_device::queue_high_water();
    writeln!(
        out,
        "PERF_QUEUE rx_batch_max={} tx_outstanding_max={}",
        rx, tx
    )?;
    Ok(out)
}

// Called with IF clear only. No borrow crosses the transition or user dispatch.
// A missing edge invalidates the campaign instead of silently starting over.
fn transition(operation: impl FnOnce(&mut kernel::masked_span::Meter) -> bool) {
    if crate::cpu::BSP.interrupts.spans.try_with(operation) != Ok(true) {
        crate::serial::println("PERF_FAILED span_transition");
        crate::arch::halt_loop();
    }
}

pub fn enter(origin: kernel::masked_span::Origin, pre_cli: Option<u64>) {
    let now = crate::arch::timestamp_cycles();
    transition(|meter| meter.enter(origin, pre_cli, now));
}

pub fn leave(iret: bool) {
    transition(|meter| meter.leave(iret, crate::arch::timestamp_cycles()));
}

pub fn spans() -> Result<Report, core::fmt::Error> {
    crate::arch::without_interrupts(|| crate::cpu::BSP.interrupts.spans.try_with(|meter| *meter))
        .map_err(|_| core::fmt::Error)?
        .report()
}

/// Keep the original exclusion boundary and record all returning outcomes,
/// including early validation failures and already-masked callers.
pub fn masked_retirement<R>(operation: impl FnOnce() -> R) -> R {
    crate::arch::without_interrupts(|| {
        let start = crate::arch::timestamp_cycles();
        let result = operation();
        let end = crate::arch::timestamp_cycles();
        transition(|meter| meter.teardown(start, end));
        result
    })
}

// The terminal loop is the only writer. IRQs never access this cell.
pub fn finish_terminal_iteration(dispatched: bool, started: u64) {
    let elapsed = crate::arch::timestamp_cycles()
        .checked_sub(started)
        .expect("terminal clock regressed");
    crate::cpu::BSP
        .interrupts
        .terminal
        .try_with(|a| a.finish(dispatched, elapsed))
        .expect("terminal activity reentry");
}
