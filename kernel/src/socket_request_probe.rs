//! Exercise the production process/request authority before lifecycle accounting.
use super::*;

fn check(value: bool) {
    if !value {
        fail("USER_SOCKET_REQUEST_PROBE_FAILED");
    }
}

pub(super) fn run() {
    let frames = memory::allocated_frames();
    let active = active_process_count();
    let mut manager = ProcessManager::new();
    const TASK: u32 = 0x10d0;
    for protocol in [
        SocketProtocol::Udp6,
        SocketProtocol::Udp,
        SocketProtocol::TcpStream,
        SocketProtocol::IcmpEcho,
    ] {
        manager.spawn_shell(TASK).unwrap();
        let index = manager.slots.iter().position(Option::is_some).unwrap();
        let mut last = None;
        for cleanup in 0..3 {
            manager.complete_socket_open(index, protocol as u64);
            let handle = manager.slots[index].as_ref().unwrap().process.context.rax;
            let port = if protocol == SocketProtocol::IcmpEcho {
                1
            } else {
                53
            };
            if protocol == SocketProtocol::Udp6 {
                manager.complete_socket_connect6(index, handle, [0xfd; 16], port);
            } else {
                manager.complete_socket_connect(index, handle, 0x0a00_0202, port);
            }
            {
                let managed = manager.slots[index].as_mut().unwrap();
                let owner = socket_owner(managed);
                managed.sockets.send(owner, handle, b"owned echo").unwrap();
            }
            let request = manager.begin_socket_request(index).unwrap();
            check(manager.socket_request_active(request));
            let mut foreign = request;
            foreign.target6[15] ^= 1;
            check(!manager.socket_request_active(foreign));
            check(
                manager
                    .complete_socket_request(foreign, Some(b"foreign"))
                    .is_err(),
            );
            for field in 0..10 {
                let mut forged = request;
                match field {
                    0 => forged.request_id += 1,
                    1 => forged.owner_slot ^= 1,
                    2 => forged.owner_instance += 1,
                    3 => forged.owner_task_id += 1,
                    4 => forged.owner_pid ^= 1,
                    5 => forged.handle ^= 1,
                    6 => {
                        forged.protocol = if protocol == SocketProtocol::IcmpEcho {
                            SocketProtocol::Udp
                        } else {
                            SocketProtocol::IcmpEcho
                        }
                    }
                    7 => forged.target ^= 1,
                    8 => forged.port += 1,
                    _ => forged.data.buffer_mut()[0] ^= 1,
                }
                check(!manager.socket_request_active(forged));
                check(
                    manager
                        .complete_socket_request(forged, Some(b"owned echo"))
                        .is_err(),
                );
                check(manager.socket_request_active(request));
            }
            match cleanup {
                0 => {
                    manager.complete_socket_shutdown(index, handle, USER_SOCKET_SHUTDOWN_WRITE);
                    manager.complete_socket_close(index, handle);
                }
                1 => manager.complete_socket_close(index, handle),
                _ => {
                    manager.kill(TASK).unwrap();
                }
            }
            check(!manager.socket_request_active(request));
            check(
                manager
                    .complete_socket_request(request, Some(b"owned echo"))
                    .is_err(),
            );
            last = Some(request);
        }
        manager.wait(TASK).unwrap();
        check(manager.slots.iter().all(Option::is_none));
        manager.spawn_shell(TASK).unwrap();
        check(!manager.socket_request_active(last.unwrap()));
        manager.complete_socket_open(index, protocol as u64);
        let handle = manager.slots[index].as_ref().unwrap().process.context.rax;
        manager.complete_socket_connect(index, handle, 0x0a00_0202, 1);
        let process = &mut manager.slots[index].as_mut().unwrap().process;
        process.egress = process.egress.admit(process.profile, 16 << 20).unwrap();
        let mut data = FileWriteBuffer::empty();
        check(data.set_len(1));
        manager.complete_socket_send(index, handle, data);
        check(
            manager.slots[index].as_ref().unwrap().process.context.rax
                == genos_abi::USER_ERROR_UNAVAILABLE,
        );
        check(manager.begin_socket_request(index).is_none());
        manager.kill(TASK).unwrap();
        manager.wait(TASK).unwrap();
        check(memory::allocated_frames() == frames && active_process_count() == active);
    }
    crate::serial::trace::println(
        "USER_SOCKET_UDP6_AUTHORITY_OK address=exact cleanup=shutdown,close,kill",
    );
    crate::serial::trace::println("USER_SOCKET_REQUEST_AUTHORITY_OK protocols=3 forged=10 cleanup=shutdown,close,kill reuse=denied frames=reclaimed");
}
