//! Real paging evidence for the unpublished coordinator construction boundary.
//! These private fixtures never enter Ring 3 or publish a scheduler task.
use super::*;
use kernel::{native_spawn as spawn, stream::StreamPool};

const PARENT: u64 = 11;
const PEER: u64 = 22;
const CHILD: u64 = 33;
const EXECUTABLE: u64 = 1;
const DIRECTORY: u64 = 2;
const LIMIT: spawn::Budget = spawn::Budget {
    mapped_pages: 14,
    handles: 8,
    startup_bytes: spawn::STARTUP_BYTES,
};

struct Fixture {
    streams: StreamPool<3, 8>,
    parent: HandleTable<8>,
    peers: HandleTable<8>,
    stdio: [u64; 3],
    peer_ends: [u64; 3],
}

impl Fixture {
    fn new() -> Self {
        let mut streams = StreamPool::new();
        let mut parent = HandleTable::new();
        let mut peers = HandleTable::new();
        assert!(parent.register(EXECUTABLE, HandleKind::Executable, 1));
        assert!(parent.register(DIRECTORY, HandleKind::File, USER_FILE_RIGHT_READ));
        let (stdin, input) = streams
            .create((PARENT, &mut parent), (PEER, &mut peers))
            .expect("native probe stdin");
        let (output, stdout) = streams
            .create((PEER, &mut peers), (PARENT, &mut parent))
            .expect("native probe stdout");
        let (error, stderr) = streams
            .create((PEER, &mut peers), (PARENT, &mut parent))
            .expect("native probe stderr");
        assert_eq!(streams.write(&peers, PEER, input, b"input"), Ok(5));
        Self {
            streams,
            parent,
            peers,
            stdio: [stdin, stdout, stderr],
            peer_ends: [input, output, error],
        }
    }

    fn request(&self) -> spawn::Request<'static> {
        spawn::Request {
            executable: EXECUTABLE,
            arguments: &[b"wc", b"", b"two words"],
            environment: Some(&[b"LANG=C"]),
            directory: DIRECTORY,
            stdio: self.stdio,
            budget: LIMIT,
        }
    }

    fn context(&mut self, bytes: &'static [u8]) -> spawn::Context<'_, 'static, 8, 3, 8> {
        spawn::Context {
            streams: &mut self.streams,
            parent: (PARENT, &mut self.parent),
            child_owner: CHILD,
            executable: spawn::Executable {
                handle: EXECUTABLE,
                abi: genos_abi::USER_ABI_VERSION,
                layout: genos_abi::USER_IMAGE_LAYOUT_VERSION,
                bytes,
            },
            directory: spawn::WorkingDirectory {
                handle: DIRECTORY,
                scope: DirectoryScope::new(FixedText::from_str("/USER"))
                    .expect("native probe directory"),
            },
            ceiling: LIMIT,
        }
    }

    fn check_restored_and_close(&mut self) {
        assert_eq!(self.parent.len(), 5);
        assert_eq!(self.peers.len(), 3);
        assert_eq!(self.streams.live_streams(), 3);
        assert!(self.parent.allows(EXECUTABLE, HandleKind::Executable, 1));
        assert!(self
            .parent
            .allows(DIRECTORY, HandleKind::File, USER_FILE_RIGHT_READ));
        let mut input = [0; 8];
        assert_eq!(
            self.streams
                .read(&self.parent, PARENT, self.stdio[0], &mut input),
            Ok(5)
        );
        assert_eq!(&input[..5], b"input");
        for handle in &self.stdio[1..] {
            assert_eq!(
                self.streams.write(&self.parent, PARENT, *handle, b""),
                Ok(0)
            );
        }
        self.streams.close_owner(&mut self.parent, PARENT);
        self.streams.close_owner(&mut self.peers, PEER);
        assert_eq!(self.parent.len(), 2);
        assert_eq!(self.peers.len(), 0);
        assert_eq!(self.streams.live_streams(), 0);
    }
}

fn check_baseline(frames: u64, active: u8) {
    if memory::allocated_frames() != frames || active_process_count() != active {
        fail("NATIVE_SPAWN_PHYSICAL_LEAKED");
    }
}

