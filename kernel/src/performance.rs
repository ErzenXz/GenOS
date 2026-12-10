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
    let stats = crate::interrupts::stats();
    let (stack, streams, syns, buffered) = crate::network::performance_snapshot();
    let mut out = Report::empty();
    writeln!(
        out,
        "PERF_CLOCK ticks={} timer_irqs={} keyboard_irqs={} mouse_irqs={} network_irqs={}",
        stats.ticks,
        crate::interrupts::hardware_ticks(),
        stats.keyboard_irqs,
        stats.mouse_irqs,
        stats.network_irqs
    )?;
    writeln!(
        out,
        "PERF_MASKED samples={} max_tsc={} irq_samples={} irq_max_tsc={}",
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
    let (rx, tx) = crate::network_device::queue_high_water();
    writeln!(
        out,
        "PERF_QUEUE rx_batch_max={} tx_outstanding_max={}",
        rx, tx
    )?;
    Ok(out)
}
