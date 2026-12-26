//! Fixed local profiles. These select syscall/namespace authority, not an
//! authenticated user identity. The developer console remains trusted.
use genos_abi::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    Basic,
    Output,
    Console,
    ArgumentReader,
    NoteWriter,
    Input,
    Coordination,
    Pipeline,
    ScopedReader,
    ScopedWriter,
    /// Stored image declaring UDP6: terminal output and one narrow DNS client.
    Resolver,
    /// Stored image declaring NATIVE_LISTENER: output and inbound TCP only.
    StreamListener,
    /// Fixed kernel service: only explicitly granted endpoint handles.
    EndpointService,
}

impl Profile {
    /// Closed mapping from a stored image's declared features. Ambiguous or
    /// absent network declarations receive no socket authority.
    pub const fn for_stored_image(features: u64) -> Self {
        match features & (USER_FEATURE_UDP6 | USER_FEATURE_NATIVE_LISTENER) {
            USER_FEATURE_UDP6 => Self::Resolver,
            USER_FEATURE_NATIVE_LISTENER => Self::StreamListener,
            _ => Self::ArgumentReader,
        }
    }

    pub const fn allows_socket_protocol(self, protocol: u64) -> bool {
        match self {
            Self::Console => true,
            Self::Resolver => protocol == USER_SOCKET_PROTOCOL_UDP6,
            Self::StreamListener => protocol == USER_SOCKET_PROTOCOL_TCP_STREAM,
            _ => false,
        }
    }

    /// Native utilities may reopen only the supplied path in the fixed
    /// launch cwd. Match before navigation to avoid probing other parents.
    pub fn allows_path(self, input: &str, grant: Option<&str>) -> bool {
        match self {
            Self::ArgumentReader => {
                grant.is_some_and(|path| crate::path_policy::paths_equal(path, input))
            }
            Self::NoteWriter => crate::path_policy::paths_equal(input, "/USER/APP.TXT"),
            Self::Console | Self::ScopedReader | Self::ScopedWriter => true,
            _ => false,
        }
    }

