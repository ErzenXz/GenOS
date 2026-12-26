//! One resolved default-router entry. General address resolution and an
//! INCOMPLETE queue are outside this bounded host profile.
use super::*;

const DELAY_TICKS: u64 = 5 * TICKS_PER_SECOND;
const MAX_PROBES: u8 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NeighborState {
    Reachable,
    Stale,
    Delay,
    Probe,
}

pub(super) struct Neighbor {
    state: NeighborState,
    deadline: u64,
    probes: u8,
}

impl Neighbor {
    pub(super) fn new() -> Self {
        Self {
            state: NeighborState::Stale,
            deadline: 0,
            probes: 0,
        }
    }
}

impl Host {
    pub fn neighbor_state(&self) -> Option<NeighborState> {
        self.neighbor.as_ref().map(|n| n.state)
    }

    pub(super) fn neighbor_failed(&self, tick: u64) -> bool {
        self.neighbor.as_ref().is_some_and(|n| {
            n.state == NeighborState::Probe && n.probes == MAX_PROBES && tick >= n.deadline
        })
    }

    pub(super) fn lose_router(&mut self) {
        self.route = None;
        self.neighbor = None;
        // Losing routing does not cancel an independent address's DAD.
        if self.state != State::GlobalDad {
            self.state = State::RouterSolicitation;
            self.pending = true;
        }
        self.attempts = 0;
        self.echo_reply = false;
        self.echo_sent = false;
    }

    /// Receive and poll enforce the same expiry boundary, including during
    /// global DAD. A late advertisement cannot rescue an exhausted probe.
    pub(super) fn advance_lifetimes(&mut self, tick: u64) {
        for slot in &mut self.peers {
            if slot.is_some_and(|peer| {
                tick >= peer.until
                    || (!is_link_local(peer.address)
                        && !self
                            .prefixes
                            .iter()
                            .flatten()
                            .any(|(p, until)| tick < *until && peer.address[..8] == *p))
            }) {
                *slot = None;
            }
        }
        if self.address.is_some_and(|a| tick >= a.valid_until) {
            self.address = self.replacement.take().filter(|a| tick < a.valid_until);
            self.address_ready = false;
            self.echo_reply = false;
            self.echo_sent = false;
            self.state = if self.address.is_some() {
                State::GlobalDad
            } else {
                State::RouterSolicitation
            };
            self.pending = true;
            self.attempts = 0;
        }
        if self.route.is_some_and(|r| tick >= r.router_until) {
            self.lose_router();
        }
        if let Some(n) = self.neighbor.as_mut() {
            if tick >= n.deadline {
                match n.state {
                    NeighborState::Reachable => n.state = NeighborState::Stale,
                    NeighborState::Delay => {
                        n.state = NeighborState::Probe;
                        n.probes = 0;
                        n.deadline = tick;
                    }
                    NeighborState::Probe if n.probes == MAX_PROBES => self.lose_router(),
                    _ => {}
                }
            }
        }
        self.expire_udp(tick);
    }

    pub(super) fn use_neighbor(&mut self, tick: u64) {
        let Some(n) = self.neighbor.as_mut() else {
            return;
        };
        if n.state == NeighborState::Stale
            || (n.state == NeighborState::Reachable && tick >= n.deadline)
        {
            n.state = NeighborState::Delay;
            n.deadline = tick.saturating_add(DELAY_TICKS);
        }
    }

    pub(super) fn poll_neighbor(&mut self, tick: u64, output: &mut [u8]) -> Option<usize> {
        if matches!(self.state, State::LinkLocalDad | State::Duplicate) {
            return None;
        }
        let route = self.route?;
        let n = self.neighbor.as_mut()?;
        if n.state != NeighborState::Probe || tick < n.deadline {
            return None;
        }
        let mut ns = [0; 32];
        ns[0] = 135;
        ns[8..24].copy_from_slice(&route.router);
        ns[24..26].copy_from_slice(&[1, 1]);
        ns[26..].copy_from_slice(&self.mac);
        let len = write_icmp(
            output,
            self.mac,
            route.router_mac,
            self.link_local,
            route.router,
            255,
            &ns,
        )?;
        n.probes += 1;
        n.deadline = tick.saturating_add(self.retrans_ticks);
        Some(len)
    }

    pub(super) fn receive_neighbor(
        &mut self,
        packet: &Packet<'_>,
        target: Address,
        target_mac: Option<[u8; 6]>,
        tick: u64,
    ) {
        if !self.owns_address(packet.destination, tick) && packet.destination != ALL_NODES {
            return;
        }
        let Some(route) = self.route.as_mut() else {
            return;
        };
        if target != route.router
            || packet.source != route.router
            || (target_mac.is_none() && packet.source_mac != route.router_mac)
        {
            return;
        }
        let Some(n) = self.neighbor.as_mut() else {
            return;
        };
        let flags = packet.payload[4];
        let changed = target_mac.is_some_and(|mac| mac != route.router_mac);
        if changed && flags & 0x20 == 0 {
            if n.state == NeighborState::Reachable {
                n.state = NeighborState::Stale;
            }
            return;
        }
        if let Some(mac) = target_mac {
            route.router_mac = mac;
        }
        if flags & 0x40 != 0 {
            n.state = NeighborState::Reachable;
            n.deadline = tick.saturating_add(reachable_interval(self.reachable_ticks, self.random));
            n.probes = 0;
        } else if changed {
            n.state = NeighborState::Stale;
        }
        if flags & 0x80 == 0 {
            self.lose_router();
        }
        // An admitted UDP transaction pins its exact Ethernet next hop.
        self.expire_udp(tick);
    }
}
