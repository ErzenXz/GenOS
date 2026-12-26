//! Validated, single-router RA updates. Address and router leases are independent.
use super::*;

const TWO_HOURS: u64 = 2 * 60 * 60 * TICKS_PER_SECOND;

struct Prefix {
    flags: u8,
    address: Address,
    preferred: u32,
    valid: u32,
}

struct Advertisement {
    lifetime: u16,
    mac: Option<[u8; 6]>,
    resolver: Option<(Address, u32)>,
    prefix: Option<Prefix>,
    mtu: Option<u16>,
    reachable_ms: u32,
    retrans_ms: u32,
}

fn parse(packet: &Packet<'_>, local: Address, current: Option<Address>) -> Option<Advertisement> {
    let body = packet.payload;
    if packet.next_header != 58
        || packet.hop_limit != 255
        || !is_link_local(packet.source)
        || (packet.destination != ALL_NODES && packet.destination != local)
        || body.len() < 16
        || body[..2] != [134, 0]
        || !valid_transport(packet)
    {
        return None;
    }
    let mut result = Advertisement {
        lifetime: u16::from_be_bytes([body[6], body[7]]),
        mac: None,
        resolver: None,
        prefix: None,
        mtu: None,
        reachable_ms: u32::from_be_bytes(body[8..12].try_into().ok()?),
        retrans_ms: u32::from_be_bytes(body[12..16].try_into().ok()?),
    };
    let mut seen_mtu = false;
    nd_options(&body[16..], |kind, option| {
        match kind {
            1 => {
                if option.len() != 8 || result.mac.is_some() {
                    return None;
                }
                let mac: [u8; 6] = option[2..].try_into().ok()?;
                if mac != packet.source_mac || mac[0] & 1 != 0 {
                    return None;
                }
                result.mac = Some(mac);
            }
            3 => {
                if option.len() != 32 {
                    return None;
                }
                let valid = u32::from_be_bytes(option[4..8].try_into().ok()?);
                let preferred = u32::from_be_bytes(option[8..12].try_into().ok()?);
                let mut address: Address = option[16..32].try_into().ok()?;
                if preferred > valid {
                    return None;
                }
                if option[2] == 64
                    && option[3] & 0xc0 != 0
                    && !is_link_local(address)
                    && !is_multicast(address)
                    && address[..8] != [0; 8]
                {
                    // One supported prefix per advertisement; ambiguity is
                    // rejected before any timer, MAC or lease is updated.
                    if result.prefix.is_some() {
                        return None;
                    }
                    address[8..].copy_from_slice(&local[8..]);
                    result.prefix = Some(Prefix {
                        flags: option[3],
                        address,
                        preferred,
                        valid,
                    });
                }
            }
            25 => {
                // One RDNSS option. Validate the complete list before
                // selecting the first address, including on withdrawal.
                if result.resolver.is_some()
                    || option.len() < 24
                    || !(option.len() - 8).is_multiple_of(16)
                {
                    return None;
                }
                let lifetime = u32::from_be_bytes(option[4..8].try_into().ok()?);
                for bytes in option[8..].chunks_exact(16) {
                    let server: Address = bytes.try_into().ok()?;
                    if !udp_unicast(server) {
                        return None;
                    }
                    // Match any withdrawn address, even if the option was reordered.
                    if lifetime == 0 && Some(server) == current {
                        result.resolver = Some((server, lifetime));
                    } else {
                        result.resolver.get_or_insert((server, lifetime));
                    }
                }
            }
            5 => {
                if option.len() != 8 || seen_mtu {
                    return None;
                }
                seen_mtu = true;
                let mtu = u32::from_be_bytes(option[4..8].try_into().ok()?);
                if mtu >= 1280 {
                    result.mtu = Some(mtu.min(1500) as u16);
                }
            }
            _ => {}
        }
        Some(())
    })?;
    Some(result)
}

fn address_deadline(tick: u64, seconds: u32) -> u64 {
    if seconds == u32::MAX {
        u64::MAX
    } else {
        deadline(tick, seconds)
    }
}

fn renewed_valid_until(current: u64, advertised: u32, tick: u64) -> u64 {
    let until = address_deadline(tick, advertised);
    // RFC 4862 5.5.3(e): unauthenticated short PIOs cannot abruptly invalidate
    // an established address. Preferred lifetime still updates immediately.
    if u64::from(advertised) * TICKS_PER_SECOND > TWO_HOURS || until > current {
        until
    } else if current.saturating_sub(tick) <= TWO_HOURS {
        current
    } else {
        tick.saturating_add(TWO_HOURS)
    }
}

fn milliseconds_to_ticks(milliseconds: u32) -> u64 {
    // Round upward: the 100 Hz clock must never send an NS earlier than the
    // advertised interval, including nonzero intervals below ten milliseconds.
    u64::from(milliseconds).div_ceil(10)
}

impl Host {
    pub fn on_link(&self, destination: Address, tick: u64) -> bool {
        is_link_local(destination)
            || self
                .prefixes
                .iter()
                .flatten()
                .any(|(prefix, until)| tick < *until && destination[..8] == *prefix)
    }