pub fn run() {
    let enabled = arch::interrupts_enabled();
    arch::disable_interrupts();
    let frames = memory::allocated_frames();
    let active = active_process_count();
    let bytes = PROGRAM_STORAGE
        .get()
        .and_then(|storage| kernel::stored_program::find(storage, "wc").ok())
        .and_then(|envelope| kernel::stored_program::admit(envelope).ok())
        .unwrap_or_else(|| fail("NATIVE_SPAWN_PHYSICAL_IMAGE_MISSING"));

    for invalid in 0..4 {
        let mut fixture = Fixture::new();
        let mut request = fixture.request();
        match invalid {
            0 => request.executable = 99,
            1 => request.budget.mapped_pages = 0,
            2 => request.environment = Some(&[b"LANG=C", b"LAST=bad\0"]),
            _ => request.stdio[2] = request.stdio[1],
        }
        #[cfg(feature = "memory-test-faults")]
        memory::fail_after(Some(0));
        let mut called = false;
        let result = fixture.context(bytes).construct::<_, _, 8>(
            &request,
            PrivateProcess::new(),
            |plan, guard| {
                called = true;
                guard.build(200, 0, &plan.image)
            },
        );
        let expected = matches!(
            (invalid, &result),
            (0, Err(spawn::Error::Authority))
                | (1, Err(spawn::Error::Budget))
                | (2, Err(spawn::Error::Strings))
                | (3, Err(spawn::Error::Stream(_)))
        );
        drop(result);
        #[cfg(feature = "memory-test-faults")]
        memory::fail_after(None);
        assert!(expected && !called, "native probe preflight");
        fixture.check_restored_and_close();
        check_baseline(frames, active);
    }

    #[cfg(feature = "memory-test-faults")]
    {
        let mut allocation_points = None;
        for cutoff in 0..=16 {
            let mut fixture = Fixture::new();
            let request = fixture.request();
            memory::fail_after(Some(cutoff));
            let result = fixture.context(bytes).construct::<_, _, 8>(
                &request,
                PrivateProcess::new(),
                |plan, guard| guard.build(200, 0, &plan.image),
            );
            memory::fail_after(None);
            let built = result.is_ok();
            if built {
                assert_eq!(active_process_count(), active + 1);
            } else {
                assert!(matches!(result, Err(spawn::Error::Construction(_))));
            }
            // Includes successful construction followed by unpublished rollback.
            drop(result);
            fixture.check_restored_and_close();
            check_baseline(frames, active);
            if built {
                allocation_points = Some(cutoff);
                break;
            }
        }
        assert_eq!(allocation_points, Some(10));
        crate::serial::trace::println(
            "NATIVE_SPAWN_PHYSICAL_ROLLBACK allocation_points=10 frames_unchanged=true",
        );
    }

    // A complete address space must still be private when startup copy fails.
    {
        let mut fixture = Fixture::new();
        let request = fixture.request();
        let result = fixture.context(bytes).construct::<_, _, 8>(
            &request,
            PrivateProcess::new(),
            |plan, guard| {
                guard.build(200, 0, &plan.image)?;
                let process = guard.process.as_ref().expect("native probe built process");
                assert!(!paging::copy_to_user(
                    process.space,
                    paging::USER_STACK_GUARD,
                    b"x"
                ));
                Err(ProcessBuildError::InvalidLayout)
            },
        );
        assert!(matches!(
            result,
            Err(spawn::Error::Construction(ProcessBuildError::InvalidLayout))
        ));
        drop(result);
        fixture.check_restored_and_close();
        check_baseline(frames, active);
    }
    // Dropping a successfully built unpublished bundle restores all authority.
    {
        let mut fixture = Fixture::new();
        let request = fixture.request();
        let pending = fixture
            .context(bytes)
            .construct::<_, _, 8>(&request, PrivateProcess::new(), |plan, guard| {
                guard.build(200, 0, &plan.image)
            })
            .unwrap_or_else(|_| fail("NATIVE_SPAWN_PHYSICAL_PRIVATE_FAILED"));
        assert_eq!(active_process_count(), active + 1);
        drop(pending);
        fixture.check_restored_and_close();
        check_baseline(frames, active);
    }

    for _ in 0..32 {
        let mut fixture = Fixture::new();
        let request = fixture.request();
        let pending = fixture
            .context(bytes)
            .construct::<_, _, 8>(&request, PrivateProcess::new(), |plan, guard| {
                guard.build(200, 0, &plan.image)
            })
            .unwrap_or_else(|_| fail("NATIVE_SPAWN_PHYSICAL_BUILD_FAILED"));
        // Publication transfers a private bundle here, never a scheduler task.
        let child = pending.publish();
        assert_eq!(active_process_count(), active + 1);
        assert!(child.resources().process.is_some());
        assert_eq!(child.registry().len(), 3);
        assert_eq!(fixture.parent.len(), 2);
        let mut input = [0; 8];
        assert_eq!(
            fixture
                .streams
                .read(child.registry(), CHILD, request.stdio[0], &mut input),
            Ok(5)
        );
        assert_eq!(&input[..5], b"input");
        for handle in &request.stdio[1..] {
            assert_eq!(
                fixture
                    .streams
                    .write(child.registry(), CHILD, *handle, b"exact"),
                Ok(5)
            );
        }
        child.close(&mut fixture.streams);
        check_baseline(frames, active);
        for handle in &fixture.peer_ends[1..] {
            let mut output = [0; 8];
            assert_eq!(
                fixture
                    .streams
                    .read(&fixture.peers, PEER, *handle, &mut output),
                Ok(5)
            );
            assert_eq!(&output[..5], b"exact");
            assert_eq!(
                fixture
                    .streams
                    .read(&fixture.peers, PEER, *handle, &mut output),
                Ok(0)
            );
        }
        assert_eq!(
            fixture
                .streams
                .write(&fixture.peers, PEER, fixture.peer_ends[0], b"x"),
            Err(kernel::stream::StreamError::BrokenPeer)
        );
        fixture.streams.close_owner(&mut fixture.peers, PEER);
        assert_eq!(fixture.streams.live_streams(), 0);
        assert_eq!(fixture.parent.len(), 2);
        assert_eq!(fixture.peers.len(), 0);
    }
    check_baseline(frames, active);
    crate::serial::trace::println(
        "NATIVE_SPAWN_PHYSICAL_READY cycles=32 rejected=4 restored=true frames_unchanged=true",
    );
    #[cfg(feature = "memory-test-faults")]
    super::spawn_runtime_probe::run();
    if enabled {
        arch::enable_interrupts();
    }
}