    pub const fn allows_syscall(self, number: u64) -> bool {
        let basic = matches!(
            number,
            USER_SYSCALL_PING
                | USER_SYSCALL_ABI_VERSION
                | USER_SYSCALL_EXIT
                | USER_SYSCALL_YIELD
                | USER_SYSCALL_REPORT
                | USER_SYSCALL_SLEEP
                | USER_SYSCALL_SYSTEM_INFO
                | USER_SYSCALL_CHECK_COMPATIBILITY
        );
        let output = basic || number == USER_SYSCALL_WRITE;
        match self {
            Self::Basic => basic,
            Self::Output => {
                output || matches!(number, USER_SYSCALL_HEAP_MAP | USER_SYSCALL_HEAP_UNMAP)
            }
            Self::Console => matches!(
                number,
                USER_SYSCALL_PING
                    | USER_SYSCALL_ABI_VERSION
                    | USER_SYSCALL_EXIT
                    | USER_SYSCALL_YIELD
                    | USER_SYSCALL_REPORT
                    | USER_SYSCALL_WRITE
                    | USER_SYSCALL_SLEEP
                    | USER_SYSCALL_SYSTEM_INFO
                    | USER_SYSCALL_READ_FILE
                    | USER_SYSCALL_OPEN_FILE
                    | USER_SYSCALL_READ_HANDLE
                    | USER_SYSCALL_STAT_HANDLE
                    | USER_SYSCALL_CLOSE_HANDLE
                    | USER_SYSCALL_OPEN_FILE_WITH_RIGHTS
                    | USER_SYSCALL_WRITE_HANDLE
                    | USER_SYSCALL_WAIT_INPUT
                    | USER_SYSCALL_SEND_ENDPOINT
                    | USER_SYSCALL_CLOSE_ENDPOINT
                    | USER_SYSCALL_CONSOLE_WRITE
                    | USER_SYSCALL_CONSOLE_SET_INPUT
                    | USER_SYSCALL_CONSOLE_CLEAR
                    | USER_SYSCALL_READ_DIRECTORY
                    | USER_SYSCALL_TRUNCATE_HANDLE
                    | USER_SYSCALL_PROCESS_LAUNCH
                    | USER_SYSCALL_PROCESS_STATUS
                    | USER_SYSCALL_PROCESS_KILL
                    | USER_SYSCALL_PROCESS_REAP
                    | USER_SYSCALL_CREATE_DIRECTORY
                    | USER_SYSCALL_REMOVE_PATH
                    | USER_SYSCALL_NETWORK_CONFIG
                    | USER_SYSCALL_UDP_EXCHANGE
                    | USER_SYSCALL_TCP_EXCHANGE
                    | USER_SYSCALL_SOCKET_OPEN
                    | USER_SYSCALL_SOCKET_CONNECT
                    | USER_SYSCALL_SOCKET_CONNECT6
                    | USER_SYSCALL_SOCKET_SEND
                    | USER_SYSCALL_SOCKET_RECEIVE
                    | USER_SYSCALL_SOCKET_STATUS
                    | USER_SYSCALL_SOCKET_SHUTDOWN
                    | USER_SYSCALL_SOCKET_CLOSE
                    | USER_SYSCALL_SOCKET_BIND
                    | USER_SYSCALL_SOCKET_LISTEN
                    | USER_SYSCALL_SOCKET_ACCEPT
                    | USER_SYSCALL_SOCKET_WAIT
                    | USER_SYSCALL_SET_WORKING_DIRECTORY
                    | USER_SYSCALL_WORKING_DIRECTORY
                    | USER_SYSCALL_CHECK_COMPATIBILITY
                    | USER_SYSCALL_HEAP_MAP
                    | USER_SYSCALL_HEAP_UNMAP
                    | USER_SYSCALL_EXECUTABLE_OPEN
                    | USER_SYSCALL_NATIVE_SPAWN
                    | USER_SYSCALL_STREAM_CREATE
                    | USER_SYSCALL_STREAM_READ
                    | USER_SYSCALL_STREAM_WRITE
                    | USER_SYSCALL_STREAM_WAIT
                    | USER_SYSCALL_STREAM_CANCEL
                    | USER_SYSCALL_STREAM_GRANT
                    | USER_SYSCALL_FILE_TOOL
                    | USER_SYSCALL_SPAWN_GRANTED
                    | USER_SYSCALL_SPAWN_EXPLICIT
                    | USER_SYSCALL_PIPELINE_SPAWN
                    | USER_SYSCALL_CONSOLE_INTERRUPT
                    | USER_SYSCALL_POWER
                    | USER_SYSCALL_CONSOLE_MODE
                    | USER_SYSCALL_PROCESS_QUOTA
                    | USER_SYSCALL_UPTIME
                    | USER_SYSCALL_DNS_ID
                    | USER_SYSCALL_PROCESS_PAUSE
            ),
            Self::Coordination => {
                output
                    || matches!(
                        number,
                        USER_SYSCALL_WAIT_CHILD
                            | USER_SYSCALL_CREATE_ENDPOINT
                            | USER_SYSCALL_CONNECT_ENDPOINT
                            | USER_SYSCALL_SEND_ENDPOINT
                            | USER_SYSCALL_RECEIVE_ENDPOINT
                            | USER_SYSCALL_CLOSE_ENDPOINT
                    )
            }
            Self::Input => output || number == USER_SYSCALL_WAIT_INPUT,
            Self::Pipeline => {
                basic
                    || matches!(
                        number,
                        USER_SYSCALL_STREAM_READ
                            | USER_SYSCALL_STREAM_WRITE
                            | USER_SYSCALL_STREAM_WAIT
                            | USER_SYSCALL_CLOSE_HANDLE
                            // No ambient console authority: the manager denies
                            // both unless the armed shell enrolled this exact
                            // child as a foreground member.
                            | USER_SYSCALL_WAIT_INPUT
                            | USER_SYSCALL_CONSOLE_MODE
                    )
            }
            Self::ArgumentReader | Self::NoteWriter => {
                output
                    || matches!(
                        number,
                        USER_SYSCALL_OPEN_FILE
                            | USER_SYSCALL_OPEN_FILE_WITH_RIGHTS
                            | USER_SYSCALL_READ_HANDLE
                            | USER_SYSCALL_STAT_HANDLE
                            | USER_SYSCALL_CLOSE_HANDLE
                    )
                    || (matches!(self, Self::NoteWriter) && number == USER_SYSCALL_WRITE_HANDLE)
            }
            Self::Resolver => {
                output
                    || matches!(
                        number,
                        USER_SYSCALL_DNS_ID
                            | USER_SYSCALL_SOCKET_OPEN
                            | USER_SYSCALL_SOCKET_CONNECT6
                            | USER_SYSCALL_SOCKET_SEND
                            | USER_SYSCALL_SOCKET_WAIT
                            | USER_SYSCALL_SOCKET_RECEIVE
                            | USER_SYSCALL_SOCKET_CLOSE
                    )
            }
            Self::StreamListener => {
                output
                    || matches!(
                        number,
                        USER_SYSCALL_SOCKET_OPEN
                            | USER_SYSCALL_SOCKET_BIND
                            | USER_SYSCALL_SOCKET_LISTEN
                            | USER_SYSCALL_SOCKET_ACCEPT
                            | USER_SYSCALL_SOCKET_SEND
                            | USER_SYSCALL_SOCKET_WAIT
                            | USER_SYSCALL_SOCKET_RECEIVE
                            | USER_SYSCALL_SOCKET_STATUS
                            | USER_SYSCALL_SOCKET_CLOSE
                    )
            }
            Self::EndpointService => matches!(
                number,
                USER_SYSCALL_PING
                    | USER_SYSCALL_ABI_VERSION
                    | USER_SYSCALL_EXIT
                    | USER_SYSCALL_YIELD
                    | USER_SYSCALL_REPORT
                    | USER_SYSCALL_SLEEP
                    | USER_SYSCALL_SYSTEM_INFO
                    | USER_SYSCALL_CHECK_COMPATIBILITY
                    | USER_SYSCALL_SEND_ENDPOINT
                    | USER_SYSCALL_RECEIVE_ENDPOINT
                    | USER_SYSCALL_CLOSE_ENDPOINT
            ),
            Self::ScopedWriter => {
                Self::ScopedReader.allows_syscall(number)
                    || matches!(
                        number,
                        USER_SYSCALL_WRITE_HANDLE
                            | USER_SYSCALL_TRUNCATE_HANDLE
                            | USER_SYSCALL_CREATE_DIRECTORY
                            | USER_SYSCALL_REMOVE_PATH
                    )
            }
            Self::ScopedReader => matches!(
                number,
                USER_SYSCALL_PING
                    | USER_SYSCALL_ABI_VERSION
                    | USER_SYSCALL_EXIT
                    | USER_SYSCALL_YIELD
                    | USER_SYSCALL_REPORT
                    | USER_SYSCALL_SLEEP
                    | USER_SYSCALL_SYSTEM_INFO
                    | USER_SYSCALL_READ_FILE
                    | USER_SYSCALL_OPEN_FILE
                    | USER_SYSCALL_READ_HANDLE
                    | USER_SYSCALL_STAT_HANDLE
                    | USER_SYSCALL_CLOSE_HANDLE
                    | USER_SYSCALL_OPEN_FILE_WITH_RIGHTS
                    | USER_SYSCALL_READ_DIRECTORY
                    | USER_SYSCALL_SET_WORKING_DIRECTORY
                    | USER_SYSCALL_WORKING_DIRECTORY
                    | USER_SYSCALL_CHECK_COMPATIBILITY
                    | USER_SYSCALL_HEAP_MAP
                    | USER_SYSCALL_HEAP_UNMAP
                    | USER_SYSCALL_STREAM_CREATE
                    | USER_SYSCALL_STREAM_READ
                    | USER_SYSCALL_STREAM_WRITE
                    | USER_SYSCALL_STREAM_WAIT
                    | USER_SYSCALL_STREAM_CANCEL
            ),
        }
    }

