use kernel::scoped_cell::ScopedCell;

use genos_abi::UserNetworkConfig;
use kernel::{
    dhcp::{parse as parse_dhcp, DhcpConfig},
    ipv6,
    net::{self, parse_ipv4_frame, parse_tcp, parse_udp},
    socket::{SocketOwner, TcpServerPeer},
};

use crate::{
    network_device::{NetworkDevice, PacketBuffer, PacketOwner, MAX_FRAME},
    serial,
};

#[cfg(test)]
#[path = "network_active_tests.rs"]
mod active_tests;
#[cfg(test)]
#[path = "network_close_tests.rs"]
mod close_tests;
#[cfg(test)]
#[path = "network_ipv6_tests.rs"]
mod ipv6_tests;
#[cfg(test)]
#[path = "network_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "network_timing_tests.rs"]
mod timing_tests;

const POLL_LIMIT: usize = 800_000;
const RETRIES: usize = 3;
const ASYNC_UDP_RETRY_TICKS: u64 = 25;
const ASYNC_UDP_RX_POLLS_PER_TICK: usize = 4_096;
const ASYNC_UDP_BUFFER_CAPACITY: usize = genos_abi::USER_SOCKET_BUFFER_CAPACITY as usize;
const ASYNC_TCP_RETRY_TICKS: u64 = 25;
const ASYNC_TCP_RX_POLLS_PER_TICK: usize = 4_096;
const ASYNC_TCP_BUFFER_CAPACITY: usize = genos_abi::USER_SOCKET_BUFFER_CAPACITY as usize;
const PASSIVE_TCP_RETRY_TICKS: u64 = 25;
const PASSIVE_TCP_RX_POLLS_PER_TICK: usize = 4_096;
const PASSIVE_TCP_STREAM_IDLE_TICKS: u64 = 200;
const PASSIVE_TCP_STREAM_BUFFER_CAPACITY: usize = genos_abi::USER_SOCKET_BUFFER_CAPACITY as usize;
const PASSIVE_TCP_MSS: usize = PASSIVE_TCP_STREAM_BUFFER_CAPACITY;
const PASSIVE_TCP_INITIAL_CWND: usize = PASSIVE_TCP_MSS * 2;
const PASSIVE_TCP_MAX_CWND: usize = PASSIVE_TCP_MSS * 8;
const PASSIVE_TCP_REORDER_SLOTS: usize = 1;
const PASSIVE_TCP_RECEIVE_CAPACITY: usize =
    PASSIVE_TCP_STREAM_BUFFER_CAPACITY * (1 + PASSIVE_TCP_REORDER_SLOTS);
const PASSIVE_TCP_PER_OWNER_BUDGET: usize = 2;
const PASSIVE_TCP_OWNER_RX_PER_TICK: usize = 8;
const ASYNC_RX_FRAME_BUDGET: usize = 8;
pub const PASSIVE_TCP_HANDSHAKE_SLOTS: usize = 4;
pub const PASSIVE_TCP_STREAM_SLOTS: usize = 4;

#[derive(Clone, Copy)]
enum AsyncUdpPhase {
    Resolve,
    Response { mac: [u8; 6] },
}

#[derive(Clone, Copy)]
struct AsyncUdpOperation {
    target: [u8; 4],
    next_hop: [u8; 4],
    remote_port: u16,
    local_port: u16,
    request: [u8; ASYNC_UDP_BUFFER_CAPACITY],
    request_len: usize,
    phase: AsyncUdpPhase,
    attempts: usize,
    deadline: u64,
}

/// Echo packets carry a never-reused (within this boot) 32-bit identifier/sequence.
/// Admission stops at exhaustion rather than letting delayed replies match reuse.
#[derive(Clone, Copy)]
struct AsyncIcmpOperation {
    target: [u8; 4],
    next_hop: [u8; 4],
    tag: u32,
    request: [u8; ASYNC_UDP_BUFFER_CAPACITY],
    request_len: usize,
    phase: AsyncUdpPhase,
    attempts: usize,
    deadline: u64,
}

pub enum AsyncUdpProgress {
    Idle,
    Pending,
    Complete {
        bytes: [u8; ASYNC_UDP_BUFFER_CAPACITY],
        len: usize,
    },
    Failed,
}

#[derive(Clone, Copy)]
enum AsyncTcpPhase {
    Resolve,
    Syn {
        mac: [u8; 6],
    },
    Response {
        mac: [u8; 6],
        local_seq: u32,
        remote_seq: u32,
        bytes: [u8; ASYNC_TCP_BUFFER_CAPACITY],
        len: usize,
    },
}

#[derive(Clone, Copy)]
struct AsyncTcpOperation {
    target: [u8; 4],
    next_hop: [u8; 4],
    remote_port: u16,
    local_port: u16,
    rtt: kernel::tcp_timing::RtoEstimator,
    sent_at: u64,
    response: ResponseMap,
    flight: RequestFlight,
    probe_due: u64,
    probe_interval: u64,
    awaiting_probe: bool,
    ambiguous: bool,
    request_acked: bool,
    crossed_next: Option<u32>,
    initial_seq: u32,
    request: [u8; ASYNC_TCP_BUFFER_CAPACITY],
    request_len: usize,
    phase: AsyncTcpPhase,
    attempts: usize,
    deadline: u64,
    challenge_ack_tick: Option<u64>,
}

// Response storage is never shifted or consumed until transaction completion.
// One bit per destination byte preserves the first arrival across overlapping
// retransmissions, with a separate ordered FIN position at the right edge.
#[derive(Clone, Copy)]
struct ResponseMap {
    present: [u8; ASYNC_TCP_BUFFER_CAPACITY.div_ceil(8)],
    fin: Option<usize>,
}

impl ResponseMap {
    fn new() -> Self {
        Self {
            present: [0; ASYNC_TCP_BUFFER_CAPACITY.div_ceil(8)],
            fin: None,
        }
    }

    fn contains(&self, index: usize) -> bool {
        self.present[index / 8] & (1 << (index % 8)) != 0
    }

    fn accept(
        &mut self,
        packet: &TcpOwned,
        next: u32,
        bytes: &mut [u8; ASYNC_TCP_BUFFER_CAPACITY],
        len: &mut usize,
    ) -> Option<bool> {
        let offset = i64::from(packet.sequence.wrapping_sub(next) as i32);
        let start = *len as i64 + offset;
        let end = start + packet.len as i64;
        if end < *len as i64 || start > bytes.len() as i64 {
            return Some(false);
        }
        // A contiguous oversized response is an explicit failure. Never
        // acknowledge a discarded suffix or move FIN to a clipped position.
        if end > bytes.len() as i64 {
            return (offset > 0).then_some(false);
        }
        let end = end as usize;
        if packet.flags & 1 != 0
            && self.fin.is_none()
            && !(end..bytes.len()).any(|i| self.contains(i))
        {
            self.fin = Some(end);
        }
        let limit = end.min(self.fin.unwrap_or(bytes.len()));
        let first = start.max(*len as i64) as usize;
        for (index, byte) in bytes.iter_mut().enumerate().take(limit).skip(first) {
            if !self.contains(index) {
                *byte = packet.payload[(index as i64 - start) as usize];
                self.present[index / 8] |= 1 << (index % 8);
            }
        }
        while *len < bytes.len() && self.contains(*len) {
            *len += 1;
        }
        Some(self.fin == Some(*len))
    }
}

// Active requests share an immutable transmitted prefix. Offsets never exceed
// the immutable request, even when ISS wraps or a probe publishes one byte.
#[derive(Clone, Copy)]
struct RequestFlight {
    acked: usize,
    sent: usize,
    window: usize,
    mss: usize,
}

impl RequestFlight {
    fn new() -> Self {
        Self {
            acked: 0,
            sent: 0,
            window: 0,
            mss: 536,
        }
    }

    fn open(&mut self, packet: &TcpOwned) {
        self.window = usize::from(packet.window);
        if let Some(mss) = packet.mss {
            self.mss = usize::from(mss).clamp(1, 1380);
        }
    }

    fn acknowledge(&mut self, first: u32, packet: &TcpOwned) -> bool {
        let offset = packet.acknowledgment.wrapping_sub(first) as usize;
        if !(self.acked..=self.sent).contains(&offset) {
            return false;
        }
        self.acked = offset;
        self.window = usize::from(packet.window);
        true
    }

    fn range(&self, len: usize) -> core::ops::Range<usize> {
        let limit = if self.sent > self.acked {
            self.sent
        } else {
            len
        };
        self.acked..limit.min(self.acked + self.window.max(1).min(self.mss))
    }
}

impl AsyncTcpOperation {
    fn persist(&mut self, tick: u64) {
        self.probe_interval = self.rtt.rto_ticks();
        self.probe_due = tick.saturating_add(self.probe_interval);
        self.deadline = self.probe_due.saturating_add(PASSIVE_TCP_STREAM_IDLE_TICKS);
        self.awaiting_probe = false;
    }

    fn accept_request_ack(&mut self, packet: &TcpOwned, tick: u64) {
        let old = self.flight;
        if !self
            .flight
            .acknowledge(self.initial_seq.wrapping_add(1), packet)
        {
            return;
        }
        let drained = self.flight.acked == self.flight.sent;
        if drained && old.acked != self.flight.acked {
            if self.attempts == 1 && !self.ambiguous {
                self.rtt.sample(tick.saturating_sub(self.sent_at));
            }
            self.request_acked = self.flight.acked == self.request_len;
            self.attempts = 0;
            self.ambiguous = false;
            self.deadline = tick.saturating_add(PASSIVE_TCP_STREAM_IDLE_TICKS);
        }
        if self.request_acked {
            return;
        }
        if self.flight.window == 0 {
            if old.window != 0 {
                self.persist(tick);
            } else if self.awaiting_probe {
                self.deadline = self.probe_due.saturating_add(PASSIVE_TCP_STREAM_IDLE_TICKS);
                self.awaiting_probe = false;
            } else if drained && old.acked != self.flight.acked {
                self.deadline = self.probe_due.saturating_add(PASSIVE_TCP_STREAM_IDLE_TICKS);
            }
        } else if old.window == 0 || old.acked != self.flight.acked {
            self.awaiting_probe = false;
            self.deadline = tick.saturating_add(self.rtt.rto_ticks());
        }
    }
}

