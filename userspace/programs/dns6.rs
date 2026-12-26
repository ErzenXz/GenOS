#![no_std]
#![no_main]
use genos_user_runtime as rt;

pub mod dns;

#[repr(C)]
struct Data {
    header: rt::UserProcessHeader,
    packet: [u8; 128],
}
#[used]
#[link_section = ".data.process"]
static mut DATA: Data = Data {
    header: rt::UserProcessHeader::empty(),
    packet: [0; 128],
};

/// # Safety
/// Native launch supplies the argument on the private stack until exit.
#[no_mangle]
#[link_section = ".text._start"]
pub unsafe extern "C" fn _start(_: u64, arg: *const u8, len: usize) -> ! {
    if arg.is_null() || !(1..=64).contains(&len) {
        rt::exit(64);
    }
    // SAFETY: native spawn mapped len argument bytes for this process.
    // Only this thread uses packet, disjoint from the kernel-updated header.
    let (input, packet) = unsafe {
        (
            core::slice::from_raw_parts(arg, len),
            &mut *core::ptr::addr_of_mut!(DATA.packet),
        )
    };
    let result = lookup(input, packet);
    let message = match result {
        Some(n) => packet.get(..n).unwrap_or_default(),
        None => b"dns6 unavailable".as_slice(),
    };
    let ok = rt::write(message) == message.len() as u64;
    rt::yield_now();
    rt::exit(if ok && result.is_some() { 0 } else { 2 })
}

fn lookup(input: &[u8], packet: &mut [u8; 128]) -> Option<usize> {
    let (server, port, name, kind) = dns::udp6_arguments(input)?;
    let answer = dns::lookup6(server, port, name, rt::dns_id()?, kind, packet).ok()?;
    // Hexadecimal network bytes avoid ambiguity between A and AAAA.
    *packet.first_chunk_mut::<5>()? = *b"dns6 ";
    for (pair, &byte) in packet[5..]
        .chunks_exact_mut(2)
        .zip(answer.bytes.get(..answer.len)?)
    {
        let hex = b"0123456789abcdef";
        pair[0] = hex[usize::from(byte >> 4)];
        pair[1] = hex[usize::from(byte & 15)];
    }
    Some(5 + 2 * answer.len)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    rt::exit(101)
}
