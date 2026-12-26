use super::*;
use crate::console_text::FixedText;
use core::cell::Cell;
use std::rc::Rc;

const PARENT: u64 = 11;
const PEER: u64 = 22;
const CHILD: u64 = 33;
const EXEC: u64 = 1;
const CWD: u64 = 2;
const AMBIENT: u64 = 3;
const LIMIT: Budget = Budget {
    mapped_pages: 14,
    handles: 4,
    startup_bytes: STARTUP_BYTES,
};
type Pool = StreamPool<3, 8>;

fn image() -> std::vec::Vec<u8> {
    let mut bytes = std::vec![0; 8208];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    for (offset, value) in [(16, 2u16), (18, 62), (52, 64), (54, 56), (56, 2)] {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
    for (offset, value) in [(24, native_image::USER_CODE), (32, 64)] {
        bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    for (header, file, address, flags) in [
        (64, 4096, native_image::USER_CODE, 5u32),
        (120, 8192, native_image::USER_DATA, 6),
    ] {
        bytes[header..header + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[header + 4..header + 8].copy_from_slice(&flags.to_le_bytes());
        for (offset, value) in [(8, file), (16, address), (32, 16), (40, 4096), (48, 4096)] {
            bytes[header + offset..header + offset + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

struct Fixture {
    streams: Pool,
    parent: HandleTable<8>,
    peers: HandleTable<4>,
    stdio: [u64; 3],
    peer_ends: [u64; 3],
}

impl Fixture {
    fn new() -> Self {
        let mut streams = Pool::new();
        let mut parent = HandleTable::new();
        let mut peers = HandleTable::new();
        assert!(parent.register(EXEC, HandleKind::Executable, RIGHT_EXECUTE));
        assert!(parent.register(CWD, HandleKind::File, genos_abi::USER_FILE_RIGHT_READ));
        assert!(parent.register(AMBIENT, HandleKind::Console, 1));
        let (stdin, input) = streams
            .create((PARENT, &mut parent), (PEER, &mut peers))
            .unwrap();
        let (output, stdout) = streams
            .create((PEER, &mut peers), (PARENT, &mut parent))
            .unwrap();
        let (error, stderr) = streams
            .create((PEER, &mut peers), (PARENT, &mut parent))
            .unwrap();
        streams.write(&peers, PEER, input, b"input").unwrap();
        Self {
            streams,
            parent,
            peers,
            stdio: [stdin, stdout, stderr],
            peer_ends: [input, output, error],
        }
    }

    fn request(&self) -> Request<'static> {
        Request {
            executable: EXEC,
            arguments: &[b"app", b"", b"two words"],
            environment: Some(&[b"LANG=C"]),
            directory: CWD,
            stdio: self.stdio,
            budget: LIMIT,
        }
    }

    fn context<'a, 'image>(&'a mut self, bytes: &'image [u8]) -> Context<'a, 'image, 8, 3, 8> {
        Context {
            streams: &mut self.streams,
            parent: (PARENT, &mut self.parent),
            child_owner: CHILD,
            executable: Executable {
                handle: EXEC,
                abi: genos_abi::USER_ABI_VERSION,
                layout: genos_abi::USER_IMAGE_LAYOUT_VERSION,
                bytes,
            },
            directory: WorkingDirectory {
                handle: CWD,
                scope: DirectoryScope::new(FixedText::from_str("/USER/APP")).unwrap(),
            },
            ceiling: LIMIT,
        }
    }

    fn unchanged(&mut self) {
        assert_eq!(self.parent.len(), 6);
        assert_eq!(self.peers.len(), 3);
        assert_eq!(self.streams.live_streams(), 3);
        let mut bytes = [0; 8];
        assert_eq!(
            self.streams
                .read(&self.parent, PARENT, self.stdio[0], &mut bytes),
            Ok(5)
        );
        assert_eq!(&bytes[..5], b"input");
        for handle in &self.stdio[1..] {
            assert_eq!(
                self.streams.write(&self.parent, PARENT, *handle, b"x"),
                Ok(1)
            );
        }
        self.streams.close_owner(&mut self.parent, PARENT);
        self.streams.close_owner(&mut self.peers, PEER);
        assert_eq!(self.streams.live_streams(), 0);
    }
}

// An adapter fixture owns each partial reservation in the guard supplied to the
// real coordinator. This tests the generic rollback seam, not physical paging.
struct Reservations {
    live: Rc<Cell<usize>>,
    count: usize,
}
impl Reservations {
    fn new(live: &Rc<Cell<usize>>) -> Self {
        Self {
            live: live.clone(),
            count: 0,
        }
    }
    fn acquire(&mut self) {
        self.count += 1;
        self.live.set(self.live.get() + 1);
    }
}
impl Drop for Reservations {
    fn drop(&mut self) {
        self.live.set(self.live.get() - self.count);
    }
}

#[test]
fn successful_child_has_exact_grants_owned_startup_and_explicit_scope() {
    let bytes = image();
    let mut fixture = Fixture::new();
    let live = Rc::new(Cell::new(0));
    let mut argument = *b"argument";
    let args: &[&[u8]] = &[&argument];
    let mut request = fixture.request();
    request.arguments = args;
    let child: Child<'_, _, 4> = fixture
        .context(&bytes)
        .construct(&request, Reservations::new(&live), |plan, guard| {
            assert_eq!(plan.image.page_count(), 2);
            assert_eq!(plan.directory.current().as_str(), "/USER/APP");
            guard.acquire();
            Ok::<_, ()>(())
        })
        .unwrap()
        .publish();
    argument.fill(b'!');
    assert_eq!(
        child
            .plan()
            .strings
            .arguments()
            .collect::<std::vec::Vec<_>>(),
        [b"argument".as_slice()]
    );
    assert_eq!(
        child
            .plan()
            .strings
            .environment()
            .unwrap()
            .collect::<std::vec::Vec<_>>(),
        [b"LANG=C".as_slice()]
    );
    assert!(child
        .plan()
        .directory
        .resolve("../escape", |_| true)
        .is_none());
    assert_eq!(child.registry().len(), 3);
    for handle in [EXEC, CWD, AMBIENT] {
        assert!(!child.registry().contains(handle));
    }
    assert_eq!(fixture.parent.len(), 3);
    assert_eq!(child.owner(), CHILD);
    assert_eq!(child.resources().count, 1);
    for (index, &handle) in fixture.stdio.iter().enumerate() {
        assert!(!fixture.parent.contains(handle));
        assert!(child.registry().allows(
            handle,
            if index == 0 {
                HandleKind::StreamRead
            } else {
                HandleKind::StreamWrite
            },
            1
        ));
    }
    let mut out = [0; 8];
    assert_eq!(
        fixture
            .streams
            .read(&fixture.parent, PARENT, fixture.stdio[0], &mut out),
        Err(StreamError::InvalidHandle)
    );
    assert_eq!(
        fixture
            .streams
            .read(child.registry(), CHILD, fixture.stdio[0], &mut out),
        Ok(5)
    );
    assert_eq!(&out[..5], b"input");
    assert_eq!(
        fixture
            .streams
            .write(child.registry(), CHILD, fixture.stdio[1], b"out"),
        Ok(3)
    );
    assert_eq!(
        fixture
            .streams
            .write(child.registry(), CHILD, fixture.stdio[2], b"err"),
        Ok(3)
    );
    child.close(&mut fixture.streams);
    assert_eq!(live.get(), 0);
    assert_eq!(
        fixture
            .streams
            .write(&fixture.peers, PEER, fixture.peer_ends[0], b"x"),
        Err(StreamError::BrokenPeer)
    );
    for (handle, expected) in [
        (fixture.peer_ends[1], b"out"),
        (fixture.peer_ends[2], b"err"),
    ] {
        assert_eq!(
            fixture.streams.read(&fixture.peers, PEER, handle, &mut out),
            Ok(3)
        );
        assert_eq!(&out[..3], expected);
        assert_eq!(
            fixture.streams.read(&fixture.peers, PEER, handle, &mut out),
            Ok(0)
        );
    }
    fixture.streams.close_owner(&mut fixture.peers, PEER);
    assert_eq!(fixture.streams.live_streams(), 0);
}

#[test]
fn every_private_construction_cutoff_releases_partial_resources_without_moving_streams() {
    let bytes = image();
    for cutoff in 0..=4 {
        let mut fixture = Fixture::new();
        let request = fixture.request();
        let live = Rc::new(Cell::new(0));
        let result = fixture.context(&bytes).construct::<_, _, 4>(
            &request,
            Reservations::new(&live),
            |_, guard| {
                for step in 0..4 {
                    if step == cutoff {
                        return Err(step);
                    }
                    guard.acquire();
                }
                Err(cutoff)
            },
        );
        assert!(matches!(result, Err(Error::Construction(value)) if value == cutoff));
        drop(result);
        assert_eq!(live.get(), 0, "cutoff {cutoff}");
        fixture.unchanged();
    }
}

#[test]
fn invalid_elf_abi_and_authority_reject_before_backend_construction() {
    for case in 0..14 {
        let mut bytes = image();
        let mut fixture = Fixture::new();
        let mut request = fixture.request();
        if case == 0 {
            bytes[0] = 0;
        }
        if case == 1 {
            bytes[124..128].copy_from_slice(&7u32.to_le_bytes());
        }
        if case == 4 {
            request.executable += 100;
        }
        if case == 5 {
            request.directory += 100;
        }
        if case == 6 {
            assert!(fixture.parent.unregister(EXEC, HandleKind::Executable));
        }
        if case == 7 {
            assert!(fixture.parent.unregister(EXEC, HandleKind::Executable));
            assert!(fixture.parent.register(EXEC, HandleKind::Executable, 0));
        }
        if case == 8 {
            assert!(fixture.parent.unregister(CWD, HandleKind::File));
            assert!(fixture.parent.register(
                CWD,
                HandleKind::File,
                genos_abi::USER_FILE_RIGHT_WRITE
            ));
        }
        if case == 9 {
            assert!(fixture.parent.unregister(EXEC, HandleKind::Executable));
            assert!(fixture
                .parent
                .register(EXEC, HandleKind::File, RIGHT_EXECUTE));
        }
        if matches!(case, 12 | 13) {
            assert!(fixture.parent.unregister(CWD, HandleKind::File));
            if case == 13 {
                assert!(fixture.parent.register(
                    CWD,
                    HandleKind::Executable,
                    genos_abi::USER_FILE_RIGHT_READ
                ));
            }
        }
        let mut context = fixture.context(&bytes);
        if case == 2 {
            context.executable.abi += 1;
        }
        if case == 3 {
            context.executable.layout += 1;
        }
        if case == 10 {
            context.parent.0 = 0;
        }
        if case == 11 {
            context.child_owner = 0;
        }
        let result = context
            .construct::<_, (), 4>(&request, (), |_, _| panic!("built rejected case {case}"));
        assert!(
            matches!(
                (case, &result),
                (0 | 1, Err(Error::Image(_)))
                    | (2 | 3, Err(Error::UnsupportedAbi))
                    | (4..=13, Err(Error::Authority))
            ),
            "case {case}"
        );
        drop(result);
        assert_eq!(
            fixture.parent.len(),
            if matches!(case, 6 | 12) { 5 } else { 6 }
        );
        assert_eq!(fixture.streams.live_streams(), 3);
        fixture.streams.close_owner(&mut fixture.parent, PARENT);
        fixture.streams.close_owner(&mut fixture.peers, PEER);
        assert_eq!(fixture.streams.live_streams(), 0);
    }
}

#[test]
fn string_and_budget_bounds_reject_without_truncation_or_construction() {
    let bytes = image();
    let long = [b'x'; STARTUP_BYTES];
    for case in 0..16 {
        let mut fixture = Fixture::new();
        let mut request = fixture.request();
        let nine: [&[u8]; 9] = [b"a"; 9];
        let too_long: [&[u8]; 1] = [&long];
        match case {
            0 => request.arguments = &nine,
            1 => request.arguments = &too_long,
            2 => request.arguments = &[b"a\0b"],
            3 => request.environment = Some(&[b"NOVALUE"]),
            4 => request.environment = Some(&[b"=empty"]),
            5 => request.environment = Some(&[b"9KEY=x"]),
            6 => request.environment = Some(&[b"KEY=x\0"]),
            7 => request.environment = Some(&nine),
            8 => request.budget.mapped_pages = 5,
            9 => request.budget.mapped_pages = LIMIT.mapped_pages + 1,
            10 => request.budget.handles = 2,
            11 => request.budget.handles = 5,
            12 => request.budget.startup_bytes = 1,
            13 => request.budget.startup_bytes = STARTUP_BYTES + 1,
            14 => request.budget.handles = usize::MAX,
            15 => request.budget.mapped_pages = usize::MAX,
            _ => unreachable!(),
        }
        assert!(fixture
            .context(&bytes)
            .construct::<_, (), 4>(&request, (), |_, _| panic!("built case {case}"))
            .is_err());
        fixture.unchanged();
    }
    let mut fixture = Fixture::new();
    let mut request = fixture.request();
    request.budget.startup_bytes = 27;
    assert!(fixture
        .context(&bytes)
        .construct::<_, (), 2>(&request, (), |_, _| panic!("built small registry"))
        .is_err());
    fixture.unchanged();
}

#[test]
fn stale_wrong_owner_kind_rights_duplicate_and_waiting_stdio_are_atomic_denials() {
    let bytes = image();
    for case in 0..8 {
        let mut fixture = Fixture::new();
        let mut request = fixture.request();
        let original = request.stdio[2];
        let wait = if case == 6 {
            Some(
                fixture
                    .streams
                    .wait(&fixture.parent, PARENT, original)
                    .unwrap(),
            )
        } else {
            None
        };
        match case {
            0 => request.stdio[2] = u64::MAX,
            1 => request.stdio[2] = fixture.peer_ends[0],
            2 => request.stdio.swap(0, 2),
            3 => request.stdio[2] = request.stdio[1],
            4 | 5 => {
                assert!(fixture.parent.unregister(original, HandleKind::StreamWrite));
                assert!(fixture.parent.register(
                    original,
                    if case == 4 {
                        HandleKind::File
                    } else {
                        HandleKind::StreamWrite
                    },
                    if case == 4 { 1 } else { 0 }
                ));
            }
            _ => {}
        }
        let mut context = fixture.context(&bytes);
        if case == 7 {
            context.child_owner = PARENT;
        }
        assert!(context
            .construct::<_, (), 4>(&request, (), |_, _| panic!("built case {case}"))
            .is_err());
        if let Some(wait) = wait {
            assert!(fixture.streams.cancel(&fixture.parent, wait));
        }
        if matches!(case, 4 | 5) {
            assert!(fixture.parent.unregister(
                original,
                if case == 4 {
                    HandleKind::File
                } else {
                    HandleKind::StreamWrite
                }
            ));
            assert!(fixture
                .parent
                .register(original, HandleKind::StreamWrite, 1));
        }
        fixture.unchanged();
    }
}

#[test]
fn maximum_startup_and_absent_versus_empty_environment_are_preserved() {
    let bytes = image();
    let argument = [b'x'; STARTUP_BYTES - 1];
    for environment in [None, Some([].as_slice())] {
        let mut fixture = Fixture::new();
        let mut request = fixture.request();
        let args: &[&[u8]] = &[&argument];
        request.arguments = args;
        request.environment = environment;
        request.budget.handles = 3;
        let child: Child<'_, _, 3> = fixture
            .context(&bytes)
            .construct(&request, (), |_, _| Ok::<_, ()>(()))
            .unwrap()
            .publish();
        assert_eq!(
            child.plan().strings.arguments().next(),
            Some(argument.as_slice())
        );
        assert_eq!(
            child.plan().strings.environment().is_some(),
            environment.is_some()
        );
        child.close(&mut fixture.streams);
    }
}

#[test]
fn dropping_unpublished_child_restores_parent_and_reclaims_backend_reservations() {
    let bytes = image();
    let mut fixture = Fixture::new();
    let request = fixture.request();
    let live = Rc::new(Cell::new(0));
    let pending = fixture
        .context(&bytes)
        .construct::<_, (), 4>(&request, Reservations::new(&live), |_, guard| {
            guard.acquire();
            Ok(())
        })
        .unwrap();
    assert_eq!(live.get(), 1);
    drop(pending);
    assert_eq!(live.get(), 0);
    fixture.unchanged();
}

#[test]
fn kernel_ceiling_and_existing_child_incarnation_are_admission_limits() {
    let bytes = image();
    for case in 0..4 {
        let mut fixture = Fixture::new();
        let request = fixture.request();
        let mut context = fixture.context(&bytes);
        match case {
            0 => context.ceiling.mapped_pages -= 1,
            1 => context.ceiling.handles -= 1,
            2 => context.ceiling.startup_bytes -= 1,
            3 => context.child_owner = PEER,
            _ => unreachable!(),
        }
        assert!(context
            .construct::<_, (), 4>(&request, (), |_, _| panic!("built rejected ceiling"))
            .is_err());
        fixture.unchanged();
    }
}

#[test]
fn closed_reused_stream_identifiers_cannot_grant_the_replacement_endpoint() {
    let bytes = image();
    let mut fixture = Fixture::new();
    let mut request = fixture.request();
    let stale = request.stdio[2];
    fixture
        .streams
        .close(&mut fixture.parent, PARENT, stale)
        .unwrap();
    fixture
        .streams
        .close(&mut fixture.peers, PEER, fixture.peer_ends[2])
        .unwrap();
    let (reader, writer) = fixture
        .streams
        .create((PEER, &mut fixture.peers), (PARENT, &mut fixture.parent))
        .unwrap();
    assert_ne!(writer, stale);
    fixture.stdio[2] = writer;
    fixture.peer_ends[2] = reader;
    request.stdio[2] = stale;
    assert!(fixture
        .context(&bytes)
        .construct::<_, (), 4>(&request, (), |_, _| panic!("built stale endpoint"))
        .is_err());
    fixture.unchanged();
}

#[test]
fn maximum_string_counts_preserve_argument_bytes_and_environment_order() {
    let bytes = image();
    let mut fixture = Fixture::new();
    let arguments: [&[u8]; STRING_CAPACITY] = [
        b"app",
        b"",
        b"\xff\xfe",
        b"two words",
        b"a",
        b"b",
        b"c",
        b"d",
    ];
    let environment: [&[u8]; STRING_CAPACITY] = [
        b"KEY=first",
        b"EMPTY=",
        b"KEY=second",
        b"BINARY=\xff\xfe",
        b"_A1=x=y",
        b"B=b",
        b"C=c",
        b"D=d",
    ];
    let mut request = fixture.request();
    request.arguments = &arguments;
    request.environment = Some(&environment);
    let child: Child<'_, _, 4> = fixture
        .context(&bytes)
        .construct(&request, (), |plan, _| {
            assert_eq!(plan.strings.arguments().len(), STRING_CAPACITY);
            assert_eq!(plan.strings.environment().unwrap().len(), STRING_CAPACITY);
            Ok::<_, ()>(())
        })
        .unwrap()
        .publish();
    assert_eq!(
        child
            .plan()
            .strings
            .arguments()
            .collect::<std::vec::Vec<_>>(),
        arguments
    );
    assert_eq!(
        child
            .plan()
            .strings
            .environment()
            .unwrap()
            .collect::<std::vec::Vec<_>>(),
        environment
    );
    child.close(&mut fixture.streams);
    fixture.streams.close_owner(&mut fixture.peers, PEER);
    assert_eq!(fixture.streams.live_streams(), 0);
    assert_eq!(fixture.parent.len(), 3);
}

#[test]
fn backend_panic_reclaims_each_partial_reservation_without_moving_streams() {
    let bytes = image();
    for cutoff in 0..=4 {
        let mut fixture = Fixture::new();
        let request = fixture.request();
        let live = Rc::new(Cell::new(0));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _pending = fixture.context(&bytes).construct::<_, (), 4>(
                &request,
                Reservations::new(&live),
                |_, guard| {
                    for _ in 0..cutoff {
                        guard.acquire();
                    }
                    panic!("backend panic after {cutoff} reservations");
                },
            );
        }));
        assert!(result.is_err(), "cutoff {cutoff}");
        assert_eq!(live.get(), 0, "cutoff {cutoff}");
        fixture.unchanged();
    }
}

#[test]
fn continuing_registry_limit_survives_publication_and_cleanup() {
    let mut fixture = Fixture::new();
    let bytes = image();
    let mut request = fixture.request();
    request.budget.handles = 3;
    let child = fixture
        .context(&bytes)
        .construct::<_, (), 4>(&request, (), |_, _| Ok(()))
        .unwrap()
        .publish();
    let (_, mut registry, _) = child.into_parts();
    assert_eq!(registry.remaining_capacity(), 0);
    assert!(!registry.register(99, HandleKind::File, 1));
    fixture.streams.close_owner(&mut registry, CHILD);
    assert_eq!(registry.remaining_capacity(), 3);
    registry.clear();
    for handle in 100..103 {
        assert!(registry.register(handle, HandleKind::File, 1));
    }
    assert!(!registry.register(103, HandleKind::File, 1));
    fixture.streams.close_owner(&mut fixture.peers, PEER);
    assert_eq!(fixture.streams.live_streams(), 0);
}

#[test]
fn hostile_delegation_campaign_preserves_originals_and_reclaims_streams() {
    use crate::file_handle::{FileHandles, OpenInfo};
    use genos_abi::{
        USER_FILE_KIND_REGULAR, USER_FILE_RIGHT_READ as READ, USER_FILE_RIGHT_WRITE as WRITE,
    };
    let bytes = image();
    for bit in 0..64 {
        let mut fixture = Fixture::new();
        let mut parent = FileHandles::new(1);
        let mut child = FileHandles::new(2);
        let path = FixedText::from_str("/USER/A");
        let info = OpenInfo {
            kind: USER_FILE_KIND_REGULAR,
            size: 1,
        };
        let original = parent
            .allocate(path, info, READ | WRITE, None, &mut fixture.parent)
            .unwrap();
        assert!(parent
            .grant_read(original ^ (1u64 << bit), &fixture.parent)
            .is_none());
        assert!(parent.grant_read(EXEC, &fixture.parent).is_none());
        let mut request = fixture.request();
        request.budget.handles = 3 + bit % 2;
        let grant = parent.grant_read(original, &fixture.parent).unwrap();
        let mut pending = fixture
            .context(&bytes)
            .construct::<_, _, 4>(&request, (), |_, _| Ok::<_, ()>(()))
            .unwrap();
        let handle = pending.install_read(grant, &mut child);
        if bit % 2 == 0 {
            assert!(handle.is_none() && child.is_empty());
            drop(pending);
        } else {
            let handle = handle.unwrap();
            let published = pending.publish();
            assert_ne!(handle, original);
            assert_eq!(
                child
                    .get(handle, READ, published.registry())
                    .unwrap()
                    .rights,
                READ
            );
            assert!(child.get(handle, WRITE, published.registry()).is_none());
            let (_, mut registry, _) = published.into_parts();
            assert!(child.close(handle, &mut registry));
            assert!(!child.close(handle, &mut registry));
            assert!(child.grant_read(handle, &registry).is_none());
            fixture.streams.close_owner(&mut registry, CHILD);
            fixture.streams.close_owner(&mut fixture.peers, PEER);
            assert!(registry.is_empty() && child.is_empty());
            assert_eq!(fixture.streams.live_streams(), 0);
        }
        assert!(parent.get(original, WRITE, &fixture.parent).is_some());
        assert!(parent.close(original, &mut fixture.parent));
        let replacement = parent
            .allocate(path, info, WRITE, None, &mut fixture.parent)
            .unwrap();
        assert!(parent.grant_read(original, &fixture.parent).is_none());
        assert!(parent.grant_read(replacement, &fixture.parent).is_none());
        assert!(parent.close(replacement, &mut fixture.parent));
        let snapshot = parent
            .allocate(path, info, READ, Some(b"x"), &mut fixture.parent)
            .unwrap();
        assert!(parent.grant_read(snapshot, &fixture.parent).is_none());
        assert!(parent.close(snapshot, &mut fixture.parent));
        if bit % 2 == 0 {
            fixture.unchanged();
        }
    }
}
