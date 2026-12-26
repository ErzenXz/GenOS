//! Runtime state associated with one admitted CPU.
//!
//! The binary supplies the single BSP record. This grouping does not select a
//! CPU, enable AP entry, mask interrupts or relax the individual fields' access
//! contracts. In particular, emergency assembly cannot enter these adapters.

use core::sync::atomic::AtomicU64;

use crate::{
    context_slot::ContextSlot,
    cpu_paging::CpuPaging,
    execution_state::ExecutionState,
    scheduler::{RoundRobin, Scan},
    scoped_cell::ScopedCell,
    tick_clock::Clock,
};

pub struct CpuLocal<P> {
    pub current_process: ContextSlot<P>,
    pub paging: CpuPaging,
    pub execution: ExecutionState,
    pub interrupts: InterruptLocal,
}

impl<P> CpuLocal<P> {
    pub const fn new() -> Self {
        Self {
            current_process: ContextSlot::new(),
            paging: CpuPaging::new(),
            execution: ExecutionState::new(),
            interrupts: InterruptLocal::new(),
        }
    }
}

impl<P> Default for CpuLocal<P> {
    fn default() -> Self {
        Self::new()
    }
}

pub struct InterruptLocal {
    #[cfg(feature = "performance-metrics")]
    pub terminal: ScopedCell<crate::tick_clock::TerminalActivity>,
    #[cfg(feature = "performance-metrics")]
    pub spans: ScopedCell<crate::masked_span::Meter>,
    pub clock: ScopedCell<Clock>,
    pub ticks: AtomicU64,
    pub keyboard_irqs: AtomicU64,
    pub mouse_irqs: AtomicU64,
    pub network_irqs: AtomicU64,
    #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
    pub masked_work: crate::latency_budget::LatencyBudget,
    #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
    pub irq_work: crate::latency_budget::LatencyBudget,
    #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
    pub syscall_work: crate::latency_budget::LatencyBudget,
}

impl InterruptLocal {
    pub const fn new() -> Self {
        Self {
            #[cfg(feature = "performance-metrics")]
            terminal: ScopedCell::new(crate::tick_clock::TerminalActivity::new()),
            #[cfg(feature = "performance-metrics")]
            spans: ScopedCell::new(crate::masked_span::Meter::new()),
            clock: ScopedCell::new(Clock::new()),
            ticks: AtomicU64::new(0),
            keyboard_irqs: AtomicU64::new(0),
            mouse_irqs: AtomicU64::new(0),
            network_irqs: AtomicU64::new(0),
            #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
            masked_work: crate::latency_budget::LatencyBudget::new(),
            #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
            irq_work: crate::latency_budget::LatencyBudget::new(),
            #[cfg(any(feature = "validation-boot", feature = "performance-metrics"))]
            syscall_work: crate::latency_budget::LatencyBudget::new(),
        }
    }
}

impl Default for InterruptLocal {
    fn default() -> Self {
        Self::new()
    }
}

/// Scheduler companion owned by the CPU's process coordinator, rather than a
/// static reference to that coordinator's movable process array. Each manager
/// starts with fresh cursors. IRQs never borrow or advance scheduler policy.
pub struct CpuScheduler<const N: usize> {
    dispatch: RoundRobin<N>,
    wait: RoundRobin<N>,
}

impl<const N: usize> CpuScheduler<N> {
    pub const fn new() -> Self {
        Self {
            dispatch: RoundRobin::new(),
            wait: RoundRobin::new(),
        }
    }

    pub const fn scan(&self) -> Scan<N> {
        self.dispatch.scan()
    }

    pub fn selected(&mut self, index: usize) -> bool {
        self.dispatch.selected(index)
    }

    pub const fn wait_scan(&self) -> Scan<N> {
        self.wait.scan()
    }

    pub fn wait_selected(&mut self, index: usize) -> bool {
        self.wait.selected(index)
    }
}

impl<const N: usize> Default for CpuScheduler<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "cpu_local_tests.rs"]
mod tests;