    pub const fn allows_file_rights(self, rights: u64) -> bool {
        rights != 0
            && rights & !USER_FILE_RIGHTS_MASK == 0
            && match self {
                Self::Console | Self::ScopedWriter => true,
                Self::NoteWriter => rights & USER_FILE_RIGHT_MANAGE == 0,
                Self::ArgumentReader | Self::ScopedReader => rights == USER_FILE_RIGHT_READ,
                _ => false,
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_allows_only_lifecycle_metadata_and_granted_endpoints() {
        let allowed = [0, 1, 2, 3, 4, 6, 10, 21, 22, 23, 51];
        for number in 0..=255 {
            assert_eq!(
                Profile::EndpointService.allows_syscall(number),
                allowed.contains(&number),
                "call {number}"
            );
        }
        assert!(!Profile::EndpointService.allows_syscall(u64::MAX));
        for rights in 0..=USER_FILE_RIGHTS_MASK + 1 {
            assert!(!Profile::EndpointService.allows_file_rights(rights));
        }
        assert!(!Profile::EndpointService.allows_file_rights(u64::MAX));
    }

    #[test]
    fn reader_denies_ambient_authority_mutation_and_unknown_calls() {
        let reader = Profile::ScopedReader;
        for number in [
            USER_SYSCALL_WRITE,
            USER_SYSCALL_SEND,
            USER_SYSCALL_RECEIVE,
            USER_SYSCALL_WAIT_INPUT,
            USER_SYSCALL_CREATE_ENDPOINT,
            USER_SYSCALL_CONNECT_ENDPOINT,
            USER_SYSCALL_CONSOLE_WRITE,
            USER_SYSCALL_WRITE_HANDLE,
            USER_SYSCALL_TRUNCATE_HANDLE,
            USER_SYSCALL_CREATE_DIRECTORY,
            USER_SYSCALL_REMOVE_PATH,
            USER_SYSCALL_FILE_TOOL,
            USER_SYSCALL_UDP_EXCHANGE,
            USER_SYSCALL_TCP_EXCHANGE,
            USER_SYSCALL_SOCKET_OPEN,
            USER_SYSCALL_EXECUTABLE_OPEN,
            USER_SYSCALL_NATIVE_SPAWN,
            USER_SYSCALL_SPAWN_EXPLICIT,
            USER_SYSCALL_STREAM_GRANT,
            USER_SYSCALL_POWER,
            USER_SYSCALL_PROCESS_QUOTA,
            USER_SYSCALL_UPTIME,
            USER_SYSCALL_PROCESS_PAUSE,
            69,
            u64::MAX,
        ] {
            assert!(!reader.allows_syscall(number), "call {number}");
        }
        for number in [
            USER_SYSCALL_READ_FILE,
            USER_SYSCALL_OPEN_FILE_WITH_RIGHTS,
            USER_SYSCALL_READ_DIRECTORY,
            USER_SYSCALL_STREAM_READ,
            USER_SYSCALL_STREAM_WRITE,
            USER_SYSCALL_HEAP_MAP,
            USER_SYSCALL_EXIT,
        ] {
            assert!(reader.allows_syscall(number));
        }
    }

    #[test]
    fn read_grant_cannot_amplify_directory_rights() {
        for rights in 0..=USER_FILE_RIGHTS_MASK + 1 {
            assert_eq!(
                Profile::ScopedReader.allows_file_rights(rights),
                rights == USER_FILE_RIGHT_READ
            );
        }
        assert!(!Profile::ScopedReader.allows_file_rights(u64::MAX));
        let developer = Profile::Console;
        assert!(developer.allows_file_rights(USER_FILE_RIGHT_READ | USER_FILE_RIGHT_MANAGE));
        assert!(developer.allows_syscall(USER_SYSCALL_FILE_TOOL));
    }

    #[test]
    fn stored_image_features_select_only_declared_network_authority() {
        let (udp6, tcp) = (USER_FEATURE_UDP6, USER_FEATURE_NATIVE_LISTENER);
        let resolver = Profile::for_stored_image(udp6 | USER_FEATURE_DNS_ID);
        let listener = Profile::for_stored_image(tcp);
        assert_eq!(resolver, Profile::Resolver);
        assert_eq!(listener, Profile::StreamListener);
        for features in [0, USER_FEATURES & !(udp6 | tcp), udp6 | tcp, USER_FEATURES] {
            assert_eq!(Profile::for_stored_image(features), Profile::ArgumentReader);
        }
        for protocol in 0..=255 {
            assert_eq!(resolver.allows_socket_protocol(protocol), protocol == 6);
            assert_eq!(
                listener.allows_socket_protocol(protocol),
                protocol == USER_SOCKET_PROTOCOL_TCP_STREAM
            );
            assert!(!Profile::ArgumentReader.allows_socket_protocol(protocol));
            assert!(!Profile::Pipeline.allows_socket_protocol(protocol));
        }
        for profile in [resolver, listener] {
            assert!(!profile.allows_path("README", Some("README")));
            assert!(!profile.allows_file_rights(USER_FILE_RIGHT_READ));
        }
    }

    #[test]
    fn fixed_launch_grants_are_closed() {
        for number in 0..=255 {
            assert_eq!(
                Profile::ArgumentReader.allows_syscall(number),
                [0, 1, 2, 3, 4, 5, 6, 10, 12, 13, 14, 15, 16, 51].contains(&number)
            );
            assert_eq!(
                Profile::Pipeline.allows_syscall(number),
                [0, 1, 2, 3, 4, 6, 10, 15, 18, 51, 57, 58, 59, 67].contains(&number)
            );
            for profile in [
                Profile::Basic,
                Profile::Output,
                Profile::Input,
                Profile::NoteWriter,
                Profile::Coordination,
                Profile::Console,
            ] {
                if number > 73 {
                    assert!(!profile.allows_syscall(number));
                }
                if profile != Profile::Console && (35..=48).contains(&number) {
                    assert!(!profile.allows_syscall(number));
                }
            }
        }
        // Stored network programs hold exactly their declared socket calls.
        for number in 0..=255 {
            assert_eq!(
                Profile::Resolver.allows_syscall(number),
                [0, 1, 2, 3, 4, 5, 6, 10, 38, 40, 41, 44, 48, 51, 72, 73].contains(&number),
                "resolver call {number}"
            );
            assert_eq!(
                Profile::StreamListener.allows_syscall(number),
                [0, 1, 2, 3, 4, 5, 6, 10, 38, 40, 41, 42, 44, 45, 46, 47, 48, 51].contains(&number),
                "listener call {number}"
            );
        }
        let app = Profile::ArgumentReader;
        assert!(app.allows_path("readme", Some("README")));
        assert!(!app.allows_path("../README", Some("README")));
        assert!(!app.allows_path("README", None));
        assert!(!app.allows_file_rights(USER_FILE_RIGHT_WRITE));
        assert!(Profile::NoteWriter.allows_path("/user/app.txt", None));
        assert!(!Profile::NoteWriter.allows_path("/user/other", None));
    }
}

/// The reserved console session lives only while both original handles
/// remain registered in that exact process incarnation.
pub fn console_session<const N: usize>(
    live: crate::process_handle::ProcessKey,
    presented: crate::process_handle::ProcessKey,
    registry: &crate::capability::HandleTable<N>,
    console: u64,
    lifecycle: u64,
) -> bool {
    use crate::capability::HandleKind;
    live == presented
        && live.slot == 0
        && live.incarnation != 0
        && registry.allows(console, HandleKind::Console, 1)
        && registry.allows(lifecycle, HandleKind::Lifecycle, 1)
}

/// Lifetime admission counters. Only process construction replenishes them.
/// Charge successful sends and compatibility attempts (timeouts can transmit).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Egress {
    operations: usize,
    bytes: usize,
}

impl Egress {
    pub fn admit(self, profile: Profile, bytes: usize) -> Option<Self> {
        let (operations, data) = match profile {
            Profile::Console => (65536, 16 << 20),
            // One lookup needs one connect and one query.
            Profile::Resolver => (8, 1024),
            Profile::StreamListener => (64, 4096),
            _ => return None,
        };
        let next = Self {
            operations: self.operations.checked_add(1)?,
            bytes: self.bytes.checked_add(bytes)?,
        };
        (next.operations <= operations && next.bytes <= data).then_some(next)
    }
}

/// Cumulative write and creation admission across /USER and /TMP. Unlink
/// cannot mint new credit. Existing data remains under global volume limits.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Storage {
    bytes: usize,
    names: usize,
}

