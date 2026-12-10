//! Non-waiting scope ordering for the single admitted BSP.
//!
//! Hardware adapters must establish actual IRQ masking and exactly one active
//! BSP. The supplied `masked` observation is checked, not established here.
//! This policy neither protects subsystem values nor provides SMP ownership.
//! Callbacks are synchronous and cannot switch contexts or change IF while a
//! scope is live. IRQ entry has its own rank set, so it can interrupt an ordinary
//! coordinator scope without inheriting that scope's ordering obligations.

use core::sync::atomic::{AtomicU16, Ordering};

const IRQ: u16 = 1 << 15;
const IRQ_SHIFT: u32 = 6;
const RANKS: u16 = 0b11_1111;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Scope {
    Process = 0,
    Network = 1,
    Storage = 2,
    Memory = 3,
    Input = 4,
    Clock = 5,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejected {
    Context,
    Mask,
    Order,
    Busy,
}

pub struct ExecutionState {
    state: AtomicU16,
}

impl ExecutionState {
    pub const fn new() -> Self {
        Self {
            state: AtomicU16::new(0),
        }
    }

    /// Observe the current ordinary IRQ scope without acquiring or waiting.
    /// Hardware entry and emergency exclusion remain the adapter's obligations.
    pub fn in_irq(&self) -> bool {
        self.state.load(Ordering::Acquire) & IRQ != 0
    }

    /// Admit only strictly increasing ranks within the current context.
    /// Failure never executes the callback or changes policy state. Acquisition
    /// makes one CAS attempt; contention is rejected rather than retried.
    pub fn try_with<R>(
        &self,
        scope: Scope,
        masked: bool,
        operation: impl FnOnce() -> R,
    ) -> Result<R, Rejected> {
        let previous = self.state.load(Ordering::Acquire);
        let in_irq = previous & IRQ != 0;
        if in_irq && !matches!(scope, Scope::Process | Scope::Input | Scope::Clock) {
            return Err(Rejected::Context);
        }
        if !masked
            && matches!(
                scope,
                Scope::Process | Scope::Memory | Scope::Input | Scope::Clock
            )
        {
            return Err(Rejected::Mask);
        }
        let shift = if in_irq { IRQ_SHIFT } else { 0 };
        let rank = scope as u32;
        let held = (previous >> shift) & RANKS;
        if held >> rank != 0 {
            return Err(Rejected::Order);
        }
        let bit = 1 << (rank + shift);
        self.state
            .compare_exchange(
                previous,
                previous | bit,
                Ordering::Acquire,
                Ordering::Relaxed,
            )
            .map_err(|_| Rejected::Busy)?;
        let _scope = Release {
            state: &self.state,
            bits: bit,
        };
        Ok(operation())
    }

    /// Enter an ordinary IRQ with IF already clear. Nested IRQ entry is denied;
    /// fatal/NMI entry remains governed by the separate assembly entry policy.
    pub fn try_irq<R>(&self, masked: bool, operation: impl FnOnce() -> R) -> Result<R, Rejected> {
        if !masked {
            return Err(Rejected::Mask);
        }
        let previous = self.state.load(Ordering::Acquire);
        if previous & IRQ != 0 {
            return Err(Rejected::Context);
        }
        self.state
            .compare_exchange(
                previous,
                previous | IRQ,
                Ordering::Acquire,
                Ordering::Relaxed,
            )
            .map_err(|_| Rejected::Busy)?;
        let _irq = Release {
            state: &self.state,
            bits: IRQ,
        };
        Ok(operation())
    }
}

impl Default for ExecutionState {
    fn default() -> Self {
        Self::new()
    }
}

struct Release<'a> {
    state: &'a AtomicU16,
    bits: u16,
}

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.state.fetch_and(!self.bits, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCOPES: [Scope; 6] = [
        Scope::Process,
        Scope::Network,
        Scope::Storage,
        Scope::Memory,
        Scope::Input,
        Scope::Clock,
    ];

    fn empty(state: &ExecutionState) {
        assert_eq!(state.state.load(Ordering::Relaxed), 0);
        assert!(!state.in_irq());
    }

    #[test]
    fn every_rank_pair_obeys_strict_order_and_cleans_up() {
        let state = ExecutionState::new();
        for outer in SCOPES {
            for inner in SCOPES {
                let mut called = false;
                assert_eq!(
                    state.try_with(outer, true, || {
                        let result = state.try_with(inner, true, || called = true);
                        if (inner as u32) > (outer as u32) {
                            assert_eq!(result, Ok(()));
                            assert!(called);
                        } else {
                            assert_eq!(result, Err(Rejected::Order));
                            assert!(!called);
                        }
                    }),
                    Ok(())
                );
                empty(&state);
            }
        }
    }

    #[test]
    fn full_rank_capacity_denies_reentry_without_losing_outer_scopes() {
        fn nest(state: &ExecutionState, depth: usize) {
            if depth == SCOPES.len() {
                for scope in SCOPES {
                    assert_eq!(
                        state.try_with(scope, true, || panic!("denied callback")),
                        Err(Rejected::Order)
                    );
                }
                assert_eq!(
                    state.try_irq(true, || {
                        assert!(state.in_irq());
                        assert_eq!(
                            state.try_with(Scope::Process, true, || {
                                state.try_with(Scope::Input, true, || {
                                    state.try_with(Scope::Clock, true, || {
                                        assert_eq!(
                                            state.state.load(Ordering::Relaxed),
                                            RANKS
                                                | IRQ
                                                | (1 << IRQ_SHIFT)
                                                | (1 << (IRQ_SHIFT + Scope::Input as u32))
                                                | (1 << (IRQ_SHIFT + Scope::Clock as u32))
                                        );
                                    })
                                })
                            }),
                            Ok(Ok(Ok(())))
                        );
                    }),
                    Ok(())
                );
                assert!(!state.in_irq());
                assert_eq!(state.state.load(Ordering::Relaxed), RANKS);
            } else {
                assert_eq!(
                    state.try_with(SCOPES[depth], true, || nest(state, depth + 1)),
                    Ok(())
                );
                assert_eq!(state.state.load(Ordering::Relaxed), (1 << depth) - 1);
            }
        }
        let state = ExecutionState::new();
        nest(&state, 0);
        empty(&state);
    }

    #[test]
    fn masking_policy_checks_every_scope_before_callback() {
        let state = ExecutionState::new();
        for scope in SCOPES {
            let mut called = false;
            let result = state.try_with(scope, false, || called = true);
            let allowed = matches!(scope, Scope::Network | Scope::Storage);
            assert_eq!(result, if allowed { Ok(()) } else { Err(Rejected::Mask) });
            assert_eq!(called, allowed);
            assert_eq!(state.try_with(scope, true, || 7), Ok(7));
            empty(&state);
        }
        assert_eq!(
            state.try_irq(false, || panic!("denied IRQ")),
            Err(Rejected::Mask)
        );
        empty(&state);
    }

    #[test]
    fn irq_has_independent_ranks_and_rejects_coordinators_and_memory() {
        let state = ExecutionState::new();
        for interrupted in SCOPES {
            assert_eq!(
                state.try_with(interrupted, true, || {
                    assert_eq!(
                        state.try_irq(true, || {
                            for denied in [Scope::Network, Scope::Storage, Scope::Memory] {
                                assert_eq!(
                                    state.try_with(denied, true, || panic!("denied IRQ scope")),
                                    Err(Rejected::Context)
                                );
                            }
                            assert_eq!(
                                state.try_with(Scope::Process, true, || {
                                    for denied in [Scope::Network, Scope::Storage, Scope::Memory] {
                                        assert_eq!(
                                            state.try_with(denied, true, || panic!(
                                                "IRQ process escape"
                                            )),
                                            Err(Rejected::Context)
                                        );
                                    }
                                    assert_eq!(
                                        state.try_with(Scope::Input, true, || {
                                            assert_eq!(
                                                state.try_with(Scope::Clock, true, || 9),
                                                Ok(9)
                                            );
                                        }),
                                        Ok(())
                                    );
                                }),
                                Ok(())
                            );
                            assert_eq!(
                                state.try_with(Scope::Clock, true, || {
                                    for lower in [Scope::Process, Scope::Input] {
                                        assert_eq!(
                                            state.try_with(lower, true, || panic!(
                                                "inverse IRQ rank"
                                            )),
                                            Err(Rejected::Order)
                                        );
                                    }
                                }),
                                Ok(())
                            );
                        }),
                        Ok(())
                    );
                    // IRQ cleanup must preserve the interrupted scope's bit.
                    assert_eq!(state.state.load(Ordering::Relaxed), 1 << interrupted as u32);
                }),
                Ok(())
            );
            empty(&state);
        }
    }

    #[test]
    fn irq_rejects_nested_entry_repeated_rank_and_unmasked_scope() {
        let state = ExecutionState::new();
        assert_eq!(
            state.try_irq(true, || {
                assert!(state.in_irq());
                assert_eq!(
                    state.try_irq(true, || panic!("nested IRQ")),
                    Err(Rejected::Context)
                );
                assert!(state.in_irq());
                for scope in [Scope::Process, Scope::Input, Scope::Clock] {
                    assert_eq!(
                        state.try_with(scope, false, || panic!("unmasked IRQ scope")),
                        Err(Rejected::Mask)
                    );
                    assert_eq!(
                        state.try_with(scope, true, || {
                            assert_eq!(
                                state.try_with(scope, true, || panic!("repeated IRQ rank")),
                                Err(Rejected::Order)
                            );
                        }),
                        Ok(())
                    );
                }
            }),
            Ok(())
        );
        empty(&state);
    }

    #[test]
    fn unwind_releases_irq_and_scopes_preserving_interrupted_owner() {
        let state = ExecutionState::new();
        assert_eq!(
            state.try_with(Scope::Storage, true, || {
                let result = std::panic::catch_unwind(|| {
                    let _ = state.try_irq(true, || {
                        let _ = state.try_with(Scope::Process, true, || {
                            let _ = state.try_with(Scope::Input, true, || {
                                let _ = state.try_with(Scope::Clock, true, || panic!("unwind"));
                            });
                        });
                    });
                });
                assert!(result.is_err());
                assert_eq!(
                    state.state.load(Ordering::Relaxed),
                    1 << Scope::Storage as u32
                );
                assert_eq!(state.try_with(Scope::Memory, true, || 3), Ok(3));
            }),
            Ok(())
        );
        empty(&state);
        assert!(std::panic::catch_unwind(|| {
            let _ = state.try_with(Scope::Network, false, || panic!("coordinator unwind"));
        })
        .is_err());
        empty(&state);
    }

    #[test]
    fn repeated_scopes_and_irq_entries_leave_no_residual_state() {
        let state = ExecutionState::default();
        for _ in 0..1024 {
            for scope in SCOPES {
                assert_eq!(state.try_with(scope, true, || ()), Ok(()));
            }
            assert_eq!(
                state.try_irq(true, || state.try_with(Scope::Clock, true, || ())),
                Ok(Ok(()))
            );
            empty(&state);
        }
    }
}
