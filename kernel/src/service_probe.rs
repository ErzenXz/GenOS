//! Real Ring 3 service-group failure containment and reclamation evidence.
use super::*;
use core::arch::global_asm;
use kernel::{
    restart::Policy,
    supervision::{State, Supervisor},
};

global_asm!(include_str!("service_probe.S"), user_code = const paging::USER_CODE, user_data = const paging::USER_DATA);
unsafe extern "C" {
    static genos_service_probe_elf: u8;
    static genos_service_probe_elf_end: u8;
}

pub(super) fn image() -> &'static [u8] {
    let begin = core::ptr::addr_of!(genos_service_probe_elf);
    let end = core::ptr::addr_of!(genos_service_probe_elf_end);
    // SAFETY: ordered linked symbols enclose immutable kernel-lifetime bytes.
    // The production ELF loader validates these bytes before process publication.
    unsafe { core::slice::from_raw_parts(begin, end as usize - begin as usize) }
}

const SHELL: u32 = 0x6100;
const POLICY: Policy = Policy {
    max_restarts: 2,
    window: 1000,
    initial_backoff: 1,
    max_backoff: 4,
};
const PROOF: &str = "USER_SERVICE_GROUPS_READY ring3=true storm=bounded discovery=revoked peers=preserved authority=isolated reclaimed=true";
macro_rules! require {
    ($condition:expr) => {
        if !$condition {
            return false;
        }
    };
}

pub(super) fn run() -> bool {
    // 1: nonzero syscall exit; 2: CPU UD fault; 3: clean syscall exit.
    for mode in 1..=3 {
        if !case(mode) {
            return false;
        }
    }
    if !power_stop_case() || !authority_case() {
        return false;
    }
    crate::serial::println(PROOF);
    true
}

fn authority_case() -> bool {
    let frames = memory::allocated_frames();
    let active = active_process_count();
    let mut manager = ProcessManager::new();
    require!(manager.spawn_shell(SHELL).is_ok());
    require!(manager
        .configure_services(&[ServiceRecipe {
            name: b"authority",
            elf: image(),
            token: 4,
            members: 1,
        }])
        .is_ok());
    let shell_pid = manager.slots[0].as_ref().unwrap().process.pid;
    let mut supervisor = Supervisor::new(manager);
    let id = supervisor
        .register(SERVICE_OWNER, b"authority", 1, POLICY)
        .unwrap();
    require!(supervisor.step(0).is_ok());
    let instance = supervisor.discover(SERVICE_OWNER, b"authority").unwrap();
    let key = supervisor.backend().service_member_keys(instance)[0].unwrap();
    let slot = key.slot as usize;
    let member_pid = supervisor.backend().slots[slot]
        .as_ref()
        .unwrap()
        .process
        .pid;
    let shell_key = supervisor.backend().slots[0].as_ref().unwrap().key;
    let handles_before = supervisor.backend().slots[0]
        .as_ref()
        .unwrap()
        .handles
        .len();
    supervisor
        .backend_mut()
        .complete_endpoint_connect(0, member_pid);
    require!(
        supervisor.backend().slots[0]
            .as_ref()
            .unwrap()
            .process
            .context
            .rax
            == genos_abi::USER_ERROR_UNAVAILABLE
    );
    require!(
        supervisor.backend().slots[0]
            .as_ref()
            .unwrap()
            .handles
            .len()
            == handles_before
    );
    let delegated = supervisor
        .backend_mut()
        .delegate_service_endpoint(instance, shell_key)
        .unwrap();
    {
        let member = supervisor.backend_mut().slots[slot].as_mut().unwrap();
        require!(member.process.profile == kernel::sandbox::Profile::EndpointService);
        require!(member.handles.len() == 1);
        require!(!member.file_rights_allowed(USER_FILE_RIGHT_READ));
        member.process.context.rdx = u64::from(shell_pid);
        for index in 0..USER_ENDPOINT_QUEUE_CAPACITY {
            require!(
                member.endpoints.enqueue(genos_abi::UserChannelMessage {
                    sender_pid: 240 + index as u64,
                    value: 123,
                }) == QueueResult::Queued(index + 1)
            );
        }
        require!(
            member.endpoints.enqueue(genos_abi::UserChannelMessage {
                sender_pid: 250,
                value: 456,
            }) == QueueResult::Full
        );
    }
    // Even a trusted adapter's compatibility request must fail revalidation.
    let pending = supervisor
        .backend_mut()
        .block_file_read(
            slot,
            FixedText::from_str("/USER/SERVICE.TXT"),
            paging::USER_DATA + 64,
            8,
        )
        .unwrap();
    let request = UserVfsRequest::Read(pending);
    require!(!supervisor.backend().vfs_request_authorized(request));
    require!(supervisor
        .backend_mut()
        .reject_vfs_request(request)
        .is_some());
    require!(supervisor
        .backend_mut()
        .reject_vfs_request(request)
        .is_none());
    for tick in 1..4096 {
        supervisor.backend_mut().poll(tick);
        let member = supervisor.backend().slots[slot].as_ref().unwrap();
        require!(member.process.output.as_str().is_empty() && !member.process.output_pending);
        if member.process.completed {
            require!(member.process.exit_code == 0 && member.process.report == 1960);
            break;
        }
    }
    require!(
        supervisor.backend().slots[slot]
            .as_ref()
            .unwrap()
            .process
            .completed
    );
    require!(supervisor.stop(SERVICE_OWNER, id).is_ok());
    require!(supervisor.backend().slots[slot].is_none());
    let shell = supervisor.backend().slots[0].as_ref().unwrap();
    require!(shell
        .endpoints
        .send_capability(&shell.handles, delegated)
        .is_none());
    require!(supervisor
        .backend_mut()
        .complete_file_read(pending, Some(b"late"))
        .is_err());
    require!(supervisor.backend_mut().kill(SHELL).is_ok());
    require!(supervisor.backend_mut().wait(SHELL).is_ok());
    require!(supervisor.backend().unified_handle_table_is_authoritative());
    drop(supervisor);
    require!(memory::allocated_frames() == frames && active_process_count() == active);
    crate::serial::println("SECURITY_SERVICE_AUTHORITY_READY ring3=true denied=1960 endpoint=explicit forgery=denied replay=denied queue=exhausted vfs=revoked reclaimed=true");
    true
}

