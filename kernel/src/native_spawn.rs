//! Bounded capability-explicit launch admission and private construction.
//!
//! This is a kernel component, not a syscall or scheduler. A trusted resolver
//! binds executable/directory metadata to live handles. A backend owns all its
//! intermediate resources in a private Drop guard, and must not publish it.
use crate::{
    capability::{HandleKind, HandleTable},
    native_image::{self, Plan as ImagePlan},
    path_policy::DirectoryScope,
    stream::{StreamError, StreamPool},
};

pub const STRING_CAPACITY: usize = 8;
pub const STARTUP_BYTES: usize = 512;
pub const RIGHT_EXECUTE: u64 = 1;

/// Immutable object metadata supplied by a kernel resolver, never by userspace.
/// The resolver must bind this exact source and version to `handle` for the
/// duration of construction. Versions are declarations, not ELF authentication.
pub struct Executable<'a> {
    pub handle: u64,
    pub abi: u64,
    pub layout: u64,
    pub bytes: &'a [u8],
}

/// The resolver must verify that this READ file handle denotes a directory and
/// that `scope` is no broader than its authority. No parent scope is inherited.
pub struct WorkingDirectory {
    pub handle: u64,
    pub scope: DirectoryScope,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Budget {
    /// Continuing image, stack and heap leaf-page ceiling; table/owner quotas remain backend work.
    pub mapped_pages: usize,
    pub handles: usize,
    /// Argument/environment payload bytes, including one terminator per string.
    pub startup_bytes: usize,
}

pub struct Request<'a> {
    pub executable: u64,
    pub arguments: &'a [&'a [u8]],
    pub environment: Option<&'a [&'a [u8]]>,
    pub directory: u64,
    /// Exclusive moves: stdin reader, stdout writer, stderr writer. No aliases.
    pub stdio: [u64; 3],
    pub budget: Budget,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Authority,
    UnsupportedAbi,
    Image(native_image::Error),
    Strings,
    Budget,
    Stream(StreamError),
    Construction(E),
}

/// Owned startup bytes; borrowed caller argument buffers cannot outlive admission.
#[derive(Debug)]
pub struct Strings {
    bytes: [u8; STARTUP_BYTES],
    ends: [usize; STRING_CAPACITY * 2],
    count: usize,
    arguments: usize,
    environment: bool,
    len: usize,
}

impl Strings {
    fn copy(request: &Request<'_>) -> Option<Self> {
        let environment = request.environment.unwrap_or(&[]);
        if request.arguments.len() > STRING_CAPACITY || environment.len() > STRING_CAPACITY {
            return None;
        }
        let mut strings = Self {
            bytes: [0; STARTUP_BYTES],
            ends: [0; STRING_CAPACITY * 2],
            count: 0,
            arguments: request.arguments.len(),
            environment: request.environment.is_some(),
            len: 0,
        };
        for (index, value) in request.arguments.iter().chain(environment).enumerate() {
            if value.contains(&0) {
                return None;
            }
            if index >= strings.arguments {
                let equals = value.iter().position(|byte| *byte == b'=')?;
                let key = &value[..equals];
                if key.is_empty()
                    || !key.iter().enumerate().all(|(i, byte)| {
                        byte.is_ascii_alphabetic()
                            || *byte == b'_'
                            || (i > 0 && byte.is_ascii_digit())
                    })
                {
                    return None;
                }
            }
            let end = strings.len.checked_add(value.len())?.checked_add(1)?;
            if end > STARTUP_BYTES {
                return None;
            }
            strings.bytes[strings.len..end - 1].copy_from_slice(value);
            strings.ends[strings.count] = end;
            strings.count += 1;
            strings.len = end;
        }
        Some(strings)
    }

    fn get(&self, index: usize) -> &[u8] {
        let start = if index == 0 { 0 } else { self.ends[index - 1] };
        &self.bytes[start..self.ends[index] - 1]
    }

    pub fn arguments(&self) -> impl ExactSizeIterator<Item = &[u8]> {
        (0..self.arguments).map(|index| self.get(index))
    }

    pub fn environment(&self) -> Option<impl ExactSizeIterator<Item = &[u8]>> {
        self.environment
            .then(|| (self.arguments..self.count).map(|index| self.get(index)))
    }
}

pub struct Plan<'a> {
    pub image: ImagePlan<'a>,
    pub strings: Strings,
    pub directory: DirectoryScope,
    pub stdio: [u64; 3],
    pub budget: Budget,
}

/// Serialized construction context. Owner keys must be fresh immutable process
/// incarnations, with the exact registries used by the stream pool.
pub struct Context<'a, 'image, const N: usize, const P: usize, const B: usize> {
    pub streams: &'a mut StreamPool<P, B>,
    pub parent: (u64, &'a mut HandleTable<N>),
    pub child_owner: u64,
    pub executable: Executable<'image>,
    pub directory: WorkingDirectory,
    pub ceiling: Budget,
}

/// A successfully constructed private child. The process manager must retain
/// this bundle, close its stream authority on every terminal path, then drop the
/// backend resources. Only the three requested stream handles are installed.
#[must_use = "retain the child or close it to release its stream authority"]
pub struct Child<'a, T, const H: usize> {
    plan: Plan<'a>,
    registry: HandleTable<H>,
    owner: u64,
    resources: T,
}

/// An unpublished construction transaction. Dropping it restores all moved
/// authority to the parent and releases backend resources. Parent and stream
/// borrows reserve the rollback slots until publication; child I/O cannot begin.
#[must_use = "publish the private child or drop it to roll back construction"]
pub struct PendingChild<
    'a,
    'image,
    T,
    const N: usize,
    const H: usize,
    const P: usize,
    const B: usize,
