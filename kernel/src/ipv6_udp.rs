//! One kernel-owned UDP transaction, driven by the same bounded frame pump as
//! ND. This is not a userspace socket ABI or a neighbor cache.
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

pub(super) struct Exchange {
    id: UdpRequest,
    pub(super) local: UdpEndpoint,
    pub(super) remote: UdpEndpoint,
    router: Address,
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
    /// and off-link GUA/ULA peers are routable without a general neighbor cache.
    /// Ephemeral ports are never reused during this Host's lifetime, including
    /// after cancellation, so a delayed old datagram cannot complete a new
    /// exchange. The fixed 16,384-port budget fails closed on exhaustion.
    pub fn start_udp(
        &mut self,
        remote: UdpEndpoint,
        bytes: &[u8],
        tick: u64,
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
        let source = self
            .select_source(remote.address, tick)
            .ok_or(UdpError::NoRoute)?;
        let route = self.route.ok_or(UdpError::NoRoute)?;
        if remote.address != route.router
            && (is_link_local(remote.address)
                || self
                    .address
                    .is_some_and(|a| remote.address[..8] == a.address[..8]))
        {
            return Err(UdpError::NoRoute);
        }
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
            router: route.router,
            mac: route.router_mac,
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
            && self.route.is_some_and(|r| {
                tick < r.router_until && r.router == exchange.router && r.router_mac == exchange.mac
            })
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
        let exchange = self.udp.as_mut()?;
        if exchange.result.is_some() {
            return None;
        }
        if !live {
            exchange.result = Some(false);
            return None;
        }
        if tick < exchange.deadline {
            return None;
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
        self.use_neighbor(tick);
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