// Exercise the same ordered service withdrawal and global slot teardown as
// the power coordinator without stopping the boot's live devices or console.
fn power_stop_case() -> bool {
    let frames = memory::allocated_frames();
    let active = active_process_count();
    let mut manager = ProcessManager::new();
    require!(manager.spawn_shell(SHELL).is_ok());
    let names: [&'static [u8]; 3] = [b"power-a", b"power-b", b"power-c"];
    let recipes = names.map(|name| ServiceRecipe {
        name,
        elf: image(),
        token: 0,
        members: 1,
    });
    require!(manager.configure_services(&recipes).is_ok());
    let shell_key = manager.slots[0].as_ref().unwrap().key;
    let mut supervisor = Supervisor::new(manager);
    for name in names {
        require!(supervisor.register(SERVICE_OWNER, name, 1, POLICY).is_ok());
    }
    require!(supervisor
        .register(SERVICE_OWNER, b"overflow", 1, POLICY)
        .is_err());
    for tick in 0..3 {
        require!(supervisor.step(tick).is_ok());
    }
    let instances = names.map(|name| supervisor.discover(SERVICE_OWNER, name).unwrap());
    let mut sends = [0; 3];
    for (index, instance) in instances.into_iter().enumerate() {
        sends[index] = supervisor
            .backend_mut()
            .delegate_service_endpoint(instance, shell_key)
            .unwrap();
    }
    for tick in 3..19 {
        supervisor.backend_mut().poll(tick);
    }
    require!(supervisor.backend().live_count() == 4);
    // Each native member must have crossed Ring 3 and yielded before stop.
    for member in supervisor.backend().slots[1..].iter().flatten() {
        require!(member.process.context.rip != paging::USER_CODE);
    }
    let slot = supervisor.backend().service_member_keys(instances[2])[0]
        .unwrap()
        .slot as usize;
    let pending = supervisor
        .backend_mut()
        .block_file_read(
            slot,
            FixedText::from_str("/USER/SERVICE.TXT"),
            paging::USER_DATA,
            8,
        )
        .unwrap();
    supervisor.close_owner(SERVICE_OWNER);
    require!(supervisor.is_empty());
    require!(supervisor.backend().slots[1..].iter().all(Option::is_none));
    require!(supervisor
        .backend()
        .service_groups
        .iter()
        .all(Option::is_none));
    for instance in instances {
        require!(!supervisor.resolve(SERVICE_OWNER, instance));
        require!(supervisor
            .backend_mut()
            .delegate_service_endpoint(instance, shell_key)
            .is_none());
    }
    let shell = supervisor.backend().slots[0].as_ref().unwrap();
    for send in sends {
        require!(shell
            .endpoints
            .send_capability(&shell.handles, send)
            .is_none());
    }
    require!(supervisor
        .backend_mut()
        .complete_file_read(pending, Some(b"late"))
        .is_err());
    for tick in 3..35 {
        supervisor.close_owner(SERVICE_OWNER);
        require!(supervisor.step(tick) == Ok(None));
        require!(supervisor.backend_mut().stop_all_for_power());
        require!(supervisor.backend().slots.iter().all(Option::is_none));
        require!(supervisor.backend().unified_handle_table_is_authoritative());
        require!(supervisor
            .backend_mut()
            .complete_file_read(pending, Some(b"late"))
            .is_err());
        require!(memory::allocated_frames() == frames && active_process_count() == active);
    }
    drop(supervisor);
    require!(memory::allocated_frames() == frames && active_process_count() == active);
    crate::serial::println("USER_POWER_SERVICES_OK groups=3 members=3 capacity=exhausted discovery=revoked pending=cancelled frames=baseline");
    true
}

fn case(mode: u64) -> bool {
    let frames = memory::allocated_frames();
    let active = active_process_count();
    let mut manager = ProcessManager::new();
    require!(manager.spawn_shell(SHELL).is_ok());
    let admitted_frames = memory::allocated_frames();
    for (name, elf, members) in [
        (&b"Bad"[..], image(), 1),
        (&b"empty"[..], image(), 0),
        (&b"large"[..], image(), 4),
        (&b"invalid"[..], &b"ELF"[..], 1),
    ] {
        require!(manager
            .configure_services(&[ServiceRecipe {
                name,
                elf,
                token: 0,
                members
            }])
            .is_err());
        require!(
            memory::allocated_frames() == admitted_frames
                && manager.slots[1..].iter().all(Option::is_none)
        );
    }
    let duplicate = ServiceRecipe {
        name: b"same",
        elf: image(),
        token: 0,
        members: 1,
    };
    require!(manager.configure_services(&[duplicate, duplicate]).is_err());
    require!(manager
        .configure_services(&[
            ServiceRecipe {
                members: 2,
                ..duplicate
            },
            ServiceRecipe {
                name: b"other",
                members: 2,
                ..duplicate
            },
        ])
        .is_err());
    require!(manager
        .configure_services(&[
            ServiceRecipe {
                name: b"peer",
                elf: image(),
                token: 0,
                members: 1
            },
            ServiceRecipe {
                name: b"storm",
                elf: image(),
                token: mode,
                members: 2
            },
        ])
        .is_ok());
    let shell_key = manager.slots[0].as_ref().unwrap().key;
    let console = manager.slots[0].as_ref().unwrap().process.console_handle;
    let lifecycle = manager.slots[0].as_ref().unwrap().process.lifecycle_handle;
    let mut supervisor = Supervisor::new(manager);
    let peer_id = supervisor
        .register(SERVICE_OWNER, b"peer", 1, POLICY)
        .unwrap();
    let storm_id = supervisor
        .register(SERVICE_OWNER, b"storm", 2, POLICY)
        .unwrap();
    require!(supervisor
        .register(SERVICE_OWNER, b"overflow", 1, POLICY)
        .is_err());
    require!(supervisor.step(0).is_ok());
    let peer = supervisor.discover(SERVICE_OWNER, b"peer").unwrap();
    let peer_key = supervisor.backend().service_member_keys(peer)[0].unwrap();
    let peer_slot = peer_key.slot as usize;
    let peer_receive = {
        let peer = supervisor.backend().slots[peer_slot].as_ref().unwrap();
        require!(peer.process.console_handle == 0 && peer.process.lifecycle_handle == 0);
        // Endpoint creation allocated the sole endpoint handle.
        peer.endpoints.published_generation().unwrap()
    };
    let message = genos_abi::UserChannelMessage {
        sender_pid: 240,
        value: 0x8ead_0123_dead_beef,
    };
    require!(
        supervisor.backend_mut().slots[peer_slot]
            .as_mut()
            .unwrap()
            .endpoints
            .enqueue(message)
            == QueueResult::Queued(1)
    );
    let peer_send = supervisor
        .backend_mut()
        .delegate_service_endpoint(peer, shell_key)
        .unwrap();
    require!(supervisor.step(1).is_ok());
    let storm = supervisor.discover(SERVICE_OWNER, b"storm").unwrap();
    let keys = supervisor.backend().service_member_keys(storm);
    require!(keys.iter().flatten().count() == 2);
    for key in keys.into_iter().flatten() {
        let member = supervisor.backend().slots[key.slot as usize]
            .as_ref()
            .unwrap();
        require!(
            member.parent_key.is_none()
                && member.process.console_handle == 0
                && member.process.lifecycle_handle == 0
        );
    }
    require!(supervisor
        .backend_mut()
        .delegate_service_endpoint(storm, peer_key)
        .is_none());
    require!(supervisor
        .backend_mut()
        .delegate_service_endpoint(storm, keys[0].unwrap())
        .is_none());
    require!(supervisor
        .backend_mut()
        .delegate_service_endpoint(storm, keys[1].unwrap())
        .is_some());
    // Park a real secondary member's deferred file request. Primary failure
    // must cancel it before slot reuse; a late completion must never copy out.
    let pending_slot = keys[1].unwrap().slot as usize;
    let pending = supervisor
        .backend_mut()
        .block_file_read(
            pending_slot,
            FixedText::from_str("/USER/SERVICE.TXT"),
            paging::USER_DATA,
            8,
        )
        .unwrap();
    let storm_send = supervisor
        .backend_mut()
        .delegate_service_endpoint(storm, shell_key)
        .unwrap();
    require!(supervisor
        .backend_mut()
        .delegate_service_endpoint(
            storm,
            ProcessKey {
                incarnation: shell_key.incarnation + 1,
                ..shell_key
            }
        )
        .is_none());
    require!(!supervisor.resolve(
        ProcessKey {
            incarnation: 2,
            ..SERVICE_OWNER
        },
        storm
    ));
    let mut terminations = 0;
    for tick in 2..160 {
        supervisor.backend_mut().poll(tick);
        if let Ok(Some(event)) = supervisor.step(tick) {
            if event.service == storm_id && event.status.is_some() {
                terminations += 1;
            }
        }
        let shell = supervisor.backend().slots[0].as_ref().unwrap();
        require!(shell.key == shell_key && !shell.process.completed);
        require!(shell
            .handles
            .allows(console, HandleKind::Console, HANDLE_RIGHT_USE));
        require!(shell
            .handles
            .allows(lifecycle, HandleKind::Lifecycle, HANDLE_RIGHT_USE));
        require!(shell
            .endpoints
            .send_capability(&shell.handles, peer_send)
            .is_some());
        let peer_process = supervisor.backend().slots[peer_slot].as_ref().unwrap();
        require!(peer_process.key == peer_key && peer_process.endpoints.queue_depth() == 1);
        require!(peer_process.endpoints.published_generation() == Some(peer_receive));
        require!(supervisor.resolve(SERVICE_OWNER, peer));
    }
    require!(terminations == if mode == 3 { 1 } else { 3 });
    require!(supervisor
        .backend_mut()
        .complete_file_read(pending, Some(b"late"))
        .is_err());
    require!(
        supervisor.state(SERVICE_OWNER, storm_id)
            == Ok(if mode == 3 {
                State::Stopped
            } else {
                State::Exhausted
            })
    );
    require!(!supervisor.resolve(SERVICE_OWNER, storm));
    require!(supervisor
        .backend_mut()
        .delegate_service_endpoint(storm, shell_key)
        .is_none());
    let shell = supervisor.backend().slots[0].as_ref().unwrap();
    require!(shell
        .endpoints
        .send_capability(&shell.handles, storm_send)
        .is_none());
    // A console incarnation owns no service member. Replacing the shell must
    // preserve a live group's identity, discovery and queued message exactly.
    let before_replacement = memory::allocated_frames();
    require!(supervisor.backend_mut().kill(SHELL).is_ok());
    require!(supervisor.resolve(SERVICE_OWNER, peer));
    {
        let peer_process = supervisor.backend().slots[peer_slot].as_ref().unwrap();
        require!(peer_process.key == peer_key && !peer_process.process.completed);
        require!(peer_process.parent_key.is_none() && peer_process.endpoints.queue_depth() == 1);
    }
    require!(supervisor.backend_mut().wait(SHELL).is_ok());
    require!(supervisor.backend_mut().spawn_shell(SHELL).is_ok());
    require!(memory::allocated_frames() == before_replacement);
    let replacement = supervisor.backend().slots[0].as_ref().unwrap();
    require!(replacement.key != shell_key);
    require!(replacement
        .endpoints
        .send_capability(&replacement.handles, peer_send)
        .is_none());
    require!(supervisor.backend().service_member_keys(peer)[0] == Some(peer_key));
    require!(supervisor.discover(SERVICE_OWNER, b"peer") == Some(peer));
    require!(supervisor.resolve(SERVICE_OWNER, peer));
    let replacement_key = replacement.key;
    let peer_send = supervisor
        .backend_mut()
        .delegate_service_endpoint(peer, replacement_key)
        .unwrap();
    let queued = supervisor.backend_mut().slots[peer_slot]
        .as_mut()
        .unwrap()
        .endpoints
        .pop_message()
        .unwrap();
    require!(queued.sender_pid == message.sender_pid && queued.value == message.value);
    require!(supervisor.stop(SERVICE_OWNER, storm_id).is_ok());
    require!(supervisor.stop(SERVICE_OWNER, peer_id).is_ok());
    require!(supervisor.backend().slots[1..].iter().all(Option::is_none));
    let shell = supervisor.backend().slots[0].as_ref().unwrap();
    require!(shell
        .endpoints
        .send_capability(&shell.handles, peer_send)
        .is_none());
    require!(supervisor.backend_mut().kill(SHELL).is_ok());
    require!(supervisor.backend_mut().wait(SHELL).is_ok());
    require!(supervisor.backend().unified_handle_table_is_authoritative());
    drop(supervisor);
    memory::allocated_frames() == frames && active_process_count() == active
}

#[cfg(feature = "memory-test-faults")]
pub(super) fn run_rollback() -> bool {
    let frames = memory::allocated_frames();
    let active = active_process_count();
    let mut manager = ProcessManager::new();
    require!(manager.spawn_shell(SHELL).is_ok());
    require!(manager
        .configure_services(&[ServiceRecipe {
            name: b"pair",
            elf: image(),
            token: 0,
            members: 2
        }])
        .is_ok());
    let baseline = memory::allocated_frames();
    let baseline_active = active_process_count();
    let mut supervisor = Supervisor::new(manager);
    let mut allocations = 0;
    for cutoff in 0..64 {
        let id = supervisor
            .register(SERVICE_OWNER, b"pair", 2, POLICY)
            .unwrap();
        memory::fail_after(Some(cutoff));
        let step = supervisor.step(cutoff as u64);
        memory::fail_after(None);
        require!(step.is_ok());
        let running = supervisor.state(SERVICE_OWNER, id) == Ok(State::Running);
        require!(supervisor.remove(SERVICE_OWNER, id).is_ok());
        require!(supervisor.backend().slots[1..].iter().all(Option::is_none));
        require!(supervisor.backend().unified_handle_table_is_authoritative());
        require!(
            memory::allocated_frames() == baseline && active_process_count() == baseline_active
        );
        if running {
            allocations = cutoff;
            break;
        }
    }
    require!(allocations == 20);
    require!(supervisor.backend_mut().kill(SHELL).is_ok());
    require!(supervisor.backend_mut().wait(SHELL).is_ok());
    drop(supervisor);
    require!(memory::allocated_frames() == frames && active_process_count() == active);
    crate::serial::println(
        "USER_SERVICE_ROLLBACK_READY members=2 allocation_points=20 reclaimed=true",
    );
    true
}
