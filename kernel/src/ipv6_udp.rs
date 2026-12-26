//! One kernel-owned UDP transaction, driven by the same bounded frame pump as
//! ND. Socket admission can also resolve one on-link next hop at a time.
use super::*;

pub const UDP_CAPACITY: usize = 128;
const RETRY_TICKS: u64 = 25;
const ATTEMPTS: u8 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UdpEndpoint {
    pub address: Address,
    pub port: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UdpRequest(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UdpError {
    InvalidEndpoint,
    Capacity,
    Busy,
    NoRoute,
    StaleRequest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UdpProgress {
    Pending,
    Complete {
        bytes: [u8; UDP_CAPACITY],
        len: usize,
    },
    Failed,
}

#[derive(Clone, Copy)]
pub(super) struct Peer {
    pub(super) address: Address,
    mac: [u8; 6],
    pub(super) until: u64,
}

pub(super) struct Exchange {
    id: UdpRequest,
    pub(super) local: UdpEndpoint,
    pub(super) remote: UdpEndpoint,
    router: Option<Address>,
    probes: u8,
    pub(super) mac: [u8; 6],
    pub(super) bytes: [u8; UDP_CAPACITY],
    pub(super) len: usize,
    pub(super) attempts: u8,
    deadline: u64,
    pub(super) result: Option<bool>,
}

impl Host {
    /// Single-interface policy: prefer the non-deprecated SLAAC address for
    /// GUA/ULA destinations and use link-local only for link-local destinations.
    /// No IPv4-mapped, multicast, loopback or unspecified conversion is implied.
    pub fn select_source(&self, destination: Address, tick: u64) -> Option<Address> {
        let route = self.route?;
        if matches!(self.state, State::LinkLocalDad | State::Duplicate)
            || tick >= route.router_until
            || self.neighbor_failed(tick)
        {
            return None;
        }
        if is_link_local(destination) {
            Some(self.link_local)
        } else if destination[0] & 0xe0 == 0x20 || destination[0] & 0xfe == 0xfc {
            self.address
                .filter(|a| self.address_ready && tick < a.preferred_until && tick < a.valid_until)
                .map(|a| a.address)
        } else {
            None
        }
    }

    /// Admit a copied datagram. Only the discovered router's link-local address
    /// and off-link GUA/ULA peers are admitted by this immediate path.
    /// Ephemeral ports are never reused during this Host's lifetime, including
    /// after cancellation, so a delayed old datagram cannot complete a new
    /// exchange. The fixed 16,384-port budget fails closed on exhaustion.
    pub fn start_udp(
        &mut self,
        remote: UdpEndpoint,
        bytes: &[u8],
        tick: u64,
    ) -> Result<UdpRequest, UdpError> {
        self.admit_udp(remote, bytes, tick, false)
    }

    /// Socket admission also permits resolution. Keep start_udp's original
    /// router-only contract for callers requiring an immediate next hop.
    pub fn start_socket_udp(
        &mut self,
        remote: UdpEndpoint,
        bytes: &[u8],
        tick: u64,
    ) -> Result<UdpRequest, UdpError> {
        self.admit_udp(remote, bytes, tick, true)
    }

    fn admit_udp(
        &mut self,
        remote: UdpEndpoint,
        bytes: &[u8],
        tick: u64,
        resolve: bool,
    ) -> Result<UdpRequest, UdpError> {
        if self.udp.is_some() {
            return Err(UdpError::Busy);
        }
        if remote.port == 0 {
            return Err(UdpError::InvalidEndpoint);
        }
        if bytes.len() > UDP_CAPACITY || self.next_udp_request > 16_384 {
            return Err(UdpError::Capacity);
        }
        self.advance_lifetimes(tick);
        let dest = remote.address;
        if self.owns_address(dest, tick)
            || !udp_unicast(dest)
            || matches!(self.state, State::LinkLocalDad | State::Duplicate)
        {
            return Err(UdpError::NoRoute);
        }
        let direct = self.on_link(dest, tick) && !self.route.is_some_and(|r| r.router == dest);
        let (source, router, mac) = if direct {
            if !resolve {
                return Err(UdpError::NoRoute);
            }
            let source = if is_link_local(dest) {
                self.link_local
            } else {
                self.address
                    .filter(|a| {
                        self.address_ready && tick < a.preferred_until && tick < a.valid_until
                    })
                    .ok_or(UdpError::NoRoute)?
                    .address
            };
            let peer = self.peers.iter().flatten().find(|p| p.address == dest);
            if peer.is_none() && self.peers.iter().all(Option::is_some) {
                return Err(UdpError::Capacity);
            }
            (source, None, peer.map_or([0; 6], |p| p.mac))
        } else {
            let source = self.select_source(dest, tick).ok_or(UdpError::NoRoute)?;
            let route = self.route.ok_or(UdpError::NoRoute)?;
            (source, Some(route.router), route.router_mac)
        };
        let id = UdpRequest(self.next_udp_request);
        let local_port = 49_151 + self.next_udp_request as u16;
        let mut payload = [0; UDP_CAPACITY];
        payload[..bytes.len()].copy_from_slice(bytes);
        self.udp = Some(Exchange {
            id,
            local: UdpEndpoint {
                address: source,
                port: local_port,
            },
            remote,
            router,
            mac,
            probes: 0,
            bytes: payload,
            len: bytes.len(),
            attempts: 0,
            deadline: tick,
            result: None,
        });
        self.next_udp_request += 1;
        Ok(id)
    }

    /// Pending reads retain ownership; terminal reads release the slot and make
    /// this token stale. Oversized responses fail instead of truncating data.
    pub fn udp_progress(&mut self, id: UdpRequest) -> Result<UdpProgress, UdpError> {
        let exchange = self
            .udp
            .as_ref()
            .filter(|e| e.id == id)
            .ok_or(UdpError::StaleRequest)?;
        let Some(success) = exchange.result else {
            return Ok(UdpProgress::Pending);
        };
        let result = if success {
            UdpProgress::Complete {
                bytes: exchange.bytes,
                len: exchange.len,
            }
        } else {
            UdpProgress::Failed
        };
        self.udp = None;
        Ok(result)
    }

    pub fn cancel_udp(&mut self, id: UdpRequest) -> Result<(), UdpError> {
        if !self.udp.as_ref().is_some_and(|e| e.id == id) {
            return Err(UdpError::StaleRequest);
        }
        self.udp = None;
        Ok(())
    }

    pub(super) fn udp_route_live(&self, tick: u64) -> bool {
        let Some(exchange) = &self.udp else {
            return false;
        };
        self.owns_address(exchange.local.address, tick)
            && match exchange.router {
                Some(router) => self.route.is_some_and(|r| {
                    tick < r.router_until
                        && r.router == router
                        && r.router_mac == exchange.mac
                        && (router == exchange.remote.address
                            || !self.on_link(exchange.remote.address, tick))
                }),
                None => {
                    self.on_link(exchange.remote.address, tick)
                        && !self
                            .route
                            .is_some_and(|r| r.router == exchange.remote.address)
                        && !(exchange.mac == [0; 6]
                            && exchange.probes == 3
                            && tick >= exchange.deadline)
                }
            }
    }

    pub fn transmit_failed(&mut self) {
        if let Some(e) = self.udp.as_mut() {
            e.result.get_or_insert(false);
        }
    }

    pub(super) fn resolve_peer(
        &mut self,
        packet: &Packet<'_>,
        target: Address,
        option: Option<[u8; 6]>,
        tick: u64,
    ) {
        if packet.source != target
            || packet.source_mac == [0; 6]
            || option != Some(packet.source_mac)
            || !self.owns_address(packet.destination, tick)
        {
            return;
        }
        let mac = packet.source_mac;
        let flags = packet.payload[4];
        // The cache may already have expired. A live exchange still pins
        // its resolved MAC and must not retry after an override.
        if let Some(e) = self.udp.as_mut().filter(|e| {
            e.router.is_none()
                && e.remote.address == target
                && e.mac != [0; 6]
                && e.mac != mac
                && flags & 0x20 != 0
        }) {
            e.result.get_or_insert(false);
        }
        if let Some(slot) = self
            .peers
            .iter_mut()
            .find(|p| p.is_some_and(|p| p.address == target))
        {
            if slot.is_some_and(|p| p.mac != mac) && flags & 0x20 != 0 {
                *slot = None;
            }
            return;
        }
        let Some(e) = self.udp.as_mut() else {
            return;
        };
        if flags & 0x40 == 0
            || e.router.is_some()
            || e.result.is_some()
            || e.probes == 0
            || e.mac != [0; 6]
            || e.remote.address != target
            || e.local.address != packet.destination
        {
            return;
        }
        let Some(slot) = self.peers.iter_mut().find(|p| p.is_none()) else {
            return;
        };
        *slot = Some(Peer {
            address: target,
            mac,
            until: tick.saturating_add(reachable_interval(self.reachable_ticks, self.random)),
        });
        e.mac = mac;
        e.deadline = tick;
    }

    pub(super) fn expire_udp(&mut self, tick: u64) {
        let live = self.udp_route_live(tick);
        if let Some(exchange) = self.udp.as_mut() {
            if exchange.result.is_none()
                && (!live || (exchange.attempts == ATTEMPTS && tick >= exchange.deadline))
            {
                exchange.result = Some(false);
            }
        }
    }

    pub(super) fn poll_udp(&mut self, tick: u64, output: &mut [u8]) -> Option<usize> {
        let live = self.udp_route_live(tick);
        let path_limit = {
            let e = self.udp.as_ref()?;
            self.path_mtu(e.local.address, e.remote.address, e.mac, tick)
        };
        let exchange = self.udp.as_mut()?;
        if exchange.result.is_some() {
            return None;
        }
        if !live || exchange.len + 48 > usize::from(path_limit) {
            exchange.result = Some(false);
            return None;
        }
        if tick < exchange.deadline {
            return None;
        }
        if exchange.router.is_none() && exchange.mac == [0; 6] {
            let target = exchange.remote.address;
            let destination = solicited_node(target);
            let mut body = [0; 32];
            body[0] = 135;
            body[8..24].copy_from_slice(&target);
            body[24..26].copy_from_slice(&[1, 1]);
            body[26..].copy_from_slice(&self.mac);
            let len = write_icmp(
                output,
                self.mac,
                multicast_mac(destination),
                exchange.local.address,
                destination,
                255,
                &body,
            )?;
            exchange.probes += 1;
            exchange.deadline = tick.saturating_add(self.retrans_ticks);
            return Some(len);
        }
        if exchange.attempts == ATTEMPTS {
            exchange.result = Some(false);
            return None;
        }
        let len = write_udp(
            output,
            self.mac,
            exchange.mac,
            exchange.local,
            exchange.remote,
            &exchange.bytes[..exchange.len],
        )?;
        exchange.attempts += 1;
        exchange.deadline = tick.saturating_add(RETRY_TICKS);
        if exchange.router.is_some() {
            self.use_neighbor(tick);
        }
        Some(len)
    }

    pub(super) fn receive_udp(&mut self, packet: &Packet<'_>, tick: u64) {
        self.expire_udp(tick);
        if !self.udp_route_live(tick) {
            return;
        }
        let Some(exchange) = self.udp.as_mut() else {
            return;
        };
        if exchange.result.is_some()
            || exchange.attempts == 0
            || packet.source != exchange.remote.address
            || packet.destination != exchange.local.address
            || packet.source_mac != exchange.mac
            || packet.payload[..2] != exchange.remote.port.to_be_bytes()
            || packet.payload[2..4] != exchange.local.port.to_be_bytes()
        {
            return;
        }
        let bytes = &packet.payload[8..];
        if bytes.len() > UDP_CAPACITY {
            exchange.result = Some(false);
            return;
        }
        exchange.bytes.fill(0);
        exchange.bytes[..bytes.len()].copy_from_slice(bytes);
        exchange.len = bytes.len();
        exchange.result = Some(true);
    }
}

pub(super) fn write_udp(
    output: &mut [u8],
    source_mac: [u8; 6],
    destination_mac: [u8; 6],
    local: UdpEndpoint,
    remote: UdpEndpoint,
    bytes: &[u8],
) -> Option<usize> {
    let len = HEADER.checked_add(8)?.checked_add(bytes.len())?;
    if len > FRAME_CAPACITY || local.port == 0 || remote.port == 0 {
        return None;
    }
    let frame = output.get_mut(..len)?;
    frame.fill(0);
    frame[..6].copy_from_slice(&destination_mac);
    frame[6..12].copy_from_slice(&source_mac);
    frame[12..14].copy_from_slice(&[0x86, 0xdd]);
    frame[14] = 0x60;
    frame[18..20].copy_from_slice(&((8 + bytes.len()) as u16).to_be_bytes());
    frame[20] = 17;
    frame[21] = 64;
    frame[22..38].copy_from_slice(&local.address);
    frame[38..54].copy_from_slice(&remote.address);
    frame[54..56].copy_from_slice(&local.port.to_be_bytes());
    frame[56..58].copy_from_slice(&remote.port.to_be_bytes());
    frame[58..60].copy_from_slice(&((8 + bytes.len()) as u16).to_be_bytes());
    frame[62..].copy_from_slice(bytes);
    let checksum = transport_checksum(local.address, remote.address, 17, &frame[54..]);
    frame[60..62].copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
    Some(len)
}
