//! Fixed local profiles. These select syscall/namespace authority, not an
//! authenticated user identity. The developer console remains trusted.
use genos_abi::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    Developer,
    ScopedReader,
    /// Fixed kernel service: only explicitly granted endpoint handles.
    EndpointService,
}

impl Profile {
    pub const fn for_explicit_spawn(explicit: bool) -> Self {
        if explicit {
            Self::ScopedReader
        } else {
            Self::Developer
        }
    }

    /// Explicit children receive READ directory authority and three streams.
    /// New syscall numbers require a deliberate profile decision.
    pub const fn allows_syscall(self, number: u64) -> bool {
        match self {
            Self::Developer => true,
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
                Self::Developer => true,
                Self::ScopedReader => rights == USER_FILE_RIGHT_READ,
                Self::EndpointService => false,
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
        let reader = Profile::for_explicit_spawn(true);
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
        let developer = Profile::for_explicit_spawn(false);
        assert!(developer.allows_file_rights(USER_FILE_RIGHT_READ | USER_FILE_RIGHT_MANAGE));
        assert!(developer.allows_syscall(USER_SYSCALL_FILE_TOOL));
    }
}