    fn update_prefix(&mut self, prefix: &Prefix, tick: u64) {
        let key: [u8; 8] = prefix.address[..8].try_into().unwrap();
        let index = self
            .prefixes
            .iter()
            .position(|entry| entry.is_some_and(|(p, _)| p == key))
            .or_else(|| {
                self.prefixes
                    .iter()
                    .position(|entry| entry.is_none_or(|(_, until)| tick >= until))
            });
        if let Some(i) = index {
            self.prefixes[i] =
                (prefix.valid != 0).then(|| (key, address_deadline(tick, prefix.valid)));
        }
    }

    pub fn resolver(&self, tick: u64) -> Option<Address> {
        self.resolver
            .filter(|(_, until)| tick < *until)
            .map(|(server, _)| server)
    }

    pub(super) fn receive_router(&mut self, packet: &Packet<'_>, tick: u64) {
        if matches!(self.state, State::LinkLocalDad | State::Duplicate) {
            return;
        }
        let Some(mut advertisement) = parse(packet, self.link_local, self.resolver(tick)) else {
            return;
        };
        let previous = self.route;
        if previous.is_some_and(|r| r.router != packet.source) {
            return; // One router; no live replacement or preference selection.
        }
        let mac = match (advertisement.mac, previous) {
            (Some(mac), _) => mac,
            (None, Some(route)) if route.router_mac == packet.source_mac => route.router_mac,
            _ => return, // No general neighbor resolution for a new router.
        };

        // Compare advertised /64s independently of the interface identifier.
        // Renewal must retain the current (possibly tentative) address.
        if let (Some(random), Some(prefix)) = (
            self.random,
            advertisement
                .prefix
                .as_mut()
                .filter(|p| p.flags & 0x40 != 0),
        ) {
            if let Some(existing) = self
                .address
                .into_iter()
                .chain(self.replacement)
                .find(|a| a.address[..8] == prefix.address[..8])
            {
                prefix.address = existing.address;
            } else if prefix.valid != 0 {
                let Some(id) = opaque_id(random) else {
                    return;
                };
                if id == self.link_local[8..] || self.address.is_some_and(|a| a.address[8..] == id)
                {
                    return;
                }
                prefix.address[8..].copy_from_slice(&id);
            }
        }
        if let Some((server, lifetime)) = advertisement.resolver {
            if lifetime != 0 {
                self.resolver = Some((server, address_deadline(tick, lifetime)));
            } else if self.resolver(tick) == Some(server) {
                self.resolver = None;
            }
        }
        if let Some(prefix) = advertisement
            .prefix
            .as_ref()
            .filter(|p| p.flags & 0x80 != 0)
        {
            self.update_prefix(prefix, tick);
        }
        if let Some(prefix) = advertisement.prefix.filter(|p| p.flags & 0x40 != 0) {
            if let Some(address) = self.address.as_mut() {
                if address.address == prefix.address {
                    address.valid_until =
                        renewed_valid_until(address.valid_until, prefix.valid, tick);
                    address.preferred_until = address_deadline(tick, prefix.preferred);
                } else if prefix.valid != 0 {
                    self.replacement = Some(AddressLease {
                        address: prefix.address,
                        preferred_until: address_deadline(tick, prefix.preferred),
                        valid_until: address_deadline(tick, prefix.valid),
                    });
                } else if self
                    .replacement
                    .is_some_and(|next| next.address == prefix.address)
                {
                    self.replacement = None;
                }
            } else if prefix.valid != 0 {
                self.address = Some(AddressLease {
                    address: prefix.address,
                    preferred_until: address_deadline(tick, prefix.preferred),
                    valid_until: address_deadline(tick, prefix.valid),
                });
                self.address_ready = false;
            }
        }
        // Zero means unspecified. ReachableTime above MAX_REACHABLE_TIME is
        // ignored (RFC 4861 6.3.2). Apply jitter when confirming reachability.
        if (1..=3_600_000).contains(&advertisement.reachable_ms) {
            self.reachable_ticks = milliseconds_to_ticks(advertisement.reachable_ms);
        }
        if advertisement.retrans_ms != 0 {
            self.retrans_ticks = milliseconds_to_ticks(advertisement.retrans_ms);
        }
        if advertisement.lifetime == 0 {
            if previous.is_some() {
                self.lose_router();
            }
        } else {
            self.route = Some(Route {
                router: packet.source,
                router_mac: mac,
                mtu: advertisement
                    .mtu
                    .or(previous.map(|r| r.mtu))
                    .unwrap_or(1280),
                router_until: deadline(tick, u32::from(advertisement.lifetime)),
            });
            if previous.is_none_or(|r| r.router_mac != mac) {
                self.neighbor = Some(neighbor::Neighbor::new());
            }
            if self.address_ready {
                self.state = State::Ready;
                self.pending = false;
            }
        }
        if self.address.is_some() && !self.address_ready && self.state != State::GlobalDad {
            self.state = State::GlobalDad;
            self.pending = true;
        }
        // Renewal cannot rescue timed-out work: receive advanced deadlines
        // before entering this function. MAC/route changes fail the pinned slot.
        self.expire_udp(tick);
    }
}