impl Storage {
    pub fn admit(self, profile: Profile, bytes: usize, create: bool) -> Option<Self> {
        let (data, names) = match profile {
            Profile::Console => (64 << 20, 16384),
            Profile::ScopedWriter => (256 << 10, 8),
            Profile::NoteWriter => (8192, 1),
            _ => return None,
        };
        let next = Self {
            bytes: self.bytes.checked_add(bytes)?,
            names: self.names.checked_add(usize::from(create))?,
        };
        (next.bytes <= data && next.names <= names).then_some(next)
    }

    pub fn command(
        self,
        profile: Profile,
        command: crate::file_tool_command::Command,
        scope: crate::path_policy::DirectoryScope,
        size: impl Fn(&str) -> Option<usize>,
    ) -> Option<Self> {
        let effect = command.resolve(scope, |_| true).ok()?;
        let bytes = match command.operation {
            USER_FILE_TOOL_COPY => size(effect.source.as_str())?,
            USER_FILE_TOOL_MOVE | USER_FILE_TOOL_DELETE => 0,
            USER_FILE_TOOL_REPLACE => command.argument.len(),
            USER_FILE_TOOL_APPEND => command.argument.len() + 2,
            _ => return None,
        };
        self.admit(
            profile,
            bytes,
            command.operation == USER_FILE_TOOL_COPY && size(effect.target.as_str()).is_none(),
        )
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;
    use crate::{console_text::FixedText, file_tool_command::Command, path_policy::DirectoryScope};

    #[test]
    fn session_requires_exact_console_and_both_live_handles() {
        use crate::{
            capability::{HandleKind, HandleTable},
            process_handle::ProcessKey,
        };
        let mut table = HandleTable::<2>::new();
        let key = ProcessKey {
            slot: 0,
            incarnation: 3,
        };
        assert!(table.register(2, HandleKind::Lifecycle, 1));
        assert!(!console_session(key, key, &table, 1, 2));
        assert!(table.register(1, HandleKind::Console, 1));
        assert!(console_session(key, key, &table, 1, 2));
        assert!(!console_session(key, key, &table, 2, 1));
        assert!(!console_session(
            key,
            ProcessKey {
                slot: 0,
                incarnation: 2
            },
            &table,
            1,
            2
        ));
        assert!(!table.register(3, HandleKind::Console, 1));
        assert!(table.unregister(2, HandleKind::Lifecycle));
        assert!(!console_session(key, key, &table, 1, 2));
        table.clear();
        assert!(!console_session(key, key, &table, 1, 2));
    }

    #[test]
    fn egress_is_per_owner_and_denies_both_exhaustion_modes() {
        let first = Egress::default();
        assert_eq!(first.admit(Profile::ScopedWriter, 0), None);
        let full = first.admit(Profile::Console, 16 << 20).unwrap();
        assert!(full.admit(Profile::Console, 1).is_none());
        assert!(full.admit(Profile::Console, usize::MAX).is_none());
        let mut tiny = first;
        for _ in 0..65536 {
            tiny = tiny.admit(Profile::Console, 0).unwrap();
        }
        assert!(tiny.admit(Profile::Console, 0).is_none());
        assert!(Egress::default().admit(Profile::Console, 1).is_some());
        for (profile, operations, bytes) in [
            (Profile::Resolver, 8, 1024),
            (Profile::StreamListener, 64, 4096),
        ] {
            assert!(first.admit(profile, bytes).is_some());
            assert!(first.admit(profile, bytes + 1).is_none());
            let mut used = first;
            for _ in 0..operations {
                used = used.admit(profile, 0).unwrap();
            }
            assert!(used.admit(profile, 0).is_none());
        }
    }

    #[test]
    fn writer_data_and_namespace_denials_are_atomic() {
        let mut used = Storage::default();
        let p = Profile::ScopedWriter;
        assert!(used.admit(Profile::ScopedReader, 1, true).is_none());
        for _ in 0..8 {
            used = used.admit(p, 1, true).unwrap();
        }
        assert!(used.admit(p, 1, true).is_none());
        let full = used.admit(p, (256 << 10) - 8, false).unwrap();
        assert!(full.admit(p, 1, false).is_none());
        assert!(full.admit(p, usize::MAX, false).is_none());
        assert!(Storage::default().admit(p, 1, true).is_some());
        assert!(p.allows_syscall(USER_SYSCALL_WRITE_HANDLE));
        assert!(!p.allows_syscall(USER_SYSCALL_FILE_TOOL));
        let scope = DirectoryScope::new(FixedText::from_str("/USER/A")).unwrap();
        for path in ["/USER/AB/f", "../f", "/TMP/f", "sub/../../f"] {
            assert!(scope.resolve(path, |_| true).is_none());
        }
        assert_eq!(
            scope.resolve("file", |_| true).unwrap().as_str(),
            "/USER/A/file"
        );
    }

    #[test]
    fn copy_must_fit_both_budgets_before_mutation() {
        let scope = DirectoryScope::new(FixedText::from_str("/")).unwrap();
        let copy = Command::from_bytes(USER_FILE_TOOL_COPY, b"/TMP/A", b"/USER/B", 0).unwrap();
        let p = Profile::Console;
        let used = Storage {
            bytes: (64 << 20) - 1,
            names: 16384,
        };
        assert!(used.command(p, copy, scope, |_| Some(2)).is_none());
        assert!(used
            .command(p, copy, scope, |path| (path == "/TMP/A").then_some(1))
            .is_none());
        assert!(used.command(p, copy, scope, |_| Some(1)).is_some());
    }
}