> {
    streams: &'a mut StreamPool<P, B>,
    parent: (u64, &'a mut HandleTable<N>),
    child: Option<Child<'image, T, H>>,
}

impl<'image, T, const N: usize, const H: usize, const P: usize, const B: usize>
    PendingChild<'_, 'image, T, N, H, P, B>
{
    /// Registry admission remains fallible until publish. On denial Drop
    /// returns all streams, and the private file table is discarded.
    pub fn install_read(
        &mut self,
        grant: crate::file_handle::ReadGrant,
        files: &mut crate::file_handle::FileHandles,
    ) -> Option<u64> {
        grant.install(files, &mut self.child.as_mut()?.registry)
    }

    /// Transfer lifecycle ownership to the process manager. Only after this
    /// infallible step may it make the child runnable. It must call Child::close
    /// on exit, fault, kill or any later publication failure.
    pub fn publish(mut self) -> Child<'image, T, H> {
        self.child.take().unwrap()
    }
}

impl<T, const N: usize, const H: usize, const P: usize, const B: usize> Drop
    for PendingChild<'_, '_, T, N, H, P, B>
{
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let grants = [
                (child.plan.stdio[0], HandleKind::StreamRead),
                (child.plan.stdio[1], HandleKind::StreamWrite),
                (child.plan.stdio[2], HandleKind::StreamWrite),
            ];
            self.streams
                .move_ends(
                    (child.owner, &mut child.registry),
                    (self.parent.0, self.parent.1),
                    &grants,
                )
                .expect("private child rollback slots must remain reserved");
        }
    }
}

impl<'a, T, const H: usize> Child<'a, T, H> {
    pub fn plan(&self) -> &Plan<'a> {
        &self.plan
    }
    pub fn registry(&self) -> &HandleTable<H> {
        &self.registry
    }
    pub fn owner(&self) -> u64 {
        self.owner
    }
    pub fn resources(&self) -> &T {
        &self.resources
    }
    /// Transfer the complete bundle to the serialized manager, which must close
    /// this registry in the same persistent pool on every terminal path.
    pub fn into_parts(self) -> (Plan<'a>, HandleTable<H>, T) {
        (self.plan, self.registry, self.resources)
    }
    pub fn close<const P: usize, const B: usize>(mut self, streams: &mut StreamPool<P, B>) {
        streams.close_owner(&mut self.registry, self.owner);
        // Backend resources drop only after stream revocation.
    }
}

impl<'a, 'image, const N: usize, const P: usize, const B: usize> Context<'a, 'image, N, P, B> {
    /// Validate everything before invoking `build`. `resources` is an unpublished
    /// Drop guard owning every backend allocation, including partial states. On
    /// any error it drops while parent streams/bytes/waits remain untouched.
    /// `build` must not publish runnable state or grant ambient capabilities.
    /// Successful construction moves all streams in one non-failing commit; only
    /// the returned bundle may subsequently be published by a process manager.
    pub fn construct<T, E, const H: usize>(
        self,
        request: &Request<'_>,
        mut resources: T,
        build: impl FnOnce(&Plan<'image>, &mut T) -> Result<(), E>,
    ) -> Result<PendingChild<'a, 'image, T, N, H, P, B>, Error<E>> {
        if self.parent.0 == 0
            || self.child_owner == 0
            || self.streams.has_owner(self.child_owner)
            || request.executable != self.executable.handle
            || request.directory != self.directory.handle
            || !self
                .parent
                .1
                .allows(request.executable, HandleKind::Executable, RIGHT_EXECUTE)
            || !self.parent.1.allows(
                request.directory,
                HandleKind::File,
                genos_abi::USER_FILE_RIGHT_READ,
            )
        {
            return Err(Error::Authority);
        }
        if self.executable.abi != genos_abi::USER_ABI_VERSION
            || self.executable.layout != genos_abi::USER_IMAGE_LAYOUT_VERSION
        {
            return Err(Error::UnsupportedAbi);
        }
        let image = ImagePlan::parse(self.executable.bytes).map_err(Error::Image)?;
        let strings = Strings::copy(request).ok_or(Error::Strings)?;
        let budget = request.budget;
        if budget.mapped_pages < usize::from(image.page_count()) + native_image::USER_STACK_PAGES
            || budget.mapped_pages > self.ceiling.mapped_pages
            || budget.handles < 3
            || budget.handles > H
            || budget.handles > self.ceiling.handles
            || budget.startup_bytes < strings.len
            || budget.startup_bytes > STARTUP_BYTES
            || budget.startup_bytes > self.ceiling.startup_bytes
        {
            return Err(Error::Budget);
        }
        let mut registry = HandleTable::new();
        assert!(registry.set_limit(budget.handles));
        let grants = [
            (request.stdio[0], HandleKind::StreamRead),
            (request.stdio[1], HandleKind::StreamWrite),
            (request.stdio[2], HandleKind::StreamWrite),
        ];
        self.streams
            .validate_move(
                (self.parent.0, self.parent.1),
                (self.child_owner, &registry),
                &grants,
            )
            .map_err(Error::Stream)?;
        let plan = Plan {
            image,
            strings,
            directory: self.directory.scope,
            stdio: request.stdio,
            budget,
        };
        build(&plan, &mut resources).map_err(Error::Construction)?;
        self.streams
            .move_ends(
                (self.parent.0, &mut *self.parent.1),
                (self.child_owner, &mut registry),
                &grants,
            )
            .map_err(Error::Stream)?;
        let child = Child {
            plan,
            registry,
            owner: self.child_owner,
            resources,
        };
        Ok(PendingChild {
            streams: self.streams,
            parent: self.parent,
            child: Some(child),
        })
    }
}

#[cfg(test)]
#[path = "native_spawn_tests.rs"]
mod tests;