pub enum AsyncTcpProgress {
    Idle,
    Pending,
    Complete {
        bytes: [u8; ASYNC_TCP_BUFFER_CAPACITY],
        len: usize,
    },
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PassiveTcpSyn {
    mss: usize,
    pub target: u32,
    pub remote_port: u16,
    pub local_port: u16,
    remote_sequence: u32,
    source_mac: [u8; 6],
}

#[derive(Clone, Copy)]
struct PassiveTcpOperation {
    owner: SocketOwner,
    target: [u8; 4],
    remote_port: u16,
    local_port: u16,
    remote_sequence: u32,
    local_sequence: u32,
    source_mac: [u8; 6],
    established: bool,
    failed: bool,
    early: EarlyStreamData,
    attempts: usize,
    deadline: u64,
}

/// At most one bounded data segment plus one FIN that a peer sends between
/// its final handshake acknowledgment and the moment the coordinator attaches
/// the established stream slot. The handshake slot acknowledges these bytes
/// immediately so a fast peer is not left retransmitting into the gap, and
/// the stream slot is seeded with them when it starts.
#[derive(Clone, Copy)]
pub struct EarlyStreamData {
    bytes: [u8; PASSIVE_TCP_STREAM_BUFFER_CAPACITY],
    len: usize,
    fin: bool,
    mss: usize,
    syn_loss: bool,
    peer_window: u16,
}

impl EarlyStreamData {
    const fn empty() -> Self {
        Self {
            bytes: [0; PASSIVE_TCP_STREAM_BUFFER_CAPACITY],
            len: 0,
            fin: false,
            mss: PASSIVE_TCP_MSS,
            syn_loss: false,
            peer_window: u16::MAX,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PassiveTcpFailure {
    pub target: u32,
    pub remote_port: u16,
    pub local_port: u16,
}

/// One bounded, owned copy of a validated inbound TCP segment addressed to
/// this host. The shared passive receive pump decodes each frame exactly once
/// and dispatches it to the owning stream slot, handshake slot, or the
/// pending-SYN cell, so concurrent passive operations never consume each
/// other's frames.
#[derive(Clone, Copy)]
struct PassiveSegment {
    mss: usize,
    source: [u8; 4],
    source_mac: [u8; 6],
    remote_port: u16,
    local_port: u16,
    sequence: u32,
    acknowledgment: u32,
    flags: u8,
    window: u16,
    payload: [u8; 1400],
    len: usize,
}

#[derive(Clone, Copy)]
struct PassiveTcpStreamOperation {
    owner: SocketOwner,
    peer: TcpServerPeer,
    remote_sequence: u32,
    local_sequence: u32,
    receive: [u8; PASSIVE_TCP_STREAM_BUFFER_CAPACITY],
    receive_len: usize,
    deferred: kernel::tcp_reassembly::TcpReassembly,
    receive_right_edge: u32,
    send: [u8; PASSIVE_TCP_STREAM_BUFFER_CAPACITY],
    send_len: usize,
    // Contiguous transmitted prefix of `send`: SND.NXT - SND.UNA. Multiple
    // publications share this bounded byte ownership, timer and retry budget;
    // retransmission may repacketize only the prefix present at timer start.
    send_flight: usize,
    // Later publications must age for a full RTO before being retransmitted.
    retry_prefix: usize,
    send_rtt_eligible: bool,
    send_completed: bool,
    reserve_wait: bool,
    fin_sent: bool,
    fin_acked: bool,
    peer_fin: bool,
    peer_fin_pending: bool,
    reset: bool,
    failed: bool,
    attempts: usize,
    deadline: u64,
    sent_at: u64,
    rto_ticks: u64,
    rtt: kernel::tcp_timing::RtoEstimator,
    peer_window: u16,
    window_sequence: u32,
    window_acknowledgment: u32,
    persist_deadline: u64,
    persist_attempts: usize,
    persist_probe_outstanding: bool,
    persist_byte_sent: bool,
    challenge_ack_tick: Option<u64>,
    mss: usize,
    duplicate_acks: usize,
    recovering: bool,
    last_data_tick: u64,
    congestion_window: usize,
    slow_start_threshold: usize,
    stream_received_bytes: u64,
    stream_sent_bytes: u64,
}

pub enum PassiveTcpProgress {
    Idle,
    Syn(PassiveTcpSyn),
    Pending,
    Established(TcpServerPeer, EarlyStreamData),
    Failed(PassiveTcpFailure),
}

pub enum PassiveTcpStreamProgress {
    Idle,
    Pending,
    Received {
        peer: TcpServerPeer,
        bytes: [u8; PASSIVE_TCP_STREAM_BUFFER_CAPACITY],
        len: usize,
    },
    SendComplete(TcpServerPeer),
    PeerClosed(TcpServerPeer),
    Closed(TcpServerPeer),
    Reset(TcpServerPeer),
    Failed(TcpServerPeer),
}

// Two 120-second maximum segment lifetimes at the nominal 100 Hz clock.
// Reserve capacity before publishing a local-first FIN. Live records are
// never evicted to make room for another close.
const TIME_WAIT_TICKS: u64 = 24_000;
const TIME_WAIT_SLOTS: usize = 16;

#[derive(Clone, Copy)]
struct TimeWait {
    peer: TcpServerPeer,
    next_local: u32,
    next_remote: u32,
    until: u64,
}

// Completed active transactions return their response immediately. Only
// tuple and timer metadata survive to finish the peer-first LAST-ACK state.
const LAST_ACK_SLOTS: usize = 4;
#[derive(Clone, Copy)]
struct LastAck {
    peer: TcpServerPeer,
    attempts: usize,
    deadline: u64,
    interval: u64,
}

/// These are public protocol identifiers, never secret material. Only the
/// reference CPU without random instructions uses the legacy diagnostics.
/// A busy or failed advertised source rejects the operation before admission.
pub(crate) fn protocol_id(
    source: Result<u32, kernel::entropy::Error>,
    compatibility: u32,
) -> Option<u32> {
    match source {
        Ok(word) => Some(word),
        Err(kernel::entropy::Error::Unsupported) => Some(compatibility),
        Err(_) => None,
    }
}

struct NetworkStack {
    #[cfg(test)]
    cpu_word: Result<u32, kernel::entropy::Error>,
    last_ack: [Option<LastAck>; LAST_ACK_SLOTS],
    time_wait: [Option<TimeWait>; TIME_WAIT_SLOTS],
    init_started: bool,
    device: NetworkDevice,
    available: bool,
    address: [u8; 4],
    subnet: [u8; 4],
    gateway: [u8; 4],
    dns: [u8; 4],
    next_port: u16,
    ip_id: u16,
    rx: PacketBuffer,
    active_rx: PacketBuffer,
    ingress_tick: Option<u64>,
    ingress_owners:
        [Option<(SocketOwner, usize)>; PASSIVE_TCP_HANDSHAKE_SLOTS + PASSIVE_TCP_STREAM_SLOTS],
    ipv6: Option<ipv6::Host>,
    control_tick: u64,
    ipv6_reported: bool,
    async_icmp: Option<AsyncIcmpOperation>,
    next_icmp_tag: u32,
    async_udp6: Option<ipv6::UdpRequest>,
    async_udp: Option<AsyncUdpOperation>,
    async_tcp: Option<AsyncTcpOperation>,
    passive_tcp: [Option<PassiveTcpOperation>; PASSIVE_TCP_HANDSHAKE_SLOTS],
    passive_streams: [Option<PassiveTcpStreamOperation>; PASSIVE_TCP_STREAM_SLOTS],
    passive_stream_cursor: usize,
    pending_syns: [Option<PassiveTcpSyn>; PASSIVE_TCP_HANDSHAKE_SLOTS],
    passive_admission_cursor: usize,
    tcp_retransmissions: u64,
    tcp_reordered_segments: u64,
    tcp_payload_bytes: u64,
    tcp_max_buffered: usize,
    tcp_max_ack_latency: u64,
    tcp_max_stream_bytes: u64,
    tcp_congestion_events: u64,
    tcp_min_cwnd: usize,
    tcp_max_cwnd: usize,
    tcp_service_started: Option<u64>,
    tcp_service_finished: u64,
    #[cfg(feature = "network-test-faults")]
    regression_reported: bool,
    #[cfg(feature = "network-test-faults")]
    regression_sample_reported: bool,
}

impl NetworkStack {
    fn next_id(&self, compatibility: u32) -> Option<u32> {
        #[cfg(test)]
        let source = self.cpu_word;
        #[cfg(not(test))]
        let source = kernel::entropy::word();
        protocol_id(source, compatibility)
    }

    fn stop_for_power(&mut self) -> bool {
        self.available = false;
        self.ipv6 = None;
        self.cancel_socket_async();
        self.passive_tcp.fill(None);
        self.passive_streams.fill(None);
        self.time_wait.fill(None);
        self.last_ack.fill(None);
        self.pending_syns.fill(None);
        self.passive_admission_cursor = 0;
        self.rx = PacketBuffer::empty();
        self.device.stop_for_power()
    }

    fn start_ipv6(&mut self) {
        let host = ipv6::Host::with_entropy(self.device.mac(), self.control_tick, || {
            let mut word = [0; 8];
            kernel::entropy::fill(&mut word).ok()?;
            Some(word)
        });
        serial::println(if host.randomized() {
            "IPV6_IID_RANDOMIZED"
        } else {
            "IPV6_IID_EUI64"
        });
        self.ipv6 = Some(host);
        serial::println("IPV6_AUTOCONFIG_STARTED");
    }

    fn advance_control(&mut self, tick: u64) {
        self.control_tick = tick;
        let Some(host) = self.ipv6.as_mut() else {
            return;
        };
        let mut frame = [0u8; ipv6::FRAME_CAPACITY];
        if let Some(len) = host.poll(tick, &mut frame) {
            if !self.device.transmit(&frame[..len]) {
                host.transmit_failed();
                host.state = ipv6::State::Unavailable;
                host.route = None;
            }
        }
        if !self.ipv6_reported && host.state == ipv6::State::Ready && host.echo_reply {
            self.ipv6_reported = true;
            serial::trace::println("IPV6_SLAAC_READY prefix=ra dad=passed");
            serial::trace::println("IPV6_ICMP_ECHO_OK");
        }
        if !self.available {
            // With no IPv4 route the IPv4 passive/client pumps are idle. Still
            // service one frame so RA, DAD, ND and UDP can progress on IPv6.
            let _ = self.receive_ipv4();
            self.rx.owner = PacketOwner::Free;
        }
    }

    fn receive_ipv4(&mut self) -> bool {
        if !self.device.receive(&mut self.rx) {
            return false;
        }
        if self.rx.len >= 14 && self.rx.bytes[12..14] == [0x86, 0xdd] {
            if let Some(host) = self.ipv6.as_mut() {
                let mut reply = [0u8; ipv6::FRAME_CAPACITY];
                if let Some(len) =
                    host.receive(&self.rx.bytes[..self.rx.len], self.control_tick, &mut reply)
                {
                    let _ = self.device.transmit(&reply[..len]);
                }
            }
            self.rx.owner = PacketOwner::Free;
            return false;
        }
        // Blocking exchanges, ARP and UDP waits discard frames that are not
        // theirs. The peer sends the final ACK of an earlier close only once,
        // so consume it here before any of those owners can drop it.
        if self.settle_active_close() {
            self.rx.owner = PacketOwner::Free;
            return false;
        }
        true
    }

    /// Releases the LAST-ACK record that the received frame exactly completes.
    /// Every other frame, including an inexact one, stays with its caller.
    fn settle_active_close(&mut self) -> bool {
        if self.last_ack.iter().all(Option::is_none) {
            return false;
        }
        let settled = parse_ipv4_frame(&self.rx.bytes[..self.rx.len])
            .filter(|ip| {
                ip.protocol == 6
                    && ip.destination == self.address
                    && net::transport_checksum_valid(
                        ip.source,
                        ip.destination,
                        ip.protocol,
                        ip.payload,
                    )
            })
            .and_then(|ip| {
                let tcp = parse_tcp(ip.payload)?;
                let index = self.closing(
                    u32::from_be_bytes(ip.source),
                    tcp.source_port,
                    tcp.destination_port,
                )?;
                let peer = self.last_ack[index]?.peer;
                (tcp.sequence == peer.remote_sequence
                    && (tcp.flags & 4 != 0
                        || (tcp.flags & 0x17 == 0x10
                            && tcp.payload.is_empty()
                            && tcp.acknowledgment == peer.local_sequence.wrapping_add(1))))
                .then_some(index)
            });
        if let Some(index) = settled {
            self.last_ack[index] = None;
        }
        settled.is_some()
    }

    const fn new() -> Self {
        Self {
            #[cfg(test)]
            cpu_word: Err(kernel::entropy::Error::Unsupported),
            init_started: false,
            device: NetworkDevice::new(),
            available: false,
            address: [0; 4],
            subnet: [0; 4],
            gateway: [0; 4],
            dns: [0; 4],
            next_port: 49152,
            ip_id: 1,
            rx: PacketBuffer::empty(),
            active_rx: PacketBuffer::empty(),
            ingress_tick: None,
            ingress_owners: [None; PASSIVE_TCP_HANDSHAKE_SLOTS + PASSIVE_TCP_STREAM_SLOTS],
            ipv6: None,
            control_tick: 0,
            ipv6_reported: false,
            async_icmp: None,
            next_icmp_tag: 1,
            async_udp6: None,
            async_udp: None,
            async_tcp: None,
            passive_tcp: [None; PASSIVE_TCP_HANDSHAKE_SLOTS],
            last_ack: [None; LAST_ACK_SLOTS],
            time_wait: [None; TIME_WAIT_SLOTS],
            passive_streams: [None; PASSIVE_TCP_STREAM_SLOTS],
            passive_stream_cursor: 0,
            pending_syns: [None; PASSIVE_TCP_HANDSHAKE_SLOTS],
            passive_admission_cursor: 0,
            tcp_retransmissions: 0,
            tcp_reordered_segments: 0,
            tcp_payload_bytes: 0,
            tcp_max_buffered: 0,
            tcp_max_ack_latency: 0,
            tcp_max_stream_bytes: 0,
            tcp_congestion_events: 0,
            tcp_min_cwnd: PASSIVE_TCP_INITIAL_CWND,
            tcp_max_cwnd: PASSIVE_TCP_INITIAL_CWND,
            tcp_service_started: None,
            tcp_service_finished: 0,
            #[cfg(feature = "network-test-faults")]
            regression_reported: false,
            #[cfg(feature = "network-test-faults")]
            regression_sample_reported: false,
        }
    }

    fn configure(&mut self) -> bool {
        for _ in 0..RETRIES {
            if let Some(config) = self.dhcp_attempt() {
                self.address = config.address;
                self.subnet = config.subnet;
                self.gateway = config.gateway;
                self.dns = config.dns;
                self.available = true;
                return true;
            }
        }
        false
    }

    fn dhcp_attempt(&mut self) -> Option<DhcpConfig> {
        let xid = self.next_id(0x4745_4e4f)?;
        let mut payload = [0u8; 300];
        let discover_len = build_dhcp(&mut payload, self.device.mac(), xid, 1, None, None)?;
        self.send_udp_raw(
            [0xff; 6],
            [0, 0, 0, 0],
            [255, 255, 255, 255],
            68,
            67,
            &payload[..discover_len],
        )?;
        let offer = self.wait_dhcp(xid, 2)?;
        let request_len = build_dhcp(
            &mut payload,
            self.device.mac(),
            xid,
            3,
            Some(offer.address),
            Some(offer.server),
        )?;
        self.send_udp_raw(
            [0xff; 6],
            [0, 0, 0, 0],
            [255, 255, 255, 255],
            68,
            67,
            &payload[..request_len],
        )?;
        self.wait_dhcp(xid, 5)
    }

    fn wait_dhcp(&mut self, xid: u32, expected_type: u8) -> Option<DhcpConfig> {
        for _ in 0..POLL_LIMIT {
            if !self.receive_ipv4() {
                continue;
            }
            let result = parse_ipv4_frame(&self.rx.bytes[..self.rx.len])
                .filter(|ip| {
                    ip.protocol == 17
                        && net::transport_checksum_valid(
                            ip.source,
                            ip.destination,
                            ip.protocol,
                            ip.payload,
                        )
                })
                .and_then(|ip| parse_udp(ip.payload))
                .filter(|udp| udp.source_port == 67 && udp.destination_port == 68)
                .and_then(|udp| parse_dhcp(udp.payload, xid, expected_type));
            self.rx.owner = PacketOwner::Free;
            if result.is_some() {
                return result;
            }
        }
        None
    }

    fn ping(&mut self, target: [u8; 4]) -> bool {
        let Some(mac) = self.resolve_route(target) else {
            return false;
        };
        let mut icmp = [0u8; 16];
        icmp[0] = 8;
        icmp[4..6].copy_from_slice(&0x4745u16.to_be_bytes());
        icmp[6..8].copy_from_slice(&1u16.to_be_bytes());
        icmp[8..].copy_from_slice(b"GENOSNET");
        let checksum = net::checksum(&icmp);
        icmp[2..4].copy_from_slice(&checksum.to_be_bytes());
        if !self.send_ipv4(mac, target, 1, &icmp) {
            return false;
        }
        for _ in 0..POLL_LIMIT {
            if !self.receive_ipv4() {
                continue;
            }
            let matched = parse_ipv4_frame(&self.rx.bytes[..self.rx.len]).is_some_and(|ip| {
                ip.protocol == 1
                    && ip.source == target
                    && ip.destination == self.address
                    && net::parse_icmp_echo_reply(ip.payload)
                        .is_some_and(|(tag, _)| tag == 0x4745_0001)
            });
            self.rx.owner = PacketOwner::Free;
            if matched {
                return true;
            }
        }
        false
    }

    fn udp_exchange(
        &mut self,
        target: [u8; 4],
        port: u16,
        request: &[u8],
        response: &mut [u8],
    ) -> Option<usize> {
        if !self.available || request.is_empty() || request.len() > 1200 {
            return None;
        }
        let source_port = self.allocate_port();
        let mac = self.resolve_route(target)?;
        for _ in 0..RETRIES {
            self.send_udp_raw(mac, self.address, target, source_port, port, request)?;
            for _ in 0..POLL_LIMIT / RETRIES {
                if !self.receive_ipv4() {
                    continue;
                }
                let result = parse_ipv4_frame(&self.rx.bytes[..self.rx.len])
                    .filter(|ip| {
                        ip.protocol == 17
                            && ip.source == target
                            && net::transport_checksum_valid(
                                ip.source,
                                ip.destination,
                                ip.protocol,
                                ip.payload,
                            )
                    })
                    .and_then(|ip| parse_udp(ip.payload))
                    .filter(|udp| udp.source_port == port && udp.destination_port == source_port)
                    .map(|udp| {
                        let len = udp.payload.len().min(response.len());
                        response[..len].copy_from_slice(&udp.payload[..len]);
                        len
                    });
                self.rx.owner = PacketOwner::Free;
                if result.is_some() {
                    return result;
                }
            }
        }
        None
    }

    fn tcp_exchange(
        &mut self,
        target: [u8; 4],
        port: u16,
        request: &[u8],
        response: &mut [u8],
    ) -> Option<usize> {
        if !self.available
            || !tcp_unicast_destination(target, self.address, self.subnet)
            || port == 0
            || request.is_empty()
            || request.len() > 1000
            || (self.async_tcp.is_some()
                && self.last_ack.iter().flatten().count() + 1 >= LAST_ACK_SLOTS)
        {
            return None;
        }
        let source_port = self.tcp_port()?;
        let initial = self.next_id(0x1020_3040u32 ^ u32::from(source_port))?;
        let mac = self.resolve_route(target)?;
        let mut flight = RequestFlight::new();
        let mut crossed = None;
        let mut established = None;
        let mut clean_open = false;
        'retry: for syn_attempt in 0..RETRIES {
            self.send_tcp(
                mac,
                target,
                source_port,
                port,
                initial,
                crossed.unwrap_or(0),
                if crossed.is_some() { 0x12 } else { 0x02 },
                &[],
            )?;
            for _ in 0..POLL_LIMIT / RETRIES {
                let Some(reply) = self.poll_tcp(target, port, source_port) else {
                    continue;
                };
                match active_handshake(initial, crossed, &reply) {
                    Handshake::Ignore => {}
                    Handshake::Reset => return None,
                    Handshake::Crossed(next) => {
                        crossed = Some(next);
                        flight.open(&reply);
                        self.send_tcp(mac, target, source_port, port, initial, next, 0x12, &[])?;
                    }
                    Handshake::Established(next) => {
                        clean_open = syn_attempt == 0;
                        established = Some(next);
                        flight.open(&reply);
                        break 'retry;
                    }
                }
            }
        }
        let mut remote_seq = established?;
        serial::println("TCP_CONNECT_READY");
        let mut local_seq = initial.wrapping_add(1);

        self.send_tcp(
            mac,
            target,
            source_port,
            port,
            local_seq,
            remote_seq,
            0x10,
            &[],
        )?;
        let first = local_seq;
        local_seq = first.wrapping_add(request.len() as u32);
        let mut received = 0usize;
        for attempt in 0..RETRIES {
            let mut retry = attempt != 0;
            for _ in 0..POLL_LIMIT {
                if flight.acked != request.len()
                    && (retry || (flight.acked == flight.sent && flight.window != 0))
                {
                    let range = flight.range(request.len());
                    self.send_tcp(
                        mac,
                        target,
                        source_port,
                        port,
                        first.wrapping_add(range.start as u32),
                        remote_seq,
                        if flight.window == 0 { 0x10 } else { 0x18 },
                        &request[range.clone()],
                    )?;
                    // A clean open allows a conservative two-MSS flight. Do
                    // not append to a retransmission or send a short second
                    // segment unless it finishes the caller's request.
                    let fresh = flight.sent == flight.acked;
                    flight.sent = flight.sent.max(range.end);
                    let end = (flight.sent + flight.mss).min(request.len());
                    if clean_open
                        && attempt == 0
                        && fresh
                        && end > flight.sent
                        && end - flight.acked <= flight.window
                    {
                        self.send_tcp(
                            mac,
                            target,
                            source_port,
                            port,
                            first.wrapping_add(flight.sent as u32),
                            remote_seq,
                            0x18,
                            &request[flight.sent..end],
                        )?;
                        flight.sent = end;
                    }
                    retry = false;
                }
                let Some(packet) = self.poll_tcp(target, port, source_port) else {
                    continue;
                };
                if packet.flags & 0x04 != 0 {
                    if packet.sequence == remote_seq {
                        return None;
                    }
                    // The bounded synchronous transaction ignores guessed
                    // resets. It does not advertise a challenge-ACK policy.
                    continue;
                }
                if packet.flags & 0x12 != 0x10 {
                    continue;
                }
                if packet.sequence == remote_seq && !flight.acknowledge(first, &packet) {
                    continue;
                }
                if flight.sent != request.len() || packet.acknowledgment != local_seq {
                    continue;
                }
                if packet.sequence != remote_seq {
                    self.send_tcp(
                        mac,
                        target,
                        source_port,
                        port,
                        local_seq,
                        remote_seq,
                        0x10,
                        &[],
                    )?;
                    continue;
                }
                if !packet.payload().is_empty() {
                    // An exchange must never report a truncated response as
                    // successful or ACK bytes discarded from caller storage.
                    let len = packet.payload().len();
                    if len > response.len().saturating_sub(received) {
                        self.send_tcp(
                            mac,
                            target,
                            source_port,
                            port,
                            local_seq,
                            remote_seq,
                            0x14,
                            &[],
                        )?;
                        return None;
                    }
                    response[received..received + len].copy_from_slice(&packet.payload()[..len]);
                    received += len;
                    remote_seq = remote_seq.wrapping_add(packet.payload().len() as u32);
                    serial::println("TCP_DATA_READY");
                    self.send_tcp(
                        mac,
                        target,
                        source_port,
                        port,
                        local_seq,
                        remote_seq,
                        0x10,
                        &[],
                    )?;
                }
                if packet.flags & 0x01 != 0 {
                    remote_seq = remote_seq.wrapping_add(1);
                    self.send_tcp(
                        mac,
                        target,
                        source_port,
                        port,
                        local_seq,
                        remote_seq,
                        0x10,
                        &[],
                    )?;
                    self.close_active(
                        TcpServerPeer {
                            target: u32::from_be_bytes(target),
                            local_port: source_port,
                            remote_port: port,
                            source_mac: mac,
                            local_sequence: local_seq,
                            remote_sequence: remote_seq,
                        },
                        self.control_tick,
                        kernel::tcp_timing::MIN_RTO_TICKS,
                    )?;
                    serial::println("TCP_CLOSE_READY");
                    return (received > 0).then_some(received);
                }
            }
        }
        None
    }

    fn poll_tcp(&mut self, target: [u8; 4], remote_port: u16, local_port: u16) -> Option<TcpOwned> {
        if !self.receive_ipv4() {
            return None;
        }
        let result = parse_ipv4_frame(&self.rx.bytes[..self.rx.len])
            .filter(|ip| {
                ip.protocol == 6
                    && ip.source == target
                    && ip.destination == self.address
                    && net::transport_checksum_valid(
                        ip.source,
                        ip.destination,
                        ip.protocol,
                        ip.payload,
                    )
            })
            .and_then(|ip| parse_tcp(ip.payload))
            .filter(|tcp| tcp.source_port == remote_port && tcp.destination_port == local_port)
            .and_then(TcpOwned::from_packet);
        self.rx.owner = PacketOwner::Free;
        result
    }

    fn resolve_route(&mut self, destination: [u8; 4]) -> Option<[u8; 6]> {
        let same_subnet = (0..4).all(|index| {
            destination[index] & self.subnet[index] == self.address[index] & self.subnet[index]
        });
        self.resolve_arp(if same_subnet {
            destination
        } else {
            self.gateway
        })
    }

    fn route_next_hop(&self, destination: [u8; 4]) -> [u8; 4] {
        let same_subnet = (0..4).all(|index| {
            destination[index] & self.subnet[index] == self.address[index] & self.subnet[index]
        });
        if same_subnet {
            destination
        } else {
            self.gateway
        }
    }

    // At most eight state-machine visits per exact owner per scheduler tick,
    // shared across both handshake/stream arrays and every receive caller.
    // Retired identities keep their charge until the next tick.
    fn admit_owner_ingress(&mut self, owner: SocketOwner, tick: u64) -> bool {
        if self.ingress_tick != Some(tick) {
            self.ingress_tick = Some(tick);
            self.ingress_owners.fill(None);
        }
        let index = self
            .ingress_owners
            .iter()
            .position(|entry| entry.is_some_and(|(charged, _)| charged == owner))
            .or_else(|| self.ingress_owners.iter().position(Option::is_none));
        let Some(index) = index else {
            return false;
        };
        let (_, count) = self.ingress_owners[index].get_or_insert((owner, 0));
        if *count >= PASSIVE_TCP_OWNER_RX_PER_TICK {
            return false;
        }
        *count += 1;
        true
    }

    fn active_frame_matches(&self) -> bool {
        let frame = &self.rx.bytes[..self.rx.len];
        let route = self
            .async_udp
            .map(|op| (op.next_hop, op.phase))
            .or_else(|| self.async_icmp.map(|op| (op.next_hop, op.phase)))
            .or_else(|| {
                self.async_tcp.map(|op| {
                    (
                        op.next_hop,
                        match op.phase {
                            AsyncTcpPhase::Resolve => AsyncUdpPhase::Resolve,
                            AsyncTcpPhase::Syn { mac } | AsyncTcpPhase::Response { mac, .. } => {
                                AsyncUdpPhase::Response { mac }
                            }
                        },
                    )
                })
            });
        if route.is_some_and(|(hop, phase)| {
            matches!(phase, AsyncUdpPhase::Resolve)
                && net::parse_arp_reply(frame, hop, self.address).is_some()
        }) {
            return true;
        }
        let Some(ip) = parse_ipv4_frame(frame) else {
            return false;
        };
        if ip.destination != self.address
            || (ip.protocol != 1
                && !net::transport_checksum_valid(
                    ip.source,
                    ip.destination,
                    ip.protocol,
                    ip.payload,
                ))
        {
            return false;
        }
        match ip.protocol {
            6 => self.async_tcp.is_some_and(|op| {
                ip.source == op.target
                    && parse_tcp(ip.payload).is_some_and(|tcp| {
                        tcp.source_port == op.remote_port && tcp.destination_port == op.local_port
                    })
            }),
            17 => self.async_udp.is_some_and(|op| {
                ip.source == op.target
                    && parse_udp(ip.payload).is_some_and(|udp| {
                        udp.source_port == op.remote_port && udp.destination_port == op.local_port
                    })
            }),
            1 => self.async_icmp.is_some_and(|op| {
                ip.source == op.target
                    && net::parse_icmp_echo_reply(ip.payload).is_some_and(|(tag, data)| {
                        tag == op.tag && data == &op.request[..op.request_len]
                    })
            }),
            _ => false,
        }
    }

    // A bounded scan routes passive traffic instead of discarding it while an
    // active request runs. The passive pump retains matching active replies.
    fn receive_active_rx(&mut self, tick: u64) -> bool {
        if self.active_rx.owner != PacketOwner::Free {
            core::mem::swap(&mut self.rx, &mut self.active_rx);
            self.active_rx.owner = PacketOwner::Free;
            if self.active_frame_matches() {
                return true;
            }
            self.rx.owner = PacketOwner::Free;
        }
        for scanned in 0..ASYNC_RX_FRAME_BUDGET {
            self.rx.len = 0;
            if !self.receive_ipv4() {
                let consumed = scanned != 0 || self.rx.len != 0;
                self.rx.len = 0;
                return consumed;
            }
            if self.active_frame_matches() {
                return true;
            }
            let segment = self.decode_passive_segment();
            self.rx.owner = PacketOwner::Free;
            if let Some(segment) = segment {
                self.route_passive_segment(segment, tick);
            }
        }
        self.rx.len = 0;
        true
    }

    fn start_udp6_async(&mut self, address: ipv6::Address, port: u16, bytes: &[u8]) -> bool {
        if self.async_udp6.is_some()
            || self.async_udp.is_some()
            || self.async_icmp.is_some()
            || self.async_tcp.is_some()
            || bytes.is_empty()
        {
            return false;
        }
        self.async_udp6 = self.ipv6.as_mut().and_then(|host| {
            host.start_socket_udp(
                ipv6::UdpEndpoint { address, port },
                bytes,
                self.control_tick,
            )
            .ok()
        });
        self.async_udp6.is_some()
    }

    fn poll_udp6_async(&mut self) -> AsyncUdpProgress {
        let Some(id) = self.async_udp6 else {
            return AsyncUdpProgress::Idle;
        };
        let result = self
            .ipv6
            .as_mut()
            .and_then(|host| host.udp_progress(id).ok());
        if result == Some(ipv6::UdpProgress::Pending) {
            return AsyncUdpProgress::Pending;
        }
        self.async_udp6 = None;
        match result {
            Some(ipv6::UdpProgress::Complete { bytes, len }) if len != 0 => {
                AsyncUdpProgress::Complete { bytes, len }
            }
            _ => AsyncUdpProgress::Failed,
        }
    }

    fn cancel_socket_async(&mut self) {
        if let (Some(host), Some(id)) = (self.ipv6.as_mut(), self.async_udp6.take()) {
            let _ = host.cancel_udp(id);
        }
        self.active_rx = PacketBuffer::empty();
        self.async_icmp = None;
        self.async_udp = None;
        self.async_tcp = None;
    }

    fn start_icmp_async(&mut self, target: [u8; 4], request: &[u8], tick: u64) -> bool {
        if !self.available
            || self.async_icmp.is_some()
            || self.async_udp6.is_some()
            || self.async_udp.is_some()
            || self.async_tcp.is_some()
            || target == [0; 4]
            || target == [255; 4]
            || target[0] >= 224
            || request.is_empty()
            || request.len() > ASYNC_UDP_BUFFER_CAPACITY
            || self.next_icmp_tag == 0
        {
            return false;
        }
        self.active_rx = PacketBuffer::empty();
        let tag = self.next_icmp_tag;
        self.next_icmp_tag = tag.checked_add(1).unwrap_or(0);
        let mut bytes = [0; ASYNC_UDP_BUFFER_CAPACITY];
        bytes[..request.len()].copy_from_slice(request);
        self.async_icmp = Some(AsyncIcmpOperation {
            target,
            next_hop: self.route_next_hop(target),
            tag,
            request: bytes,
            request_len: request.len(),
            phase: AsyncUdpPhase::Resolve,
            attempts: 0,
            deadline: tick,
        });
        true
    }

    fn send_icmp_echo(&mut self, operation: &AsyncIcmpOperation, mac: [u8; 6]) -> bool {
        let mut packet = [0; 8 + ASYNC_UDP_BUFFER_CAPACITY];
        let len = 8 + operation.request_len;
        packet[0] = 8;
        packet[4..8].copy_from_slice(&operation.tag.to_be_bytes());
        packet[8..len].copy_from_slice(&operation.request[..operation.request_len]);
        let checksum = net::checksum(&packet[..len]);
        packet[2..4].copy_from_slice(&checksum.to_be_bytes());
        self.send_ipv4(mac, operation.target, 1, &packet[..len])
    }

    /// One received frame per coordinator pass; three transmissions per ARP/echo
    /// phase with 25-tick deadlines. Malformed traffic never extends a deadline.
    fn poll_icmp_async(&mut self, tick: u64) -> AsyncUdpProgress {
        let Some(mut operation) = self.async_icmp.take() else {
            return AsyncUdpProgress::Idle;
        };
        if tick >= operation.deadline && operation.attempts >= RETRIES {
            self.active_rx = PacketBuffer::empty();
            return AsyncUdpProgress::Failed;
        }
        self.async_icmp = Some(operation);
        let have_frame = self.receive_active_rx(tick);
        self.async_icmp = None;
        if have_frame {
            let frame = &self.rx.bytes[..self.rx.len];
            match operation.phase {
                AsyncUdpPhase::Resolve => {
                    if let Some(mac) = net::parse_arp_reply(frame, operation.next_hop, self.address)
                    {
                        self.rx.owner = PacketOwner::Free;
                        if !self.send_icmp_echo(&operation, mac) {
                            return AsyncUdpProgress::Failed;
                        }
                        operation.phase = AsyncUdpPhase::Response { mac };
                        operation.attempts = 1;
                        operation.deadline = tick.saturating_add(ASYNC_UDP_RETRY_TICKS);
                    }
                }
                AsyncUdpPhase::Response { .. } => {
                    let matched = parse_ipv4_frame(frame).is_some_and(|ip| {
                        ip.protocol == 1
                            && ip.source == operation.target
                            && ip.destination == self.address
                            && net::parse_icmp_echo_reply(ip.payload).is_some_and(|(tag, data)| {
                                tag == operation.tag
                                    && data == &operation.request[..operation.request_len]
                            })
                    });
                    if matched {
                        self.rx.owner = PacketOwner::Free;
                        return AsyncUdpProgress::Complete {
                            bytes: operation.request,
                            len: operation.request_len,
                        };
                    }
                }
            }
            self.rx.owner = PacketOwner::Free;
        }
        if tick >= operation.deadline {
            let sent = match operation.phase {
                AsyncUdpPhase::Resolve => self.send_arp_request(operation.next_hop),
                AsyncUdpPhase::Response { mac } => self.send_icmp_echo(&operation, mac),
            };
            if !sent {
                return AsyncUdpProgress::Failed;
            }
            operation.attempts += 1;
            operation.deadline = tick.saturating_add(ASYNC_UDP_RETRY_TICKS);
        }
        self.async_icmp = Some(operation);
        AsyncUdpProgress::Pending
    }

    fn start_udp_async(&mut self, target: [u8; 4], port: u16, request: &[u8], tick: u64) -> bool {
        if !self.available
            || self.async_icmp.is_some()
            || self.async_udp6.is_some()
            || self.async_udp.is_some()
            || self.async_tcp.is_some()
            || target == [0; 4]
            || port == 0
            || request.is_empty()
            || request.len() > ASYNC_UDP_BUFFER_CAPACITY
        {
            return false;
        }
        self.active_rx = PacketBuffer::empty();
        let mut payload = [0u8; ASYNC_UDP_BUFFER_CAPACITY];
        payload[..request.len()].copy_from_slice(request);
        self.async_udp = Some(AsyncUdpOperation {
            target,
            next_hop: self.route_next_hop(target),
            remote_port: port,
            local_port: self.allocate_port(),
            request: payload,
            request_len: request.len(),
            phase: AsyncUdpPhase::Resolve,
            attempts: 0,
            deadline: tick,
        });
        true
    }

    fn poll_udp_async(&mut self, tick: u64) -> AsyncUdpProgress {
        let Some(mut operation) = self.async_udp.take() else {
            return AsyncUdpProgress::Idle;
        };

        let mut received = false;
        for _ in 0..ASYNC_UDP_RX_POLLS_PER_TICK {
            self.async_udp = Some(operation);
            let have_frame = self.receive_active_rx(tick);
            self.async_udp = None;
            if have_frame {
                received = true;
                break;
            }
            core::hint::spin_loop();
        }
        if received {
            let frame = &self.rx.bytes[..self.rx.len];
            match operation.phase {
                AsyncUdpPhase::Resolve => {
                    if let Some(mac) = net::parse_arp_reply(frame, operation.next_hop, self.address)
                    {
                        if self
                            .send_udp_raw(
                                mac,
                                self.address,
                                operation.target,
                                operation.local_port,
                                operation.remote_port,
                                &operation.request[..operation.request_len],
                            )
                            .is_none()
                        {
                            self.rx.owner = PacketOwner::Free;
                            return AsyncUdpProgress::Failed;
                        }
                        operation.phase = AsyncUdpPhase::Response { mac };
                        operation.attempts = 1;
                        operation.deadline = tick.saturating_add(ASYNC_UDP_RETRY_TICKS);
                    }
                }
                AsyncUdpPhase::Response { .. } => {
                    let result = parse_ipv4_frame(frame)
                        .filter(|ip| {
                            ip.protocol == 17
                                && ip.source == operation.target
                                && ip.destination == self.address
                                && net::transport_checksum_valid(
                                    ip.source,
                                    ip.destination,
                                    ip.protocol,
                                    ip.payload,
                                )
                        })
                        .and_then(|ip| parse_udp(ip.payload))
                        .filter(|udp| {
                            udp.source_port == operation.remote_port
                                && udp.destination_port == operation.local_port
                        });
                    if let Some(udp) = result {
                        let mut bytes = [0u8; ASYNC_UDP_BUFFER_CAPACITY];
                        let len = udp.payload.len().min(bytes.len());
                        bytes[..len].copy_from_slice(&udp.payload[..len]);
                        self.rx.owner = PacketOwner::Free;
                        return AsyncUdpProgress::Complete { bytes, len };
                    }
                }
            }
            self.rx.owner = PacketOwner::Free;
        }

        if tick >= operation.deadline {
            if operation.attempts >= RETRIES {
                return AsyncUdpProgress::Failed;
            }
            let sent = match operation.phase {
                AsyncUdpPhase::Resolve => self.send_arp_request(operation.next_hop),
                AsyncUdpPhase::Response { mac } => self
                    .send_udp_raw(
                        mac,
                        self.address,
                        operation.target,
                        operation.local_port,
                        operation.remote_port,
                        &operation.request[..operation.request_len],
                    )
                    .is_some(),
            };
            if !sent {
                return AsyncUdpProgress::Failed;
            }
            operation.attempts += 1;
            operation.deadline = tick.saturating_add(ASYNC_UDP_RETRY_TICKS);
        }
        self.async_udp = Some(operation);
        AsyncUdpProgress::Pending
    }

    fn start_tcp_async(&mut self, target: [u8; 4], port: u16, request: &[u8], tick: u64) -> bool {
        if !self.available
            || self.async_icmp.is_some()
            || self.async_udp6.is_some()
            || self.async_udp.is_some()
            || self.async_tcp.is_some()
            || !tcp_unicast_destination(target, self.address, self.subnet)
            || port == 0
            || request.is_empty()
            || request.len() > ASYNC_TCP_BUFFER_CAPACITY
        {
            return false;
        }
        self.active_rx = PacketBuffer::empty();
        self.expire_waits(tick);
        let Some(local_port) = self.tcp_port() else {
            return false;
        };
        let Some(initial_seq) = self.next_id(
            0x5060_7080u32 ^ u32::from(local_port) ^ (request.len() as u32).rotate_left(16),
        ) else {
            return false;
        };
        let mut payload = [0u8; ASYNC_TCP_BUFFER_CAPACITY];
        payload[..request.len()].copy_from_slice(request);
        self.async_tcp = Some(AsyncTcpOperation {
            target,
            next_hop: self.route_next_hop(target),
            remote_port: port,
            local_port,
            rtt: kernel::tcp_timing::RtoEstimator::new(),
            sent_at: tick,
            response: ResponseMap::new(),
            flight: RequestFlight::new(),
            probe_due: tick,
            probe_interval: 0,
            awaiting_probe: false,
            ambiguous: false,
            request_acked: false,
            crossed_next: None,
            initial_seq,
            request: payload,
            request_len: request.len(),
            phase: AsyncTcpPhase::Resolve,
            attempts: 0,
            deadline: tick,
            challenge_ack_tick: None,
        });
        true
    }

    fn poll_tcp_async(&mut self, tick: u64) -> AsyncTcpProgress {
        let Some(mut operation) = self.async_tcp.take() else {
            return AsyncTcpProgress::Idle;
        };

        let mut received = false;
        for _ in 0..ASYNC_TCP_RX_POLLS_PER_TICK {
            self.async_tcp = Some(operation);
            let have_frame = self.receive_active_rx(tick);
            self.async_tcp = None;
            if have_frame {
                received = true;
                break;
            }
            core::hint::spin_loop();
        }
        if received {
            match operation.phase {
                AsyncTcpPhase::Resolve => {
                    let mac = net::parse_arp_reply(
                        &self.rx.bytes[..self.rx.len],
                        operation.next_hop,
                        self.address,
                    );
                    self.rx.owner = PacketOwner::Free;
                    if let Some(mac) = mac {
                        if self
                            .send_tcp_with_window(
                                mac,
                                operation.target,
                                operation.local_port,
                                operation.remote_port,
                                operation.initial_seq,
                                0,
                                0x02,
                                &[],
                                ASYNC_TCP_BUFFER_CAPACITY as u16,
                            )
                            .is_none()
                        {
                            return AsyncTcpProgress::Failed;
                        }
                        operation.phase = AsyncTcpPhase::Syn { mac };
                        operation.attempts = 1;
                        operation.sent_at = tick;
                        operation.deadline = tick.saturating_add(operation.rtt.rto_ticks());
                    }
                }
                AsyncTcpPhase::Syn { mac } => {
                    let packet = self.decode_tcp_reply(
                        operation.target,
                        operation.remote_port,
                        operation.local_port,
                    );
                    self.rx.owner = PacketOwner::Free;
                    if let Some(packet) = packet {
                        match active_handshake(
                            operation.initial_seq,
                            operation.crossed_next,
                            &packet,
                        ) {
                            Handshake::Ignore => {}
                            Handshake::Reset => {
                                serial::println("TCP_ASYNC_RESET");
                                return AsyncTcpProgress::Failed;
                            }
                            Handshake::Crossed(next) => {
                                if self
                                    .send_tcp_with_window(
                                        mac,
                                        operation.target,
                                        operation.local_port,
                                        operation.remote_port,
                                        operation.initial_seq,
                                        next,
                                        0x12,
                                        &[],
                                        ASYNC_TCP_BUFFER_CAPACITY as u16,
                                    )
                                    .is_none()
                                {
                                    return AsyncTcpProgress::Failed;
                                }
                                operation.crossed_next = Some(next);
                                operation.flight.open(&packet);
                            }
                            Handshake::Established(remote_seq) => {
                                let request_seq = operation.initial_seq.wrapping_add(1);
                                if self
                                    .send_tcp_with_window(
                                        mac,
                                        operation.target,
                                        operation.local_port,
                                        operation.remote_port,
                                        request_seq,
                                        remote_seq,
                                        0x10,
                                        &[],
                                        ASYNC_TCP_BUFFER_CAPACITY as u16,
                                    )
                                    .is_none()
                                {
                                    return AsyncTcpProgress::Failed;
                                }
                                operation.flight.open(&packet);
                                operation.phase = AsyncTcpPhase::Response {
                                    mac,
                                    local_seq: request_seq
                                        .wrapping_add(operation.request_len as u32),
                                    remote_seq,
                                    bytes: [0; ASYNC_TCP_BUFFER_CAPACITY],
                                    len: 0,
                                };
                                if operation.attempts > 1 {
                                    operation.rtt =
                                        kernel::tcp_timing::RtoEstimator::after_syn_loss();
                                } else if operation.crossed_next.is_none() {
                                    operation.rtt.sample(tick.saturating_sub(operation.sent_at));
                                }
                                operation.attempts = 0;
                                if operation.flight.window == 0 {
                                    operation.persist(tick);
                                }
                            }
                        }
                    }
                }
                AsyncTcpPhase::Response {
                    mac,
                    local_seq,
                    mut remote_seq,
                    mut bytes,
                    mut len,
                } => {
                    let packet = self.decode_tcp_reply(
                        operation.target,
                        operation.remote_port,
                        operation.local_port,
                    );
                    self.rx.owner = PacketOwner::Free;
                    if let Some(packet) = packet {
                        if packet.flags & 0x16 == 0x10
                            && packet.sequence == remote_seq
                            && !operation.request_acked
                        {
                            operation.accept_request_ack(&packet, tick);
                        }
                        let next = operation
                            .initial_seq
                            .wrapping_add(1 + operation.flight.sent as u32);
                        if packet.flags & 0x04 != 0 {
                            if packet.sequence == remote_seq {
                                serial::println("TCP_ASYNC_RESET");
                                return AsyncTcpProgress::Failed;
                            }
                            if sequence_in_window(
                                packet.sequence,
                                remote_seq,
                                (bytes.len() - len) as u16,
                            ) && operation.challenge_ack_tick != Some(tick)
                            {
                                if self
                                    .send_tcp_with_window(
                                        mac,
                                        operation.target,
                                        operation.local_port,
                                        operation.remote_port,
                                        next,
                                        remote_seq,
                                        0x10,
                                        &[],
                                        (bytes.len() - len) as u16,
                                    )
                                    .is_none()
                                {
                                    return AsyncTcpProgress::Failed;
                                }
                                operation.challenge_ack_tick = Some(tick);
                            }
                        } else if packet.flags & 0x12 != 0x10
                            || packet.acknowledgment != local_seq
                            || operation.flight.sent != operation.request_len
                        {
                            // Ignore an ACK for another send sequence. The exact
                            // request remains in flight and its deadline governs retry.
                        } else if packet.len != 0 || packet.flags & 1 != 0 {
                            let old = len;
                            let Some(fin) = operation
                                .response
                                .accept(&packet, remote_seq, &mut bytes, &mut len)
                            else {
                                return AsyncTcpProgress::Failed;
                            };
                            remote_seq =
                                remote_seq.wrapping_add((len - old) as u32 + u32::from(fin));
                            if self
                                .send_tcp_with_window(
                                    mac,
                                    operation.target,
                                    operation.local_port,
                                    operation.remote_port,
                                    local_seq,
                                    remote_seq,
                                    0x10,
                                    &[],
                                    (bytes.len() - len) as u16,
                                )
                                .is_none()
                            {
                                return AsyncTcpProgress::Failed;
                            }
                            if len > old {
                                operation.deadline =
                                    tick.saturating_add(PASSIVE_TCP_STREAM_IDLE_TICKS);
                            }
                            if fin {
                                if self
                                    .close_active(
                                        TcpServerPeer {
                                            target: u32::from_be_bytes(operation.target),
                                            local_port: operation.local_port,
                                            remote_port: operation.remote_port,
                                            source_mac: mac,
                                            local_sequence: local_seq,
                                            remote_sequence: remote_seq,
                                        },
                                        tick,
                                        operation.rtt.rto_ticks(),
                                    )
                                    .is_none()
                                    || len == 0
                                {
                                    return AsyncTcpProgress::Failed;
                                }
                                return AsyncTcpProgress::Complete { bytes, len };
                            }
                        }
                    }
                    operation.phase = AsyncTcpPhase::Response {
                        mac,
                        local_seq,
                        remote_seq,
                        bytes,
                        len,
                    };
                }
            }
        }

        if let AsyncTcpPhase::Response {
            mac, remote_seq, ..
        } = operation.phase
        {
            let probe = operation.flight.window == 0;
            let fresh = operation.flight.acked == operation.flight.sent;
            if (operation.request_acked || probe) && tick >= operation.deadline {
                return AsyncTcpProgress::Failed;
            }
            if !operation.request_acked
                && (if probe {
                    tick >= operation.probe_due
                } else {
                    fresh || tick >= operation.deadline
                })
            {
                if !probe && !fresh && operation.attempts >= RETRIES {
                    return AsyncTcpProgress::Failed;
                }
                let range = operation.flight.range(operation.request_len);
                let seq = operation.initial_seq.wrapping_add(1 + range.start as u32);
                if self
                    .send_tcp_with_window(
                        mac,
                        operation.target,
                        operation.local_port,
                        operation.remote_port,
                        seq,
                        remote_seq,
                        if probe { 0x10 } else { 0x18 },
                        &operation.request[range.clone()],
                        ASYNC_TCP_BUFFER_CAPACITY as u16,
                    )
                    .is_none()
                {
                    return AsyncTcpProgress::Failed;
                }
                operation.flight.sent = operation.flight.sent.max(range.end);
                if probe {
                    operation.ambiguous = true;
                    operation.awaiting_probe = true;
                    operation.probe_interval = operation
                        .probe_interval
                        .saturating_mul(2)
                        .min(kernel::tcp_timing::MAX_RTO_TICKS);
                    operation.probe_due = tick.saturating_add(operation.probe_interval);
                } else {
                    if !fresh {
                        operation.rtt.backoff();
                        operation.ambiguous = true;
                    }
                    operation.attempts += 1;
                    operation.sent_at = tick;
                    operation.deadline = tick.saturating_add(operation.rtt.rto_ticks());
                }
            }
        } else if tick >= operation.deadline {
            if operation.request_acked || operation.attempts >= RETRIES {
                serial::println("TCP_ASYNC_TIMEOUT");
                return AsyncTcpProgress::Failed;
            }
            let sent = match operation.phase {
                AsyncTcpPhase::Resolve => self.send_arp_request(operation.next_hop),
                AsyncTcpPhase::Syn { mac } => self
                    .send_tcp_with_window(
                        mac,
                        operation.target,
                        operation.local_port,
                        operation.remote_port,
                        operation.initial_seq,
                        operation.crossed_next.unwrap_or(0),
                        if operation.crossed_next.is_some() {
                            0x12
                        } else {
                            0x02
                        },
                        &[],
                        ASYNC_TCP_BUFFER_CAPACITY as u16,
                    )
                    .is_some(),
                AsyncTcpPhase::Response { .. } => false,
            };
            if !sent {
                return AsyncTcpProgress::Failed;
            }
            operation.attempts += 1;
            let delay = if matches!(operation.phase, AsyncTcpPhase::Resolve) {
                ASYNC_TCP_RETRY_TICKS
            } else {
                operation.rtt.backoff()
            };
            operation.deadline = tick.saturating_add(delay);
        }
        self.async_tcp = Some(operation);
        AsyncTcpProgress::Pending
    }

    fn stream_slot(&self, peer: TcpServerPeer) -> Option<usize> {
        self.passive_streams
            .iter()
            .position(|slot| slot.is_some_and(|operation| operation.peer == peer))
    }

    fn stream_slot_for_tuple(
        &self,
        target: [u8; 4],
        remote_port: u16,
        local_port: u16,
    ) -> Option<usize> {
        self.passive_streams.iter().position(|slot| {
            slot.is_some_and(|operation| {
                operation.peer.target.to_be_bytes() == target
                    && operation.peer.remote_port == remote_port
                    && operation.peer.local_port == local_port
            })
        })
    }

    fn handshake_slot_for_tuple(
        &self,
        target: [u8; 4],
        remote_port: u16,
        local_port: u16,
    ) -> Option<usize> {
        self.passive_tcp.iter().position(|slot| {
            slot.is_some_and(|operation| {
                operation.target == target
                    && operation.remote_port == remote_port
                    && operation.local_port == local_port
            })
        })
    }

    /// Shared passive receive step: pull at most one frame within a bounded
    /// poll budget, decode it exactly once, and route it to the stream slot,
    /// handshake slot, or pending-SYN cell that owns its exact peer tuple.
    fn pump_passive_rx(&mut self, tick: u64) {
        // Preserve the next NIC frame while the single active mailbox is full.
        // The active poll runs on every coordinator advance and drains it first;
        // pulling another frame here would drop a following FIN/data burst.
        if self.active_rx.owner != PacketOwner::Free || !self.available {
            return;
        }
        let mut received = false;
        for _ in 0..PASSIVE_TCP_RX_POLLS_PER_TICK {
            if self.receive_ipv4() {
                received = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !received {
            return;
        }
        if self.active_frame_matches() {
            if self.active_rx.owner == PacketOwner::Free {
                core::mem::swap(&mut self.rx, &mut self.active_rx);
            }
            self.rx.owner = PacketOwner::Free;
            return;
        }
        let segment = self.decode_passive_segment();
        self.rx.owner = PacketOwner::Free;
        let Some(segment) = segment else {
            return;
        };
        #[cfg(feature = "network-test-faults")]
        {
            let attached_stream = self
                .stream_slot_for_tuple(segment.source, segment.remote_port, segment.local_port)
                .is_some();
            if attached_stream
                && segment.payload[..segment.len].starts_with(b"GENOS_PING_REORDER_A")
                && segment.len > PASSIVE_TCP_STREAM_BUFFER_CAPACITY
                && segment.payload[PASSIVE_TCP_STREAM_BUFFER_CAPACITY..segment.len]
                    .starts_with(b"GENOS_PING_REORDER_B")
            {
                let mut first = segment;
                first.len = PASSIVE_TCP_STREAM_BUFFER_CAPACITY;
                first.flags &= !0x01;
                let mut second = segment;
                second.sequence = second
                    .sequence
                    .wrapping_add(PASSIVE_TCP_STREAM_BUFFER_CAPACITY as u32);
                second.len = segment.len - PASSIVE_TCP_STREAM_BUFFER_CAPACITY;
                second
                    .payload
                    .copy_within(PASSIVE_TCP_STREAM_BUFFER_CAPACITY..segment.len, 0);
                serial::println("TCP_FAULT_REORDER_HELD");
                self.route_passive_segment(second, tick);
                self.route_passive_segment(first, tick);
                serial::println("TCP_FAULT_REORDER_RELEASED");
                return;
            }
        }
        self.route_passive_segment(segment, tick);
    }

    fn send_last_fin(&mut self, peer: TcpServerPeer) -> Option<()> {
        self.send_tcp_with_window(
            peer.source_mac,
            peer.target.to_be_bytes(),
            peer.local_port,
            peer.remote_port,
            peer.local_sequence,
            peer.remote_sequence,
            0x11,
            &[],
            0,
        )
    }

    fn close_active(&mut self, peer: TcpServerPeer, tick: u64, interval: u64) -> Option<()> {
        let index = self.last_ack.iter().position(Option::is_none)?;
        self.send_last_fin(peer)?;
        self.last_ack[index] = Some(LastAck {
            peer,
            attempts: 1,
            deadline: tick.saturating_add(interval),
            interval,
        });
        Some(())
    }

    fn retry_active_close(&mut self, tick: u64) {
        // At most one timer publication per pass. An expired entry either
        // leaves the table or advances its deadline before the next scan.
        let Some(index) = self
            .last_ack
            .iter()
            .position(|slot| slot.is_some_and(|op| tick >= op.deadline))
        else {
            return;
        };
        let Some(mut op) = self.last_ack[index].take() else {
            return;
        };
        if op.attempts < RETRIES && self.send_last_fin(op.peer).is_some() {
            op.attempts += 1;
            op.interval = (op.interval * 2).min(kernel::tcp_timing::MAX_RTO_TICKS);
            op.deadline = tick.saturating_add(op.interval);
            self.last_ack[index] = Some(op);
        }
    }

    fn closing(&self, target: u32, remote: u16, local: u16) -> Option<usize> {
        self.last_ack.iter().position(|slot| {
            slot.is_some_and(|op| {
                op.peer.target == target
                    && op.peer.remote_port == remote
                    && op.peer.local_port == local
            })
        })
    }

    fn waiting(&self, target: u32, remote: u16, local: u16, tick: u64) -> Option<usize> {
        self.time_wait.iter().position(|slot| {
            slot.is_some_and(|entry| {
                entry.until > tick
                    && entry.peer.target == target
                    && entry.peer.remote_port == remote
                    && entry.peer.local_port == local
            })
        })
    }

    fn expire_waits(&mut self, tick: u64) {
        for slot in &mut self.time_wait {
            if slot.is_some_and(|entry| entry.until <= tick) {
                *slot = None;
            }
        }
    }

    fn route_passive_segment(&mut self, segment: PassiveSegment, tick: u64) {
        // `receive_ipv4` already settled an exact final ACK or reset. Anything
        // else for a closing tuple must not reach a stream or open a SYN.
        if self
            .closing(
                u32::from_be_bytes(segment.source),
                segment.remote_port,
                segment.local_port,
            )
            .is_some()
        {
            return;
        }
        if let Some(index) = self.waiting(
            u32::from_be_bytes(segment.source),
            segment.remote_port,
            segment.local_port,
            tick,
        ) {
            let Some(mut entry) = self.time_wait[index] else {
                return;
            };
            // Only a retransmitted FIN ending exactly at RCV.NXT can
            // restart 2MSL. RST cannot assassinate the retained tuple.
            if segment.flags & 0x17 == 0x11
                && segment.sequence.wrapping_add(segment.len as u32 + 1) == entry.next_remote
                && (segment.acknowledgment == entry.next_local
                    || segment.acknowledgment == entry.next_local.wrapping_sub(1))
            {
                entry.until = tick.saturating_add(TIME_WAIT_TICKS);
                self.time_wait[index] = Some(entry);
                let _ = self.send_tcp_with_window(
                    entry.peer.source_mac,
                    segment.source,
                    segment.local_port,
                    segment.remote_port,
                    entry.next_local,
                    entry.next_remote,
                    0x10,
                    &[],
                    0,
                );
            }
            return;
        }
        let owner = self
            .stream_slot_for_tuple(segment.source, segment.remote_port, segment.local_port)
            .and_then(|index| self.passive_streams[index].map(|op| op.owner))
            .or_else(|| {
                self.handshake_slot_for_tuple(
                    segment.source,
                    segment.remote_port,
                    segment.local_port,
                )
                .and_then(|index| self.passive_tcp[index].map(|op| op.owner))
            });
        if let Some(owner) = owner {
            if !self.admit_owner_ingress(owner, tick) {
                return;
            }
        }
        if let Some(index) =
            self.stream_slot_for_tuple(segment.source, segment.remote_port, segment.local_port)
        {
            self.handle_stream_segment(index, &segment, tick);
            return;
        }
        if let Some(index) =
            self.handshake_slot_for_tuple(segment.source, segment.remote_port, segment.local_port)
        {
            self.handle_handshake_segment(index, &segment, tick);
            return;
        }
        if segment.flags & 0x3f == 0x02
            && segment.len == 0
            && segment.remote_port != 0
            && segment.local_port != 0
        {
            let syn = PassiveTcpSyn {
                mss: segment.mss,
                target: u32::from_be_bytes(segment.source),
                remote_port: segment.remote_port,
                local_port: segment.local_port,
                remote_sequence: segment.sequence,
                source_mac: segment.source_mac,
            };
            let duplicate = self
                .pending_syns
                .iter()
                .flatten()
                .any(|pending| pending == &syn);
            if !duplicate {
                if let Some(free) = self.pending_syns.iter().position(Option::is_none) {
                    self.pending_syns[free] = Some(syn);
                }
            }
        }
    }

    fn handle_handshake_segment(&mut self, index: usize, segment: &PassiveSegment, tick: u64) {
        let Some(mut operation) = self.passive_tcp[index] else {
            return;
        };
        if segment.flags & 0x04 != 0 {
            // SYN-RECEIVED reset authority is tied to the expected peer
            // sequence; a matching four-tuple alone cannot abort the slot.
            let expected = operation
                .remote_sequence
                .wrapping_add(1)
                .wrapping_add(operation.early.len as u32)
                .wrapping_add(u32::from(operation.early.fin));
            operation.failed |= segment.sequence == expected;
            self.passive_tcp[index] = Some(operation);
            return;
        }
        if segment.flags & 0x3f == 0x02
            && segment.sequence == operation.remote_sequence
            && segment.len == 0
        {
            // Duplicate SYNs share the scheduled SYN-ACK retransmission.
            // They cannot spend extra device work or extend this reservation's
            // deadline without consuming the bounded retry budget.
            return;
        }
        // The final handshake acknowledgment, optionally carrying the peer's
        // first bounded data segment and FIN. A fast peer sends these before
        // the coordinator can attach the stream slot, so the handshake slot
        // admits and acknowledges at most one early segment.
        let expected_sequence = operation
            .remote_sequence
            .wrapping_add(1)
            .wrapping_add(operation.early.len as u32);
        let acknowledgment_valid = segment.flags & 0x12 == 0x10
            && segment.acknowledgment == operation.local_sequence.wrapping_add(1);
        if !acknowledgment_valid || segment.sequence != expected_sequence {
            self.passive_tcp[index] = Some(operation);
            return;
        }
        operation.early.peer_window = segment.window;
        if !operation.established && segment.len == 0 && segment.flags & 0x01 == 0 {
            operation.established = true;
            self.passive_tcp[index] = Some(operation);
            return;
        }
        let mut admitted = false;
        if segment.len != 0
            && operation.early.len == 0
            && !operation.early.fin
            && segment.len <= operation.early.bytes.len()
        {
            operation.early.bytes[..segment.len].copy_from_slice(&segment.payload[..segment.len]);
            operation.early.len = segment.len;
            admitted = true;
        }
        if segment.flags & 0x01 != 0 && !operation.early.fin && (segment.len == 0 || admitted) {
            operation.early.fin = true;
            admitted = true;
        }
        if admitted {
            operation.established = true;
            operation.deadline = tick.saturating_add(PASSIVE_TCP_RETRY_TICKS);
            let acknowledgment = operation
                .remote_sequence
                .wrapping_add(1)
                .wrapping_add(operation.early.len as u32)
                .wrapping_add(u32::from(operation.early.fin));
            if self
                .send_tcp(
                    operation.source_mac,
                    operation.target,
                    operation.local_port,
                    operation.remote_port,
                    operation.local_sequence.wrapping_add(1),
                    acknowledgment,
                    0x10,
                    &[],
                )
                .is_none()
            {
                operation.failed = true;
            }
        }
        self.passive_tcp[index] = Some(operation);
    }

    fn poll_tcp_passive(&mut self, tick: u64) -> PassiveTcpProgress {
        if !self.available {
            return PassiveTcpProgress::Idle;
        }
        self.pump_passive_rx(tick);
        self.retry_active_close(tick);
        let mut any_active = false;
        // One rotation spans both event classes. Refilling a low handshake or
        // SYN cell cannot postpone already queued work in either array. Every
        // occupied cell is visited within eight polls even under continuous
        // completion/refill, without expanding the fixed receive/work budget.
        let cells = 2 * PASSIVE_TCP_HANDSHAKE_SLOTS;
        for offset in 0..cells {
            let index = (self.passive_admission_cursor + offset) % cells;
            if index >= PASSIVE_TCP_HANDSHAKE_SLOTS {
                if let Some(syn) = self.pending_syns[index - PASSIVE_TCP_HANDSHAKE_SLOTS].take() {
                    self.passive_admission_cursor = (index + 1) % cells;
                    return PassiveTcpProgress::Syn(syn);
                }
                continue;
            }
            let Some(mut operation) = self.passive_tcp[index] else {
                continue;
            };
            any_active = true;
            if operation.failed {
                self.passive_tcp[index] = None;
                self.passive_admission_cursor = (index + 1) % cells;
                return PassiveTcpProgress::Failed(handshake_failure(&operation));
            }
            if operation.established {
                self.passive_tcp[index] = None;
                self.passive_admission_cursor = (index + 1) % cells;
                return PassiveTcpProgress::Established(
                    TcpServerPeer {
                        target: u32::from_be_bytes(operation.target),
                        remote_port: operation.remote_port,
                        local_port: operation.local_port,
                        remote_sequence: operation.remote_sequence.wrapping_add(1),
                        local_sequence: operation.local_sequence.wrapping_add(1),
                        source_mac: operation.source_mac,
                    },
                    operation.early,
                );
            }
            if tick >= operation.deadline {
                if operation.attempts >= RETRIES || self.send_passive_syn_ack(operation).is_none() {
                    self.passive_tcp[index] = None;
                    self.passive_admission_cursor = (index + 1) % cells;
                    return PassiveTcpProgress::Failed(handshake_failure(&operation));
                }
                operation.attempts += 1;
                operation.early.syn_loss = true;
                operation.deadline = tick.saturating_add(PASSIVE_TCP_RETRY_TICKS);
                self.passive_tcp[index] = Some(operation);
            }
        }
        if any_active {
            PassiveTcpProgress::Pending
        } else {
            PassiveTcpProgress::Idle
        }
    }

    fn passive_owner_count(&self, owner: SocketOwner) -> usize {
        self.passive_tcp
            .iter()
            .flatten()
            .filter(|op| op.owner == owner)
            .count()
            + self
                .passive_streams
                .iter()
                .flatten()
                .filter(|op| op.owner == owner)
                .count()
    }

    fn start_tcp_passive(&mut self, syn: PassiveTcpSyn, owner: SocketOwner, tick: u64) -> bool {
        if self
            .closing(syn.target, syn.remote_port, syn.local_port)
            .is_some()
        {
            return false;
        }
        if self
            .waiting(syn.target, syn.remote_port, syn.local_port, tick)
            .is_some()
        {
            return false;
        }
        if self.passive_owner_count(owner) >= PASSIVE_TCP_PER_OWNER_BUDGET {
            serial::trace::println("TCP_PASSIVE_OWNER_BUDGET_REFUSED");
            return false;
        }
        if self
            .async_tcp
            .is_some_and(|op| op.local_port == syn.local_port)
            || !self.available
            || syn.target == 0
            || syn.remote_port == 0
            || syn.local_port == 0
        {
            return false;
        }
        let target = syn.target.to_be_bytes();
        if self
            .stream_slot_for_tuple(target, syn.remote_port, syn.local_port)
            .is_some()
            || self
                .handshake_slot_for_tuple(target, syn.remote_port, syn.local_port)
                .is_some()
        {
            return false;
        }
        let Some(index) = self.passive_tcp.iter().position(Option::is_none) else {
            return false;
        };
        let Some(local_sequence) = self.next_id(
            0x90a0_b0c0u32
                ^ syn.target
                ^ (u32::from(syn.local_port) << 16 | u32::from(syn.remote_port))
                ^ syn.remote_sequence.rotate_left(13),
        ) else {
            return false;
        };
        let operation = PassiveTcpOperation {
            owner,
            target,
            remote_port: syn.remote_port,
            local_port: syn.local_port,
            remote_sequence: syn.remote_sequence,
            local_sequence,
            source_mac: syn.source_mac,
            established: false,
            failed: false,
            early: EarlyStreamData {
                mss: syn.mss,
                ..EarlyStreamData::empty()
            },
            attempts: 1,
            deadline: tick.saturating_add(PASSIVE_TCP_RETRY_TICKS),
        };
        if self.send_passive_syn_ack(operation).is_none() {
            return false;
        }
        self.passive_tcp[index] = Some(operation);
        true
    }

    fn reject_tcp_syn(&mut self, syn: PassiveTcpSyn) {
        let _ = self.send_tcp(
            syn.source_mac,
            syn.target.to_be_bytes(),
            syn.local_port,
            syn.remote_port,
            0,
            syn.remote_sequence.wrapping_add(1),
            0x14,
            &[],
        );
    }

    fn reject_tcp_peer(&mut self, peer: TcpServerPeer) {
        let _ = self.send_tcp(
            peer.source_mac,
            peer.target.to_be_bytes(),
            peer.local_port,
            peer.remote_port,
            peer.local_sequence,
            peer.remote_sequence,
            0x14,
            &[],
        );
    }

    fn cancel_tcp_passive(&mut self, failure: PassiveTcpFailure) {
        let Some(index) = self.handshake_slot_for_tuple(
            failure.target.to_be_bytes(),
            failure.remote_port,
            failure.local_port,
        ) else {
            return;
        };
        if let Some(operation) = self.passive_tcp[index].take() {
            let _ = self.send_tcp(
                operation.source_mac,
                operation.target,
                operation.local_port,
                operation.remote_port,
                operation.local_sequence.wrapping_add(1),
                operation.remote_sequence.wrapping_add(1),
                0x14,
                &[],
            );
        }
    }

    fn start_tcp_passive_stream(
        &mut self,
        peer: TcpServerPeer,
        early: EarlyStreamData,
        owner: SocketOwner,
        tick: u64,
    ) -> bool {
        if self
            .closing(peer.target, peer.remote_port, peer.local_port)
            .is_some()
        {
            return false;
        }
        if self
            .waiting(peer.target, peer.remote_port, peer.local_port, tick)
            .is_some()
        {
            return false;
        }
        if self.passive_owner_count(owner) >= PASSIVE_TCP_PER_OWNER_BUDGET {
            serial::trace::println("TCP_PASSIVE_OWNER_BUDGET_REFUSED");
            return false;
        }
        if self
            .async_tcp
            .is_some_and(|op| op.local_port == peer.local_port)
            || !self.available
            || early.len > PASSIVE_TCP_STREAM_BUFFER_CAPACITY
            || self
                .stream_slot_for_tuple(peer.target.to_be_bytes(), peer.remote_port, peer.local_port)
                .is_some()
        {
            return false;
        }
        let Some(index) = self.passive_streams.iter().position(Option::is_none) else {
            return false;
        };
        // Bytes and a FIN acknowledged by the handshake slot seed the stream
        // exactly once, so the peer's already-acknowledged early segment is
        // delivered instead of silently discarded.
        let mut receive = [0; PASSIVE_TCP_STREAM_BUFFER_CAPACITY];
        receive[..early.len].copy_from_slice(&early.bytes[..early.len]);
        let rtt = if early.syn_loss {
            kernel::tcp_timing::RtoEstimator::after_syn_loss()
        } else {
            kernel::tcp_timing::RtoEstimator::new()
        };
        self.passive_streams[index] = Some(PassiveTcpStreamOperation {
            owner,
            peer,
            remote_sequence: peer
                .remote_sequence
                .wrapping_add(early.len as u32)
                .wrapping_add(u32::from(early.fin)),
            local_sequence: peer.local_sequence,
            receive,
            receive_len: early.len,
            deferred: kernel::tcp_reassembly::TcpReassembly::new(),
            receive_right_edge: peer
                .remote_sequence
                .wrapping_add(PASSIVE_TCP_RECEIVE_CAPACITY as u32)
                .wrapping_add(u32::from(early.fin)),
            send: [0; PASSIVE_TCP_STREAM_BUFFER_CAPACITY],
            send_len: 0,
            send_flight: 0,
            retry_prefix: 0,
            send_rtt_eligible: false,
            send_completed: false,
            reserve_wait: false,
            fin_sent: false,
            fin_acked: false,
            peer_fin: early.fin,
            peer_fin_pending: early.fin,
            reset: false,
            failed: false,
            attempts: 0,
            deadline: tick.saturating_add(PASSIVE_TCP_STREAM_IDLE_TICKS),
            sent_at: tick,
            rto_ticks: rtt.rto_ticks(),
            rtt,
            peer_window: early.peer_window,
            window_sequence: peer.remote_sequence,
            window_acknowledgment: peer.local_sequence,
            persist_deadline: tick.saturating_add(PASSIVE_TCP_RETRY_TICKS),
            persist_attempts: 0,
            persist_probe_outstanding: false,
            persist_byte_sent: false,
            challenge_ack_tick: None,
            mss: early.mss,
            duplicate_acks: 0,
            recovering: false,
            last_data_tick: tick,
            congestion_window: early.mss * if early.syn_loss { 1 } else { 2 },
            slow_start_threshold: PASSIVE_TCP_MAX_CWND,
            stream_received_bytes: early.len as u64,
            stream_sent_bytes: 0,
        });
        self.tcp_service_started.get_or_insert(tick);
        self.tcp_payload_bytes = self.tcp_payload_bytes.saturating_add(early.len as u64);
        self.tcp_max_buffered = self.tcp_max_buffered.max(early.len);
        true
    }

    fn duplicate_ack(&mut self, op: &mut PassiveTcpStreamOperation, tick: u64) {
        if op.recovering {
            op.congestion_window = (op.congestion_window + op.mss).min(PASSIVE_TCP_MAX_CWND);
            return;
        }
        if op.attempts != 1 || op.persist_byte_sent || tick >= op.deadline {
            return;
        }
        op.duplicate_acks += 1;
        if op.duplicate_acks != 3 {
            return;
        }
        let len = op.send_flight.min(op.mss).min(usize::from(op.peer_window));
        if self
            .send_tcp_with_window(
                op.peer.source_mac,
                op.peer.target.to_be_bytes(),
                op.peer.local_port,
                op.peer.remote_port,
                op.local_sequence,
                op.remote_sequence,
                0x18,
                &op.send[..len],
                receive_window(op),
            )
            .is_none()
        {
            op.failed = true;
            return;
        }
        op.slow_start_threshold = (op.send_flight / 2).max(2 * op.mss);
        op.congestion_window = (op.slow_start_threshold + 3 * op.mss).min(PASSIVE_TCP_MAX_CWND);
        op.recovering = true;
        op.send_rtt_eligible = false;
        op.attempts += 1;
        op.sent_at = tick;
        op.last_data_tick = tick;
        op.deadline = tick.saturating_add(op.rto_ticks);
        op.retry_prefix = op.send_flight;
        self.tcp_retransmissions = self.tcp_retransmissions.saturating_add(1);
        self.tcp_congestion_events = self.tcp_congestion_events.saturating_add(1);
    }

    fn handle_stream_segment(&mut self, index: usize, segment: &PassiveSegment, tick: u64) {
        let Some(mut operation) = self.passive_streams[index] else {
            return;
        };
        if segment.flags & 0x04 != 0 {
            if segment.sequence == operation.remote_sequence {
                operation.reset = true;
            } else if sequence_in_window(
                segment.sequence,
                operation.remote_sequence,
                receive_window(&operation),
            ) && operation.challenge_ack_tick != Some(tick)
            {
                // RFC 9293 / RFC 5961: challenge an in-window reset, ignore
                // an out-of-window reset. At most one challenge per tick.
                let _ = self.send_stream_ack(&operation);
                operation.challenge_ack_tick = Some(tick);
            }
            self.passive_streams[index] = Some(operation);
            return;
        }
        if segment.flags & 0x02 != 0 {
            if operation.challenge_ack_tick != Some(tick) {
                let _ = self.send_stream_ack(&operation);
                operation.challenge_ack_tick = Some(tick);
                self.passive_streams[index] = Some(operation);
            }
            return;
        }
        let window = receive_window(&operation);
        // RFC 9293: a segment may start before RCV.NXT while its suffix is
        // inside the receive window. Validate that overlap before trimming;
        // an old prefix must not discard new bytes or authorize a wholly old ACK.
        let sequence_valid =
            sequence_in_window(segment.sequence, operation.remote_sequence, window)
                || (window != 0
                    && (segment.len != 0 || segment.flags & 0x01 != 0)
                    && sequence_after(operation.remote_sequence, segment.sequence)
                    && operation.remote_sequence.wrapping_sub(segment.sequence)
                        < segment.len as u32 + u32::from(segment.flags & 0x01 != 0));
        let mut acknowledgment_valid = false;
        let answering_probe =
            operation.persist_probe_outstanding && segment.sequence == operation.remote_sequence;
        if segment.flags & 0x10 != 0 && sequence_valid {
            if segment.acknowledgment == operation.local_sequence {
                if operation.send_flight != 0
                    && segment.flags == 0x10
                    && segment.len == 0
                    && segment.sequence == operation.remote_sequence
                    && segment.window != 0
                    && segment.window == operation.peer_window
                {
                    self.duplicate_ack(&mut operation, tick);
                } else {
                    operation.duplicate_acks = 0;
                }
                acknowledgment_valid = true;
            } else if (operation.send_flight != 0 || operation.persist_byte_sent)
                && segment
                    .acknowledgment
                    .wrapping_sub(operation.local_sequence)
                    <= operation
                        .send_flight
                        .max(usize::from(operation.persist_byte_sent)) as u32
            {
                // RFC 9293: SND.UNA < SEG.ACK <= SND.NXT, including a
                // prefix ACK across sequence wrap. Queued but unsent bytes
                // cannot be acknowledged. Only retire the acknowledged prefix.
                let acknowledged = segment
                    .acknowledgment
                    .wrapping_sub(operation.local_sequence)
                    as usize;
                let probe_ack = operation.send_flight == 0;
                let flight_complete = probe_ack || acknowledged == operation.send_flight;
                operation.duplicate_acks = 0;
                if operation.recovering {
                    operation.congestion_window = operation.slow_start_threshold;
                    operation.recovering = false;
                } else if flight_complete && !probe_ack && !operation.persist_byte_sent {
                    let sample = tick.saturating_sub(operation.sent_at).max(1);
                    self.tcp_max_ack_latency = self.tcp_max_ack_latency.max(sample);
                    // Keep the original flight's transmission history across
                    // partial ACKs. Karn's rule still excludes a sample if any
                    // part of that flight was retransmitted.
                    if operation.attempts == 1 && operation.send_rtt_eligible {
                        operation.rto_ticks = operation.rtt.sample(sample);
                    }
                    // Retain the bounded profile's one increase per completed
                    // flight; splitting an ACK must not multiply cwnd growth.
                    let additive_step = (operation.mss * operation.mss)
                        .checked_div(operation.congestion_window.max(1))
                        .unwrap_or(1)
                        .max(1);
                    operation.congestion_window =
                        if operation.congestion_window < operation.slow_start_threshold {
                            operation.congestion_window.saturating_add(operation.mss)
                        } else {
                            operation.congestion_window.saturating_add(additive_step)
                        }
                        .min(PASSIVE_TCP_MAX_CWND);
                    self.tcp_max_cwnd = self.tcp_max_cwnd.max(operation.congestion_window);
                }
                operation.local_sequence = segment.acknowledgment;
                operation.stream_sent_bytes = operation
                    .stream_sent_bytes
                    .saturating_add(acknowledged as u64);
                self.tcp_max_stream_bytes = self.tcp_max_stream_bytes.max(
                    operation
                        .stream_received_bytes
                        .max(operation.stream_sent_bytes),
                );
                operation
                    .send
                    .copy_within(acknowledged..operation.send_len, 0);
                operation.send_len -= acknowledged;
                operation.send[operation.send_len..].fill(0);
                operation.send_flight = operation.send_flight.saturating_sub(acknowledged);
                operation.retry_prefix = operation.retry_prefix.saturating_sub(acknowledged);
                operation.send_completed = operation.send_len == 0;
                if flight_complete {
                    operation.attempts = 0;
                    operation.persist_byte_sent = false;
                    operation.persist_probe_outstanding = false;
                    refresh_stream_idle(&mut operation, tick);
                } else if operation.peer_window != 0 {
                    // RFC 6298 section 5.3: only new data ACKs restart the
                    // timer. Preserve retry exhaustion and RTT ambiguity for
                    // the remaining suffix of this same flight.
                    operation.deadline = tick.saturating_add(operation.rto_ticks);
                    operation.retry_prefix = operation.send_flight;
                }
                acknowledgment_valid = true;
            } else if operation.fin_sent
                && !operation.fin_acked
                && segment.acknowledgment == operation.local_sequence.wrapping_add(1)
            {
                operation.local_sequence = segment.acknowledgment;
                operation.fin_acked = true;
                operation.attempts = 0;
                refresh_stream_idle(&mut operation, tick);
                acknowledgment_valid = true;
            }
            if acknowledgment_valid
                && (sequence_after(segment.sequence, operation.window_sequence)
                    || (segment.sequence == operation.window_sequence
                        && !sequence_after(
                            operation.window_acknowledgment,
                            segment.acknowledgment,
                        )))
            {
                let previous_window = operation.peer_window;
                operation.peer_window = segment.window;
                operation.window_sequence = segment.sequence;
                operation.window_acknowledgment = segment.acknowledgment;
                if operation.send_len != 0 && previous_window != 0 && operation.peer_window == 0 {
                    // A contracted zero window suspends ordinary data retries,
                    // including bytes already transmitted. Keep their exact
                    // high-water mark and retry history; persist probes neither
                    // abandon ownership nor infer congestion from flow control.
                    operation.persist_deadline = tick.saturating_add(operation.rto_ticks);
                    operation.persist_attempts = 0;
                    operation.persist_probe_outstanding = false;
                    operation.send_rtt_eligible = false;
                    operation.deadline = tick.saturating_add(
                        PASSIVE_TCP_STREAM_IDLE_TICKS.max(operation.rto_ticks.saturating_add(1)),
                    );
                } else if previous_window == 0
                    && operation.peer_window != 0
                    && operation.send_len != 0
                {
                    // Resume outstanding or queued bytes before evaluating
                    // the old persist silence deadline, even when this ACK
                    // drained the flight. Preserve prior loss/RTT history.
                    operation.deadline = tick.saturating_add(operation.rto_ticks);
                    operation.retry_prefix = operation.send_flight;
                    operation.persist_probe_outstanding = false;
                }
                // A valid response to an outstanding zero-window probe proves
                // the peer is responsive. RFC 9293 requires persistence while
                // it keeps answering; unsolicited duplicate ACKs do not buy
                // lifetime. Application cancellation still releases the slot.
                if answering_probe && operation.send_len != 0 && operation.peer_window == 0 {
                    operation.deadline = operation
                        .persist_deadline
                        .saturating_add(PASSIVE_TCP_STREAM_IDLE_TICKS);
                    operation.persist_probe_outstanding = false;
                }
            }
        }

        let mut acknowledge = false;
        if (segment.len != 0 || segment.flags & 0x01 != 0) && !acknowledgment_valid {
            // Duplicate / out-of-window bytes never mutate state, but the
            // current ACK lets a peer recover from a lost acknowledgment.
            let _ = self.send_stream_ack(&operation);
            self.passive_streams[index] = Some(operation);
            return;
        }
        if (operation.peer_fin
            || operation.deferred.fin_sequence() == Some(operation.remote_sequence.wrapping_sub(1)))
            && (segment.len != 0 || segment.flags & 0x01 != 0)
        {
            let _ = self.send_stream_ack(&operation);
            self.passive_streams[index] = Some(operation);
            return;
        }
        if receive_window(&operation) == 0 && (segment.len != 0 || segment.flags & 0x01 != 0) {
            let _ = self.send_stream_ack(&operation);
            self.passive_streams[index] = Some(operation);
            return;
        }
        let mut trimmed = *segment;
        let skip = if sequence_after(operation.remote_sequence, segment.sequence) {
            operation.remote_sequence.wrapping_sub(segment.sequence) as usize
        } else {
            0
        };
        let skip = skip.min(segment.len);
        trimmed.payload.copy_within(skip..segment.len, 0);
        trimmed.sequence = trimmed.sequence.wrapping_add(skip as u32);
        trimmed.len -= skip;
        let offset = trimmed.sequence.wrapping_sub(operation.remote_sequence) as usize;
        let admitted = trimmed.len.min(usize::from(window).saturating_sub(offset));
        // A FIN occupies sequence space too; clipping bytes cannot move it
        // forward to the end of the admitted prefix.
        if admitted != trimmed.len || offset.saturating_add(trimmed.len) >= usize::from(window) {
            trimmed.flags &= !0x01;
        }
        trimmed.len = admitted;
        let segment = &trimmed;
        if segment.len != 0 || segment.flags & 0x01 != 0 {
            let fin_was_deferred = operation.deferred.fin_sequence().is_some();
            let mut prefix = 0;
            if segment.sequence == operation.remote_sequence && operation.receive_len == 0 {
                // Deliver an initial contiguous prefix directly. Held bytes
                // always win overlaps, even when sparse intervals have gaps.
                prefix = segment.len.min(operation.receive.len());
                if let Some(first) = operation.deferred.first_sequence() {
                    prefix = prefix.min(first.wrapping_sub(segment.sequence) as usize);
                }
                if let Some(fin) = operation.deferred.fin_sequence() {
                    prefix = prefix.min(fin.wrapping_sub(segment.sequence) as usize);
                }
                operation.receive[..prefix].copy_from_slice(&segment.payload[..prefix]);
                operation.receive_len = prefix;
                operation.remote_sequence = operation.remote_sequence.wrapping_add(prefix as u32);
            }
            let admitted = operation.deferred.insert(
                operation.remote_sequence,
                segment.sequence.wrapping_add(prefix as u32),
                &segment.payload[prefix..segment.len],
                segment.flags & 0x01 != 0,
            );
            let added = prefix + admitted.accepted;
            operation.stream_received_bytes =
                operation.stream_received_bytes.saturating_add(added as u64);
            self.tcp_payload_bytes = self.tcp_payload_bytes.saturating_add(added as u64);
            if added != 0 {
                refresh_stream_idle(&mut operation, tick);
            }
            let contiguous = operation.deferred.contiguous_end(operation.remote_sequence);
            if contiguous != operation.remote_sequence && prefix != 0 {
                self.tcp_reordered_segments = self.tcp_reordered_segments.saturating_add(1);
            }
            operation.remote_sequence = contiguous;
            if operation.deferred.consume_fin(operation.remote_sequence) {
                operation.remote_sequence = operation.remote_sequence.wrapping_add(1);
                refresh_stream_idle(&mut operation, tick);
            }
            if !fin_was_deferred {
                publish_stream_eof(&mut operation);
            }
            self.tcp_max_buffered = self
                .tcp_max_buffered
                .max(operation.receive_len + operation.deferred.len());
            self.tcp_max_stream_bytes = self
                .tcp_max_stream_bytes
                .max(operation.stream_received_bytes);
            acknowledge = true;
        }
        if acknowledge
            && self
                .send_tcp_with_window(
                    operation.peer.source_mac,
                    operation.peer.target.to_be_bytes(),
                    operation.peer.local_port,
                    operation.peer.remote_port,
                    stream_send_next(&operation),
                    operation.remote_sequence,
                    0x10,
                    &[],
                    receive_window(&operation),
                )
                .is_none()
        {
            operation.failed = true;
        }
        self.passive_streams[index] = Some(operation);
    }

    fn poll_tcp_passive_stream(&mut self, tick: u64) -> PassiveTcpStreamProgress {
        self.maybe_report_regression_budgets(tick);
        self.pump_passive_rx(tick);
        let mut any_active = false;
        for offset in 0..PASSIVE_TCP_STREAM_SLOTS {
            let index = (self.passive_stream_cursor + offset) % PASSIVE_TCP_STREAM_SLOTS;
            let Some(operation) = self.passive_streams[index].as_ref() else {
                continue;
            };
            let mut operation = *operation;
            any_active = true;
            if operation.reset {
                self.passive_streams[index] = None;
                self.passive_stream_cursor = (index + 1) % PASSIVE_TCP_STREAM_SLOTS;
                return PassiveTcpStreamProgress::Reset(operation.peer);
            }
            if operation.failed {
                self.passive_streams[index] = None;
                self.passive_stream_cursor = (index + 1) % PASSIVE_TCP_STREAM_SLOTS;
                return PassiveTcpStreamProgress::Failed(operation.peer);
            }
            if tick >= operation.deadline
                && (operation.send_flight == 0 || operation.peer_window == 0)
                && !(operation.fin_sent && !operation.fin_acked)
            {
                let _ = self.send_tcp(
                    operation.peer.source_mac,
                    operation.peer.target.to_be_bytes(),
                    operation.peer.local_port,
                    operation.peer.remote_port,
                    stream_send_next(&operation),
                    operation.remote_sequence,
                    0x14,
                    &[],
                );
                self.passive_streams[index] = None;
                self.passive_stream_cursor = (index + 1) % PASSIVE_TCP_STREAM_SLOTS;
                return PassiveTcpStreamProgress::Failed(operation.peer);
            }
            if operation.send_len != 0
                && (operation.peer_window == 0
                    || operation.send_flight == 0
                    || ((operation.attempts == 1 || operation.recovering)
                        && tick < operation.deadline))
            {
                // Queue ownership remains with this exact stream while the
                // peer window is zero. Publish at most one new segment per
                // scheduler pass, subtracting bytes already outstanding from
                // both window limits. Later publications never restart the
                // oldest byte's timer or replenish its retry budget.
                if stream_send_allowance(&operation) != 0 {
                    if !self.transmit_stream_flight(&mut operation, tick) {
                        operation.failed = true;
                    }
                } else if operation.peer_window == 0 && tick >= operation.persist_deadline {
                    // Probe the first owned unacknowledged byte at SND.UNA.
                    // Preserve the transmitted prefix when ordinary bytes were
                    // already outstanding. Without a flight only this one
                    // emitted byte gains ACK authority. Silence still expires
                    // the slot, while valid probe responses renew persistence.
                    // Probes do not count as congestion loss/data retries.
                    if self
                        .send_tcp_with_window(
                            operation.peer.source_mac,
                            operation.peer.target.to_be_bytes(),
                            operation.peer.local_port,
                            operation.peer.remote_port,
                            operation.local_sequence,
                            operation.remote_sequence,
                            0x10,
                            &operation.send[..1],
                            receive_window(&operation),
                        )
                        .is_none()
                    {
                        operation.failed = true;
                    }
                    operation.persist_byte_sent = !operation.failed;
                    operation.persist_probe_outstanding = !operation.failed;
                    operation.persist_attempts = (operation.persist_attempts + 1).min(6);
                    operation.persist_deadline = tick.saturating_add(
                        operation
                            .rto_ticks
                            .saturating_mul(1 << operation.persist_attempts)
                            .min(kernel::tcp_timing::MAX_RTO_TICKS),
                    );
                }
                self.passive_streams[index] = Some(operation);
            }
            if tick >= operation.deadline {
                let retry = if operation.send_flight != 0 {
                    Some((
                        0x18,
                        operation
                            .retry_prefix
                            .min(operation.mss)
                            .min(usize::from(operation.peer_window)),
                    ))
                } else if operation.fin_sent && !operation.fin_acked {
                    Some((0x11, 0))
                } else {
                    None
                };
                if let Some((flags, payload_len)) = retry {
                    let payload = operation.send;
                    if operation.attempts >= RETRIES
                        || self
                            .send_tcp_with_window(
                                operation.peer.source_mac,
                                operation.peer.target.to_be_bytes(),
                                operation.peer.local_port,
                                operation.peer.remote_port,
                                operation.local_sequence,
                                operation.remote_sequence,
                                flags,
                                &payload[..payload_len],
                                receive_window(&operation),
                            )
                            .is_none()
                    {
                        self.passive_streams[index] = None;
                        self.passive_stream_cursor = (index + 1) % PASSIVE_TCP_STREAM_SLOTS;
                        return PassiveTcpStreamProgress::Failed(operation.peer);
                    }
                    self.tcp_retransmissions = self.tcp_retransmissions.saturating_add(1);
                    if operation.attempts == 1 {
                        operation.slow_start_threshold =
                            (operation.send_flight / 2).max(2 * operation.mss);
                    }
                    operation.duplicate_acks = 0;
                    operation.recovering = false;
                    operation.last_data_tick = tick;
                    operation.congestion_window = operation.mss;
                    self.tcp_min_cwnd = self.tcp_min_cwnd.min(operation.congestion_window);
                    self.tcp_congestion_events = self.tcp_congestion_events.saturating_add(1);
                    serial::println("TCP_CONGESTION_BACKOFF");
                    operation.attempts += 1;
                    operation.sent_at = tick;
                    operation.rto_ticks = operation.rtt.backoff();
                    operation.deadline = tick.saturating_add(operation.rto_ticks);
                    // Everything already published will be at least one new
                    // RTO old at the next deadline; no post-loss append occurs.
                    operation.retry_prefix = operation.send_flight;
                    self.passive_streams[index] = Some(operation);
                }
            }
            if operation.reserve_wait && operation.peer_fin && operation.fin_acked {
                let Some(slot) = self.time_wait.iter_mut().find(|slot| slot.is_none()) else {
                    return PassiveTcpStreamProgress::Pending;
                };
                *slot = Some(TimeWait {
                    peer: operation.peer,
                    next_local: operation.local_sequence,
                    next_remote: operation.remote_sequence,
                    until: tick.saturating_add(TIME_WAIT_TICKS),
                });
                operation.reserve_wait = false;
                self.passive_streams[index] = Some(operation);
            }
            if operation.receive_len != 0 {
                self.passive_stream_cursor = (index + 1) % PASSIVE_TCP_STREAM_SLOTS;
                return PassiveTcpStreamProgress::Received {
                    peer: operation.peer,
                    bytes: operation.receive,
                    len: operation.receive_len,
                };
            }
            if operation.send_completed {
                self.passive_stream_cursor = (index + 1) % PASSIVE_TCP_STREAM_SLOTS;
                return PassiveTcpStreamProgress::SendComplete(operation.peer);
            }
            if operation.peer_fin && operation.fin_sent && operation.fin_acked {
                self.tcp_service_finished = tick;
                self.passive_stream_cursor = (index + 1) % PASSIVE_TCP_STREAM_SLOTS;
                return PassiveTcpStreamProgress::Closed(operation.peer);
            }
            if operation.peer_fin_pending {
                self.passive_stream_cursor = (index + 1) % PASSIVE_TCP_STREAM_SLOTS;
                return PassiveTcpStreamProgress::PeerClosed(operation.peer);
            }
        }
        if any_active {
            PassiveTcpStreamProgress::Pending
        } else {
            PassiveTcpStreamProgress::Idle
        }
    }

    fn maybe_report_regression_budgets(&mut self, tick: u64) {
        #[cfg(feature = "network-test-faults")]
        {
            if self.regression_reported || self.tcp_service_finished == 0 {
                return;
            }
            let Some(started) = self.tcp_service_started else {
                return;
            };
            let elapsed = self.tcp_service_finished.saturating_sub(started).max(1);
            let device = crate::network_device::metrics();
            let device_frames = device.rx_frames.saturating_add(device.tx_frames);
            let interrupt_completions = device
                .rx_interrupt_completions
                .saturating_add(device.tx_interrupt_completions);
            let throughput = self.tcp_payload_bytes.saturating_mul(1_000) / elapsed;
            let within_budget = self.tcp_retransmissions >= 1
                && self.tcp_retransmissions <= 12
                && self.tcp_reordered_segments >= 1
                && self.tcp_max_buffered <= PASSIVE_TCP_RECEIVE_CAPACITY
                && self.tcp_max_stream_bytes >= PASSIVE_TCP_MAX_CWND as u64
                && self.tcp_congestion_events >= 3
                && self.tcp_min_cwnd == PASSIVE_TCP_MSS
                && self.tcp_max_cwnd > PASSIVE_TCP_MSS
                && self.tcp_max_cwnd <= PASSIVE_TCP_MAX_CWND
                && self.tcp_max_ack_latency <= PASSIVE_TCP_RETRY_TICKS * 4
                && elapsed <= PASSIVE_TCP_STREAM_IDLE_TICKS * 4
                && throughput > 0
                && device.interrupts > 0
                && device.rx_interrupt_completions > 0
                && device.tx_interrupt_completions > 0
                && device.recovery_completions <= device_frames / 16 + 1
                && interrupt_completions > device.recovery_completions.saturating_mul(8)
                && device_frames > 0
                && device.queue_notifications <= device_frames.saturating_mul(3)
                && device.recovery_polls <= device_frames.saturating_mul(128);
            if !within_budget || !tcp_profile_probe() {
                return;
            }
            if !self.regression_sample_reported
                && self.tcp_max_stream_bytes >= PASSIVE_TCP_MAX_CWND as u64
            {
                self.regression_sample_reported = true;
                serial::print("NETWORK_MEMORY_SAMPLE stack_bytes=");
                serial::print_u64(core::mem::size_of::<NetworkStack>() as u64);
                serial::print(" reserved_dma_bytes=");
                serial::print_u64(crate::network_device::reserved_dma_bytes() as u64);
                serial::print(" active_streams=");
                serial::print_u64(
                    self.passive_streams
                        .iter()
                        .filter(|slot| slot.is_some())
                        .count() as u64,
                );
                serial::print(" pending_syns=");
                serial::print_u64(
                    self.pending_syns
                        .iter()
                        .filter(|slot| slot.is_some())
                        .count() as u64,
                );
                let (rx, tx) = crate::network_device::queue_high_water();
                serial::print(" rx_batch_max=");
                serial::print_u64(rx);
                serial::print(" tx_outstanding_max=");
                serial::print_u64(tx);
                serial::println("");
                serial::print("NETWORK_REGRESSION_SAMPLE bytes=");
                serial::print_u64(self.tcp_payload_bytes);
                serial::print(" elapsed=");
                serial::print_u64(elapsed);
                serial::print(" retrans=");
                serial::print_u64(self.tcp_retransmissions);
                serial::print(" reorder=");
                serial::print_u64(self.tcp_reordered_segments);
                serial::print(" max_stream=");
                serial::print_u64(self.tcp_max_stream_bytes);
                serial::print(" congestion=");
                serial::print_u64(self.tcp_congestion_events);
                serial::print(" cwnd_min=");
                serial::print_u64(self.tcp_min_cwnd as u64);
                serial::print(" cwnd_max=");
                serial::print_u64(self.tcp_max_cwnd as u64);
                serial::print(" ack=");
                serial::print_u64(self.tcp_max_ack_latency);
                serial::print(" irqs=");
                serial::print_u64(device.interrupts);
                serial::print(" rx_irq=");
                serial::print_u64(device.rx_interrupt_completions);
                serial::print(" tx_irq=");
                serial::print_u64(device.tx_interrupt_completions);
                serial::print(" recovery=");
                serial::print_u64(device.recovery_completions);
                serial::print(" polls=");
                serial::print_u64(device.recovery_polls);
                serial::print(" frames=");
                serial::print_u64(device_frames);
                serial::print(" notifications=");
                serial::print_u64(device.queue_notifications);
                serial::println("");
            }
            self.regression_reported = true;
            serial::print("NETWORK_REGRESSION_BUDGET_OK bytes=");
            serial::print_u64(self.tcp_payload_bytes);
            serial::print(" elapsed_ticks=");
            serial::print_u64(elapsed);
            serial::print(" throughput_milli_bytes_per_tick=");
            serial::print_u64(throughput);
            serial::print(" max_ack_ticks=");
            serial::print_u64(self.tcp_max_ack_latency);
            serial::print(" retransmissions=");
            serial::print_u64(self.tcp_retransmissions);
            serial::print(" reordered=");
            serial::print_u64(self.tcp_reordered_segments);
            serial::print(" max_buffered=");
            serial::print_u64(self.tcp_max_buffered as u64);
            serial::print(" max_stream_bytes=");
            serial::print_u64(self.tcp_max_stream_bytes);
            serial::print(" congestion_events=");
            serial::print_u64(self.tcp_congestion_events);
            serial::print(" cwnd_min=");
            serial::print_u64(self.tcp_min_cwnd as u64);
            serial::print(" cwnd_max=");
            serial::print_u64(self.tcp_max_cwnd as u64);
            serial::print(" irq_completions=");
            serial::print_u64(interrupt_completions);
            serial::print(" recovery_completions=");
            serial::print_u64(device.recovery_completions);
            serial::print(" recovery_polls=");
            serial::print_u64(device.recovery_polls);
            serial::print(" frames=");
            serial::print_u64(device_frames);
            serial::print(" notifications=");
            serial::print_u64(device.queue_notifications);
            serial::print(" queue_capacity=");
            serial::print_u64(crate::network_device::VIRTIO_QUEUE_CAPACITY as u64);
            serial::print(" observed_tick=");
            serial::print_u64(tick);
            serial::println("");
            serial::println("TCP_STREAM_LARGE_READY bytes=1024 bounded_window=256");
            serial::println("TCP_CONGESTION_CONTROL_READY algorithm=aimd max_cwnd=1024");
        }
        #[cfg(not(feature = "network-test-faults"))]
        let _ = tick;
    }

    fn start_tcp_passive_stream_send(
        &mut self,
        peer: TcpServerPeer,
        bytes: &[u8],
        tick: u64,
    ) -> bool {
        let Some(index) = self.stream_slot(peer) else {
            return false;
        };
        let Some(mut operation) = self.passive_streams[index] else {
            return false;
        };
        if bytes.is_empty()
            || bytes.len() > operation.send.len()
            || operation.send_len != 0
            || operation.send_completed
            || operation.fin_sent
        {
            return false;
        }
        if tick.saturating_sub(operation.last_data_tick) > operation.rto_ticks {
            operation.congestion_window = operation.congestion_window.min(2 * operation.mss);
        }
        operation.send[..bytes.len()].copy_from_slice(bytes);
        operation.send_len = bytes.len();
        operation.deadline = tick.saturating_add(
            PASSIVE_TCP_STREAM_IDLE_TICKS.max(operation.rto_ticks.saturating_add(1)),
        );
        operation.persist_deadline = tick.saturating_add(operation.rto_ticks);
        operation.persist_attempts = 0;
        operation.persist_probe_outstanding = false;
        operation.persist_byte_sent = false;
        let sent = operation.peer_window == 0 || self.transmit_stream_flight(&mut operation, tick);
        // A failed device publication cannot leave a live phantom flight.
        if !sent {
            operation.failed = true;
        }
        self.passive_streams[index] = Some(operation);
        sent
    }

    fn transmit_stream_flight(
        &mut self,
        operation: &mut PassiveTcpStreamOperation,
        tick: u64,
    ) -> bool {
        let offset = operation.send_flight;
        let len = stream_send_allowance(operation);
        if len == 0 {
            return false;
        }
        if offset == 0 {
            operation.attempts = 1;
            operation.sent_at = tick;
            operation.deadline = tick.saturating_add(operation.rto_ticks);
            operation.send_rtt_eligible = !operation.persist_byte_sent;
        } else {
            // There is no per-packet timestamp storage. Conservatively decline
            // the sample when a cumulative ACK can cover different send times.
            operation.send_rtt_eligible = false;
        }
        #[cfg(feature = "network-test-faults")]
        let inject_loss = offset == 0 && operation.send[..len].starts_with(b"GENOS_PONG_LOSS");
        #[cfg(not(feature = "network-test-faults"))]
        let inject_loss = false;
        let sent = if inject_loss {
            serial::println("TCP_FAULT_DATA_DROP_INJECTED");
            true
        } else {
            self.send_tcp_with_window(
                operation.peer.source_mac,
                operation.peer.target.to_be_bytes(),
                operation.peer.local_port,
                operation.peer.remote_port,
                operation.local_sequence.wrapping_add(offset as u32),
                operation.remote_sequence,
                0x18,
                &operation.send[offset..offset + len],
                receive_window(operation),
            )
            .is_some()
        };
        if sent {
            operation.last_data_tick = tick;
            operation.send_flight += len;
            if offset == 0 {
                operation.retry_prefix = len;
            }
        }
        sent
    }

    fn send_stream_ack(&mut self, operation: &PassiveTcpStreamOperation) -> Option<()> {
        self.send_tcp_with_window(
            operation.peer.source_mac,
            operation.peer.target.to_be_bytes(),
            operation.peer.local_port,
            operation.peer.remote_port,
            stream_send_next(operation),
            operation.remote_sequence,
            0x10,
            &[],
            receive_window(operation),
        )
    }

    fn consume_tcp_passive_stream_receive(&mut self, peer: TcpServerPeer) -> bool {
        let Some(index) = self.stream_slot(peer) else {
            return false;
        };
        let Some(mut operation) = self.passive_streams[index] else {
            return false;
        };
        if operation.receive_len == 0 {
            return false;
        }
        // Only application consumption advances the advertised right edge.
        // Sparse arrivals consume storage but cannot shrink a prior window.
        operation.receive_right_edge = operation
            .receive_right_edge
            .wrapping_add(operation.receive_len as u32);
        operation.receive[..operation.receive_len].fill(0);
        operation.receive_len = 0;
        if let Some(first) = operation.deferred.first_sequence() {
            if sequence_after(operation.remote_sequence, first) {
                operation.receive_len = operation
                    .deferred
                    .drain_prefix(first, &mut operation.receive);
            }
        }
        publish_stream_eof(&mut operation);
        let window = receive_window(&operation);
        let _ = self.send_tcp_with_window(
            operation.peer.source_mac,
            operation.peer.target.to_be_bytes(),
            operation.peer.local_port,
            operation.peer.remote_port,
            stream_send_next(&operation),
            operation.remote_sequence,
            0x10,
            &[],
            window,
        );
        self.passive_streams[index] = Some(operation);
        true
    }

    fn consume_tcp_passive_stream_send(&mut self, peer: TcpServerPeer) -> bool {
        let Some(index) = self.stream_slot(peer) else {
            return false;
        };
        self.passive_streams[index]
            .as_mut()
            .is_some_and(|operation| {
                if !operation.send_completed {
                    return false;
                }
                operation.send.fill(0);
                operation.send_completed = false;
                true
            })
    }

    fn consume_tcp_passive_peer_close(&mut self, peer: TcpServerPeer) -> bool {
        let Some(index) = self.stream_slot(peer) else {
            return false;
        };
        self.passive_streams[index]
            .as_mut()
            .is_some_and(|operation| {
                if !operation.peer_fin_pending {
                    return false;
                }
                operation.peer_fin_pending = false;
                true
            })
    }

    fn start_tcp_passive_stream_close(&mut self, peer: TcpServerPeer, tick: u64) -> bool {
        let Some(index) = self.stream_slot(peer) else {
            return false;
        };
        let Some(mut operation) = self.passive_streams[index] else {
            return false;
        };
        if operation.send_len != 0 || operation.send_completed || operation.fin_sent {
            return false;
        }
        if !operation.peer_fin {
            self.expire_waits(tick);
            let reserved = self
                .passive_streams
                .iter()
                .flatten()
                .filter(|op| op.reserve_wait)
                .count();
            if self.time_wait.iter().flatten().count() + reserved >= TIME_WAIT_SLOTS {
                return false;
            }
            operation.reserve_wait = true;
        }
        operation.fin_sent = true;
        operation.attempts = 1;
        operation.sent_at = tick;
        operation.deadline = tick.saturating_add(operation.rto_ticks);
        let sent = self
            .send_tcp_with_window(
                peer.source_mac,
                peer.target.to_be_bytes(),
                peer.local_port,
                peer.remote_port,
                operation.local_sequence,
                operation.remote_sequence,
                0x11,
                &[],
                receive_window(&operation),
            )
            .is_some();
        if !sent {
            operation.failed = true;
        }
        self.passive_streams[index] = Some(operation);
        sent
    }

    fn finish_tcp_passive_stream(&mut self, peer: TcpServerPeer) -> bool {
        let Some(index) = self.stream_slot(peer) else {
            return false;
        };
        self.passive_streams[index] = None;
        true
    }

    fn cancel_tcp_passive_stream(&mut self, peer: TcpServerPeer) {
        let Some(index) = self.stream_slot(peer) else {
            return;
        };
        if let Some(operation) = self.passive_streams[index].take() {
            let _ = self.send_tcp(
                operation.peer.source_mac,
                operation.peer.target.to_be_bytes(),
                operation.peer.local_port,
                operation.peer.remote_port,
                stream_send_next(&operation),
                operation.remote_sequence,
                0x14,
                &[],
            );
        }
    }

    fn decode_passive_segment(&self) -> Option<PassiveSegment> {
        let ip = parse_ipv4_frame(&self.rx.bytes[..self.rx.len]).filter(|ip| {
            ip.protocol == 6
                && ip.destination == self.address
                && tcp_unicast_destination(ip.source, self.address, self.subnet)
                && net::transport_checksum_valid(ip.source, ip.destination, ip.protocol, ip.payload)
        })?;
        let tcp = parse_tcp(ip.payload)?;
        if tcp.payload.len() > 1400 {
            return None;
        }
        let mut segment = PassiveSegment {
            mss: usize::from(tcp.maximum_segment_size.unwrap_or(536)).clamp(1, PASSIVE_TCP_MSS),
            source: ip.source,
            source_mac: ip.source_mac,
            remote_port: tcp.source_port,
            local_port: tcp.destination_port,
            sequence: tcp.sequence,
            acknowledgment: tcp.acknowledgment,
            flags: tcp.flags,
            window: tcp.window,
            payload: [0; 1400],
            len: tcp.payload.len(),
        };
        segment.payload[..segment.len].copy_from_slice(&tcp.payload[..segment.len]);
        Some(segment)
    }

    fn send_passive_syn_ack(&mut self, operation: PassiveTcpOperation) -> Option<()> {
        self.send_tcp(
            operation.source_mac,
            operation.target,
            operation.local_port,
            operation.remote_port,
            operation.local_sequence,
            operation.remote_sequence.wrapping_add(1),
            0x12,
            &[],
        )
    }

    fn decode_tcp_reply(
        &self,
        target: [u8; 4],
        remote_port: u16,
        local_port: u16,
    ) -> Option<TcpOwned> {
        parse_ipv4_frame(&self.rx.bytes[..self.rx.len])
            .filter(|ip| {
                ip.protocol == 6
                    && ip.source == target
                    && ip.destination == self.address
                    && net::transport_checksum_valid(
                        ip.source,
                        ip.destination,
                        ip.protocol,
                        ip.payload,
                    )
            })
            .and_then(|ip| parse_tcp(ip.payload))
            .filter(|tcp| tcp.source_port == remote_port && tcp.destination_port == local_port)
            .and_then(TcpOwned::from_packet)
    }

    fn send_arp_request(&mut self, target: [u8; 4]) -> bool {
        let mut frame = [0u8; 42];
        frame[..6].fill(0xff);
        frame[6..12].copy_from_slice(&self.device.mac());
        frame[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
        frame[14..16].copy_from_slice(&1u16.to_be_bytes());
        frame[16..18].copy_from_slice(&0x0800u16.to_be_bytes());
        frame[18] = 6;
        frame[19] = 4;
        frame[20..22].copy_from_slice(&1u16.to_be_bytes());
        frame[22..28].copy_from_slice(&self.device.mac());
        frame[28..32].copy_from_slice(&self.address);
        frame[38..42].copy_from_slice(&target);
        self.device.transmit(&frame)
    }

    fn resolve_arp(&mut self, target: [u8; 4]) -> Option<[u8; 6]> {
        for _ in 0..RETRIES {
            if !self.send_arp_request(target) {
                return None;
            }
            for _ in 0..POLL_LIMIT / RETRIES {
                if !self.receive_ipv4() {
                    continue;
                }
                let result =
                    net::parse_arp_reply(&self.rx.bytes[..self.rx.len], target, self.address);
                self.rx.owner = PacketOwner::Free;
                if result.is_some() {
                    return result;
                }
            }
        }
        None
    }

    fn send_udp_raw(
        &mut self,
        mac: [u8; 6],
        source: [u8; 4],
        destination: [u8; 4],
        source_port: u16,
        destination_port: u16,
        payload: &[u8],
    ) -> Option<()> {
        let mut udp = [0u8; 1400];
        let len = 8usize.checked_add(payload.len())?;
        if len > udp.len() {
            return None;
        }
        udp[0..2].copy_from_slice(&source_port.to_be_bytes());
        udp[2..4].copy_from_slice(&destination_port.to_be_bytes());
        udp[4..6].copy_from_slice(&(len as u16).to_be_bytes());
        udp[8..len].copy_from_slice(payload);
        self.send_ipv4_from(mac, source, destination, 17, &udp[..len])
            .then_some(())
    }

    fn send_ipv4(
        &mut self,
        mac: [u8; 6],
        destination: [u8; 4],
        protocol: u8,
        payload: &[u8],
    ) -> bool {
        self.send_ipv4_from(mac, self.address, destination, protocol, payload)
    }

    fn send_ipv4_from(
        &mut self,
        mac: [u8; 6],
        source: [u8; 4],
        destination: [u8; 4],
        protocol: u8,
        payload: &[u8],
    ) -> bool {
        let total = 20 + payload.len();
        if 14 + total > MAX_FRAME || total > u16::MAX as usize {
            return false;
        }
        let mut frame = [0u8; MAX_FRAME];
        frame[..6].copy_from_slice(&mac);
        frame[6..12].copy_from_slice(&self.device.mac());
        frame[12..14].copy_from_slice(&0x0800u16.to_be_bytes());
        let ip = &mut frame[14..14 + total];
        ip[0] = 0x45;
        ip[2..4].copy_from_slice(&(total as u16).to_be_bytes());
        ip[4..6].copy_from_slice(&self.ip_id.to_be_bytes());
        self.ip_id = self.ip_id.wrapping_add(1);
        ip[6..8].copy_from_slice(&0x4000u16.to_be_bytes());
        ip[8] = 64;
        ip[9] = protocol;
        ip[12..16].copy_from_slice(&source);
        ip[16..20].copy_from_slice(&destination);
        let sum = net::checksum(&ip[..20]);
        ip[10..12].copy_from_slice(&sum.to_be_bytes());
        ip[20..].copy_from_slice(payload);
        self.device.transmit(&frame[..14 + total])
    }

    #[allow(clippy::too_many_arguments)]
    fn send_tcp(
        &mut self,
        mac: [u8; 6],
        destination: [u8; 4],
        source_port: u16,
        destination_port: u16,
        sequence: u32,
        acknowledgment: u32,
        flags: u8,
        payload: &[u8],
    ) -> Option<()> {
        self.send_tcp_with_window(
            mac,
            destination,
            source_port,
            destination_port,
            sequence,
            acknowledgment,
            flags,
            payload,
            PASSIVE_TCP_RECEIVE_CAPACITY as u16,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn send_tcp_with_window(
        &mut self,
        mac: [u8; 6],
        destination: [u8; 4],
        source_port: u16,
        destination_port: u16,
        sequence: u32,
        acknowledgment: u32,
        flags: u8,
        payload: &[u8],
        receive_window: u16,
    ) -> Option<()> {
        // Both receive decoders own at most 1400 payload bytes. MSS is
        // independent of the current advertised window and appears on SYN only.
        let header: usize = if flags & 2 != 0 { 24 } else { 20 };
        let len = header.checked_add(payload.len())?;
        let mut segment = [0u8; 1400];
        if len > segment.len() {
            return None;
        }
        segment[0..2].copy_from_slice(&source_port.to_be_bytes());
        segment[2..4].copy_from_slice(&destination_port.to_be_bytes());
        segment[4..8].copy_from_slice(&sequence.to_be_bytes());
        segment[8..12].copy_from_slice(&acknowledgment.to_be_bytes());
        segment[12] = ((header / 4) as u8) << 4;
        segment[13] = flags;
        segment[14..16].copy_from_slice(&receive_window.to_be_bytes());
        if header == 24 {
            segment[20..22].copy_from_slice(&[2, 4]);
            segment[22..24].copy_from_slice(&1400u16.to_be_bytes());
        }
        segment[header..len].copy_from_slice(payload);
        let checksum = transport_checksum(self.address, destination, 6, &segment[..len]);
        segment[16..18].copy_from_slice(&checksum.to_be_bytes());
        self.send_ipv4(mac, destination, 6, &segment[..len])
            .then_some(())
    }

    fn tcp_port(&mut self) -> Option<u16> {
        if self.last_ack.iter().all(Option::is_some) {
            return None;
        }
        for _ in 0..=PASSIVE_TCP_HANDSHAKE_SLOTS
            + PASSIVE_TCP_STREAM_SLOTS
            + TIME_WAIT_SLOTS
            + LAST_ACK_SLOTS
            + 1
        {
            let port = self.allocate_port();
            if !self
                .last_ack
                .iter()
                .flatten()
                .any(|op| op.peer.local_port == port)
                && !self
                    .passive_tcp
                    .iter()
                    .flatten()
                    .any(|op| op.local_port == port)
                && !self
                    .passive_streams
                    .iter()
                    .flatten()
                    .any(|op| op.peer.local_port == port)
                && !self
                    .time_wait
                    .iter()
                    .flatten()
                    .any(|op| op.peer.local_port == port)
                && !self.async_tcp.is_some_and(|op| op.local_port == port)
            {
                return Some(port);
            }
        }
        None
    }

    fn allocate_port(&mut self) -> u16 {
        let port = self.next_port;
        self.next_port = self.next_port.wrapping_add(1).max(49152);
        port
    }
}

// Run the same deterministic boundary cases in the fault-enabled guest
// before publishing NETWORK_REGRESSION_BUDGET_OK. No NIC state is changed.
#[cfg(any(test, feature = "network-test-faults"))]
fn tcp_profile_probe() -> bool {
    let Some(mut packet) = TcpOwned::from_packet(net::TcpPacket {
        source_port: 443,
        destination_port: 49152,
        sequence: u32::MAX,
        acknowledgment: 0,
        flags: 2,
        window: 0,
        maximum_segment_size: Some(2),
        payload: &[],
    }) else {
        return false;
    };
    let Handshake::Crossed(next) = active_handshake(u32::MAX, None, &packet) else {
        return false;
    };
    let mut flight = RequestFlight::new();
    flight.open(&packet);
    packet.flags = 0x12;
    if !matches!(
        active_handshake(u32::MAX, Some(next), &packet),
        Handshake::Established(0)
    ) || flight.range(8) != (0..1)
    {
        return false;
    }
    flight.sent = 1;
    packet.acknowledgment = 2;
    packet.window = u16::MAX;
    if flight.acknowledge(0, &packet) || flight.window != 0 {
        return false;
    }
    packet.acknowledgment = 1;
    if !flight.acknowledge(0, &packet) || flight.range(8) != (1..3) {
        return false;
    }
    let mut map = ResponseMap::new();
    let mut bytes = [0; ASYNC_TCP_BUFFER_CAPACITY];
    let mut len = 0;
    packet.flags = 0x11;
    packet.sequence = 0;
    packet.len = 1;
    packet.payload[0] = b'b';
    if map.accept(&packet, u32::MAX, &mut bytes, &mut len) != Some(false) || len != 0 {
        return false;
    }
    packet.sequence = u32::MAX;
    packet.flags = 0x10;
    packet.payload[0] = b'a';
    map.accept(&packet, u32::MAX, &mut bytes, &mut len) == Some(true) && &bytes[..len] == b"ab"
}

enum Handshake {
    Ignore,
    Reset,
    Crossed(u32),
    Established(u32),
}

// An active-origin SYN-RECEIVED retains IRS+1 even across retry. Neither
// a duplicate SYN nor a different IRS may replace it or renew the timer.
fn active_handshake(initial: u32, crossed: Option<u32>, packet: &TcpOwned) -> Handshake {
    let ack = packet.flags & 0x10 != 0 && packet.acknowledgment == initial.wrapping_add(1);
    if packet.flags & 4 != 0 {
        return if crossed.map_or(ack, |next| packet.sequence == next) {
            Handshake::Reset
        } else {
            Handshake::Ignore
        };
    }
    let next = packet.sequence.wrapping_add(1);
    match packet.flags & 0x3f {
        0x02 if crossed.is_none() && packet.len == 0 => Handshake::Crossed(next),
        0x12 if ack && crossed.is_none_or(|expected| next == expected) => {
            Handshake::Established(next)
        }
        0x10 if ack && crossed == Some(packet.sequence) => Handshake::Established(packet.sequence),
        _ => Handshake::Ignore,
    }
}

fn tcp_unicast_destination(target: [u8; 4], local: [u8; 4], subnet: [u8; 4]) -> bool {
    target[0] != 0
        && target[0] < 224
        && target[0] != 127
        && target != [255; 4]
        && !((0..4).all(|i| target[i] & subnet[i] == local[i] & subnet[i])
            && (0..4).all(|i| target[i] | subnet[i] == 255))
}

fn receive_window(operation: &PassiveTcpStreamOperation) -> u16 {
    operation
        .receive_right_edge
        .wrapping_sub(operation.remote_sequence)
        .min(PASSIVE_TCP_RECEIVE_CAPACITY as u32) as u16
}

fn publish_stream_eof(operation: &mut PassiveTcpStreamOperation) {
    if !operation.peer_fin
        && operation.deferred.is_empty()
        && operation.deferred.fin_sequence() == Some(operation.remote_sequence.wrapping_sub(1))
    {
        operation.peer_fin = true;
        operation.peer_fin_pending = true;
    }
}

fn sequence_after(value: u32, reference: u32) -> bool {
    (value.wrapping_sub(reference) as i32) > 0
}

fn stream_send_next(operation: &PassiveTcpStreamOperation) -> u32 {
    operation
        .local_sequence
        .wrapping_add(
            operation
                .send_flight
                .max(usize::from(operation.persist_byte_sent)) as u32,
        )
        .wrapping_add(u32::from(operation.fin_sent && !operation.fin_acked))
}

fn stream_send_allowance(operation: &PassiveTcpStreamOperation) -> usize {
    operation
        .send_len
        .min(usize::from(operation.peer_window))
        .min(operation.congestion_window)
        .saturating_sub(operation.send_flight)
        .min(operation.mss)
}

fn refresh_stream_idle(operation: &mut PassiveTcpStreamOperation, tick: u64) {
    // Receiving bytes must never postpone a pending data/FIN retransmission.
    // A delayed data ACK/receive cannot shorten the silence deadline below the
    // next backed-off persist probe, even if it drains the transmitted prefix
    // while queued unsent bytes remain.
    if operation.send_flight == 0
        && !(operation.fin_sent && !operation.fin_acked)
        && !(operation.peer_window == 0 && operation.send_len != 0)
    {
        operation.deadline = tick.saturating_add(PASSIVE_TCP_STREAM_IDLE_TICKS);
    }
}

fn sequence_in_window(sequence: u32, next: u32, window: u16) -> bool {
    // Zero-window control packets are acceptable only at RCV.NXT. All
    // comparisons stay valid across u32 sequence wrap with bounded windows.
    sequence.wrapping_sub(next) < u32::from(window).max(1)
}

fn handshake_failure(operation: &PassiveTcpOperation) -> PassiveTcpFailure {
    PassiveTcpFailure {
        target: u32::from_be_bytes(operation.target),
        remote_port: operation.remote_port,
        local_port: operation.local_port,
    }
}

#[derive(Clone, Copy)]
struct TcpOwned {
    window: u16,
    mss: Option<u16>,
    sequence: u32,
    acknowledgment: u32,
    flags: u8,
    payload: [u8; 1400],
    len: usize,
}

impl TcpOwned {
    fn from_packet(packet: net::TcpPacket<'_>) -> Option<Self> {
        if packet.payload.len() > 1400 {
            return None;
        }
        let mut owned = Self {
            window: packet.window,
            mss: packet.maximum_segment_size,
            sequence: packet.sequence,
            acknowledgment: packet.acknowledgment,
            flags: packet.flags,
            payload: [0; 1400],
            len: packet.payload.len(),
        };
        owned.payload[..owned.len].copy_from_slice(packet.payload);
        Some(owned)
    }

    fn payload(&self) -> &[u8] {
        &self.payload[..self.len]
    }
}

static NETWORK: ScopedCell<NetworkStack> = ScopedCell::new(NetworkStack::new());

fn reject_network(message: &str) -> ! {
    crate::arch::disable_interrupts();
    serial::println(message);
    crate::arch::halt_loop();
}

// The one BSP coordinator owns protocol/device state. Hardware IRQs may run:
// their handlers publish only atomic device readiness and never access NETWORK.
// No kernel thread switch occurs inside this scope; emergency entries are fatal.
fn with_network<R>(operation: impl for<'a> FnOnce(&'a mut NetworkStack) -> R) -> R {
    crate::arch::with_execution_scope(kernel::execution_state::Scope::Network, || {
        NETWORK
            .try_with(operation)
            .unwrap_or_else(|_| reject_network("NETWORK_ACCESS_REJECTED policy=halt"))
    })
}

impl NetworkStack {
    fn initialize(&mut self) {
        if self.init_started {
            reject_network("NETWORK_INIT_REJECTED policy=halt");
        }
        self.init_started = true;
        if !self.device.discover() {
            serial::println("NETWORK_DEVICE_UNAVAILABLE");
            return;
        }
        serial::print("NETWORK_DEVICE_READY driver=");
        serial::print(self.device.driver_name());
        serial::print(" transport=");
        serial::println(self.device.transport_name());
        serial::print("PACKET_OWNERSHIP_READY buffers=");
        serial::print_u64(self.device.receive_buffer_count() as u64);
        serial::println(" states=free,driver,stack");
        self.start_ipv6();
        if !self.configure() {
            serial::println("NETWORK_DHCP_FAILED");
            return;
        }
        serial::print("NETWORK_DHCP_READY address=");
        print_ip(self.address);
        serial::print(" gateway=");
        print_ip(self.gateway);
        serial::print(" dns=");
        print_ip(self.dns);
        serial::println("");
        serial::println("ETHERNET_ARP_IPV4_UDP_READY");
        if self.ping(self.gateway) {
            serial::println("NETWORK_ICMP_ECHO_OK");
        } else {
            serial::println("NETWORK_ICMP_ECHO_FAILED");
            self.available = false;
        }
        serial::println("NETWORK_TIMEOUT_POLICY_READY retries=3 bounded_poll=true");
    }
}

/// Irreversible cancellation: no protocol polling or new device I/O follows.
pub fn stop_for_power() -> bool {
    with_network(NetworkStack::stop_for_power)
}

pub fn init() {
    with_network(NetworkStack::initialize)
}

pub fn advance_control(tick: u64) {
    with_network(|stack| {
        // RuntimeCoordinator is the sole network owner; interrupt handlers only
        // publish device readiness and never access this protocol state.
        stack.advance_control(tick);
    })
}

/// Snapshot copies only; this does not expose protocol-state references.
#[cfg(feature = "performance-metrics")]
pub fn performance_snapshot() -> (usize, usize, usize, usize) {
    with_network(|stack| {
        (
            core::mem::size_of::<NetworkStack>(),
            stack
                .passive_streams
                .iter()
                .filter(|slot| slot.is_some())
                .count(),
            stack
                .pending_syns
                .iter()
                .filter(|slot| slot.is_some())
                .count(),
            stack.tcp_max_buffered,
        )
    })
}

pub fn config() -> Option<UserNetworkConfig> {
    with_network(|stack| {
        stack.available.then_some(UserNetworkConfig {
            address: u32::from_be_bytes(stack.address),
            subnet: u32::from_be_bytes(stack.subnet),
            gateway: u32::from_be_bytes(stack.gateway),
            dns: u32::from_be_bytes(stack.dns),
            mac: stack.device.mac(),
            reserved: [0; 2],
        })
    })
}

pub fn udp_exchange(target: u32, port: u16, request: &[u8], response: &mut [u8]) -> Option<usize> {
    with_network(|stack| stack.udp_exchange(target.to_be_bytes(), port, request, response))
}

pub fn tcp_exchange(target: u32, port: u16, request: &[u8], response: &mut [u8]) -> Option<usize> {
    with_network(|stack| stack.tcp_exchange(target.to_be_bytes(), port, request, response))
}

pub fn resolver6() -> Option<ipv6::Address> {
    with_network(|stack| stack.ipv6.as_ref()?.resolver(stack.control_tick))
}

pub fn start_udp6_async(target: ipv6::Address, port: u16, bytes: &[u8]) -> bool {
    with_network(|stack| stack.start_udp6_async(target, port, bytes))
}

pub fn poll_udp6_async() -> AsyncUdpProgress {
    with_network(NetworkStack::poll_udp6_async)
}

pub fn start_udp_async(target: u32, port: u16, request: &[u8], tick: u64) -> bool {
    with_network(|stack| stack.start_udp_async(target.to_be_bytes(), port, request, tick))
}

pub fn poll_udp_async(tick: u64) -> AsyncUdpProgress {
    with_network(|stack| stack.poll_udp_async(tick))
}

pub fn start_tcp_async(target: u32, port: u16, request: &[u8], tick: u64) -> bool {
    with_network(|stack| stack.start_tcp_async(target.to_be_bytes(), port, request, tick))
}

pub fn poll_tcp_async(tick: u64) -> AsyncTcpProgress {
    with_network(|stack| stack.poll_tcp_async(tick))
}

pub fn poll_tcp_passive(tick: u64) -> PassiveTcpProgress {
    with_network(|stack| stack.poll_tcp_passive(tick))
}

pub fn admit_tcp_owner_ingress(owner: SocketOwner, tick: u64) -> bool {
    with_network(|stack| stack.admit_owner_ingress(owner, tick))
}

pub fn start_tcp_passive(syn: PassiveTcpSyn, owner: SocketOwner, tick: u64) -> bool {
    with_network(|stack| stack.start_tcp_passive(syn, owner, tick))
}

pub fn reject_tcp_syn(syn: PassiveTcpSyn) {
    with_network(|stack| {
        stack.reject_tcp_syn(syn);
    })
}

pub fn reject_tcp_peer(peer: TcpServerPeer) {
    with_network(|stack| {
        stack.reject_tcp_peer(peer);
    })
}

pub fn cancel_tcp_passive(failure: PassiveTcpFailure) {
    with_network(|stack| {
        stack.cancel_tcp_passive(failure);
    })
}

pub fn start_tcp_passive_stream(
    peer: TcpServerPeer,
    early: EarlyStreamData,
    owner: SocketOwner,
    tick: u64,
) -> bool {
    with_network(|stack| stack.start_tcp_passive_stream(peer, early, owner, tick))
}

pub fn poll_tcp_passive_stream(tick: u64) -> PassiveTcpStreamProgress {
    with_network(|stack| stack.poll_tcp_passive_stream(tick))
}

pub fn tcp_passive_stream_peers() -> [Option<TcpServerPeer>; PASSIVE_TCP_STREAM_SLOTS] {
    with_network(|stack| {
        let mut peers = [None; PASSIVE_TCP_STREAM_SLOTS];
        for (peer, slot) in peers.iter_mut().zip(stack.passive_streams.iter()) {
            *peer = slot.as_ref().map(|operation| operation.peer);
        }
        peers
    })
}

pub fn start_tcp_passive_stream_send(peer: TcpServerPeer, bytes: &[u8], tick: u64) -> bool {
    with_network(|stack| stack.start_tcp_passive_stream_send(peer, bytes, tick))
}

pub fn consume_tcp_passive_stream_receive(peer: TcpServerPeer) -> bool {
    with_network(|stack| stack.consume_tcp_passive_stream_receive(peer))
}

pub fn consume_tcp_passive_stream_send(peer: TcpServerPeer) -> bool {
    with_network(|stack| stack.consume_tcp_passive_stream_send(peer))
}

pub fn consume_tcp_passive_peer_close(peer: TcpServerPeer) -> bool {
    with_network(|stack| stack.consume_tcp_passive_peer_close(peer))
}

pub fn start_tcp_passive_stream_close(peer: TcpServerPeer, tick: u64) -> bool {
    with_network(|stack| stack.start_tcp_passive_stream_close(peer, tick))
}

pub fn finish_tcp_passive_stream(peer: TcpServerPeer) -> bool {
    with_network(|stack| stack.finish_tcp_passive_stream(peer))
}

pub fn cancel_tcp_passive_stream(peer: TcpServerPeer) {
    with_network(|stack| {
        stack.cancel_tcp_passive_stream(peer);
    })
}

pub fn start_icmp_async(target: u32, request: &[u8], tick: u64) -> bool {
    with_network(|stack| stack.start_icmp_async(target.to_be_bytes(), request, tick))
}

pub fn poll_icmp_async(tick: u64) -> AsyncUdpProgress {
    with_network(|stack| stack.poll_icmp_async(tick))
}

pub fn cancel_socket_async() {
    with_network(|stack| {
        stack.cancel_socket_async();
    })
}

fn build_dhcp(
    output: &mut [u8; 300],
    mac: [u8; 6],
    xid: u32,
    message_type: u8,
    requested: Option<[u8; 4]>,
    server: Option<[u8; 4]>,
) -> Option<usize> {
    output.fill(0);
    output[0] = 1;
    output[1] = 1;
    output[2] = 6;
    output[4..8].copy_from_slice(&xid.to_be_bytes());
    output[10..12].copy_from_slice(&0x8000u16.to_be_bytes());
    output[28..34].copy_from_slice(&mac);
    output[236..240].copy_from_slice(&[99, 130, 83, 99]);
    let mut cursor = 240;
    push_option(output, &mut cursor, 53, &[message_type])?;
    if let Some(address) = requested {
        push_option(output, &mut cursor, 50, &address)?;
    }
    if let Some(address) = server {
        push_option(output, &mut cursor, 54, &address)?;
    }
    push_option(output, &mut cursor, 55, &[1, 3, 6])?;
    *output.get_mut(cursor)? = 255;
    Some(cursor + 1)
}

fn push_option(output: &mut [u8], cursor: &mut usize, kind: u8, value: &[u8]) -> Option<()> {
    let end = cursor.checked_add(2 + value.len())?;
    if end > output.len() || value.len() > u8::MAX as usize {
        return None;
    }
    output[*cursor] = kind;
    output[*cursor + 1] = value.len() as u8;
    output[*cursor + 2..end].copy_from_slice(value);
    *cursor = end;
    Some(())
}

fn transport_checksum(source: [u8; 4], destination: [u8; 4], protocol: u8, bytes: &[u8]) -> u16 {
    let mut pseudo = [0u8; 1420];
    let len = 12 + bytes.len();
    pseudo[..4].copy_from_slice(&source);
    pseudo[4..8].copy_from_slice(&destination);
    pseudo[9] = protocol;
    pseudo[10..12].copy_from_slice(&(bytes.len() as u16).to_be_bytes());
    pseudo[12..len].copy_from_slice(bytes);
    net::checksum(&pseudo[..len])
}

fn print_ip(address: [u8; 4]) {
    for (index, byte) in address.iter().copied().enumerate() {
        if index > 0 {
            serial::print(".");
        }
        serial::print_u64(u64::from(byte));
    }
}

#[cfg(test)]
#[path = "network_schedule_tests.rs"]
mod schedule_tests;

#[cfg(test)]
mod power_stop_tests {
    use super::*;

    #[test]
    fn power_stop_cancels_active_work_and_denies_repeated_admission() {
        for passive in [false, true] {
            let mut stack = NetworkStack::new();
            stack.available = true;
            stack.start_ipv6();
            if passive {
                let peer = TcpServerPeer {
                    target: u32::from_be_bytes([10, 0, 0, 2]),
                    remote_port: 40000,
                    local_port: 18081,
                    source_mac: [2; 6],
                    remote_sequence: 1000,
                    local_sequence: 5000,
                };
                assert!(stack.start_tcp_passive_stream(
                    peer,
                    EarlyStreamData::empty(),
                    SocketOwner {
                        slot: 0,
                        incarnation: 1
                    },
                    0
                ));
            } else {
                assert!(stack.start_udp_async([10, 0, 0, 2], 1234, b"request", 0));
            }
            stack.rx.owner = PacketOwner::Stack;
            stack.rx.len = 100;
            let frames = stack.device.outgoing.len();
            for tick in 0..32 {
                assert!(stack.stop_for_power());
                assert!(!stack.available);
                assert!(stack.ipv6.is_none());
                assert!(stack.async_icmp.is_none());
                assert!(stack.async_udp.is_none());
                assert!(stack.async_tcp.is_none());
                assert!(stack.passive_tcp.iter().all(Option::is_none));
                assert!(stack.passive_streams.iter().all(Option::is_none));
                assert!(stack.pending_syns.iter().all(Option::is_none));
                assert!(stack.rx.owner == PacketOwner::Free);
                assert_eq!(stack.rx.len, 0);
                assert!(!stack.start_udp_async([10, 0, 0, 2], 1234, b"request", tick));
                assert!(!stack.start_tcp_async([10, 0, 0, 2], 1234, b"request", tick));
                stack.advance_control(tick);
                assert_eq!(stack.device.outgoing.len(), frames);
            }
        }
    }
}
