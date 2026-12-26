//! Private address-space construction and publish-last rollback.
//! Only the coordinator publishes a fully constructed process; destruction first
//! retires the active user root. No process slot or handle is allocated here.
use super::{
    ProcessEvent, UserContext, UserProcess, ACTIVE_PROCESSES, ADDRESS_SPACES, RECLAIMED_FRAMES,
    RECLAIMED_SPACES,
};
use crate::{memory, paging};
use core::sync::atomic::Ordering;
use kernel::{
    console_text::FixedText,
    native_image::{Error as ImageError, Plan as ImagePlan},
};

#[derive(Clone, Copy)]
struct LoadedImage {
    entry: u64,
    data_frame: u64,
    segment_count: u8,
    page_count: u8,
    executable_start: u64,
    executable_end: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ProcessBuildError {
    InvalidElf,
    InvalidLayout,
    Paging,
}

/// Own a fully built but unpublished address space through every fallible
/// startup/authority step. Partial paging construction is rolled back by the
/// builder; once it succeeds this guard owns reclamation until publication.
pub(super) struct PrivateProcess {
    pub(super) process: Option<UserProcess>,
}

impl PrivateProcess {
    pub(super) fn new() -> Self {
        Self { process: None }
    }

    pub(super) fn build(
        &mut self,
        pid: u8,
        token: u64,
        plan: &ImagePlan<'_>,
    ) -> Result<(), ProcessBuildError> {
        assert!(
            self.process.is_none(),
            "private process already constructed"
        );
        self.process = Some(build_process_from_plan(pid, token, plan)?);
        Ok(())
    }

    pub(super) fn publish(mut self) -> UserProcess {
        self.process.take().expect("private process must be built")
    }
}

impl Drop for PrivateProcess {
    fn drop(&mut self) {
        if let Some(process) = self.process.as_mut() {
            reclaim_process(process).expect("private process rollback leaked frames");
        }
    }
}

fn load_elf(
    space: paging::AddressSpace,
    plan: &ImagePlan<'_>,
) -> Result<LoadedImage, ProcessBuildError> {
    let mut data_frame = 0;
    for page in plan.pages() {
        let frame = paging::allocate_zeroed_frame(space).map_err(|_| ProcessBuildError::Paging)?;
        if !page.file_bytes().is_empty() {
            // SAFETY: the complete immutable plan bounds this source slice to
            // one page. This newly zeroed frame is exclusively owned by the
            // inactive address space and has no published mapping, user, Rust
            // reference or device alias. Copy precedes mapping publication.
            // A later failure frees this leaf or destroys the partial root.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    page.file_bytes().as_ptr(),
                    frame.address() as *mut u8,
                    page.file_bytes().len(),
                );
            }
        }
        if paging::map_user_page(
            space,
            page.address(),
            frame,
            page.writable(),
            page.executable(),
        )
        .is_err()
        {
            // SAFETY: mapping failed before publishing this new image-page
            // grant. The constructor is its sole owner and has no live user.
            assert!(
                unsafe { memory::free_frame(frame) },
                "failed ELF map retained frame"
            );
            return Err(ProcessBuildError::Paging);
        }
        if page.process_data() {
            data_frame = frame.address();
        }
    }
    if data_frame == 0 || paging::translate(space, paging::USER_DATA) != Some(data_frame) {
        return Err(ProcessBuildError::InvalidLayout);
    }
    Ok(LoadedImage {
        entry: plan.entry(),
        data_frame,
        segment_count: plan.segment_count(),
        page_count: plan.page_count(),
        executable_start: plan.executable_start(),
        executable_end: plan.executable_end(),
    })
}

pub(super) fn build_process(
    pid: u8,
    token: u64,
    elf_bytes: &[u8],
) -> Result<UserProcess, ProcessBuildError> {
    let plan = ImagePlan::parse(elf_bytes).map_err(|error| match error {
        ImageError::InvalidElf => ProcessBuildError::InvalidElf,
        ImageError::InvalidLayout => ProcessBuildError::InvalidLayout,
    })?;
    build_process_from_plan(pid, token, &plan)
}

pub(super) fn build_process_from_plan(
    pid: u8,
    token: u64,
    plan: &ImagePlan<'_>,
) -> Result<UserProcess, ProcessBuildError> {
    let space = paging::create_user_address_space().map_err(|_| ProcessBuildError::Paging)?;
    let loaded = match load_elf(space, plan) {
        Ok(loaded) => loaded,
        Err(error) => {
            paging::destroy_user_address_space(space).expect("partial ELF reclaim failed");
            return Err(error);
        }
    };
    for index in 0..paging::USER_STACK_PAGES {
        let stack_frame = match paging::allocate_zeroed_frame(space) {
            Ok(frame) => frame,
            Err(_) => {
                paging::destroy_user_address_space(space).expect("partial stack reclaim failed");
                return Err(ProcessBuildError::Paging);
            }
        };
        if paging::map_user_page(
            space,
            paging::USER_STACK_BOTTOM + index as u64 * paging::PAGE_SIZE,
            stack_frame,
            true,
            false,
        )
        .is_err()
        {
            // SAFETY: this newly allocated stack page was never published;
            // the failed constructor still owns it exclusively.
            assert!(
                unsafe { memory::free_frame(stack_frame) },
                "failed stack map retained frame"
            );
            paging::destroy_user_address_space(space).expect("failed stack map reclaim failed");
            return Err(ProcessBuildError::Paging);
        }
    }

    crate::serial::trace::print("USER_ELF_LOADED pid=");
    crate::serial::trace::print_u64(pid as u64);
    crate::serial::trace::print(" root=0x");
    crate::serial::trace::print_hex(space.root());
    crate::serial::trace::println("");

    ADDRESS_SPACES.fetch_add(1, Ordering::AcqRel);
    ACTIVE_PROCESSES.fetch_add(1, Ordering::AcqRel);

    Ok(UserProcess {
        pid,
        space,
        heap: kernel::user_heap::Heap::new(),
        pending_heap: None,
        context: UserContext::initial(token, loaded.entry, paging::USER_STACK_TOP),
        xstate: kernel::xstate::State::initial(),
        segments: kernel::segments::State::initial(),
        data_frame: loaded.data_frame,
        token,
        event: ProcessEvent::None,
        report: 0,
        exit_code: u8::MAX,
        yields: 0,
        preemptions: 0,
        fault_vector: 0,
        fault_error: 0,
        fault_address: 0,
        completion_order: 0,
        preemption_armed: false,
        pending_timer_fault: false,
        elf_segments: loaded.segment_count,
        elf_pages: loaded.page_count,
        executable_start: loaded.executable_start,
        executable_end: loaded.executable_end,
        output: FixedText::empty(),
        output_pending: false,
        console_handle: 0,
        lifecycle_handle: 0,
        spawn_request: None,
        explicit_spawn: false,
        dns_sequence: 0,
        egress: Default::default(),
        profile: kernel::sandbox::Profile::Basic,
        frames_released: false,
        killed: false,
        completed: false,
    })
}

pub(super) fn reclaim_process(process: &mut UserProcess) -> Result<u64, paging::PagingError> {
    if process.frames_released {
        return Ok(0);
    }
    paging::activate_kernel();
    let released = paging::destroy_user_address_space(process.space)?;
    process.frames_released = true;
    ACTIVE_PROCESSES.fetch_sub(1, Ordering::AcqRel);
    RECLAIMED_SPACES.fetch_add(1, Ordering::AcqRel);
    RECLAIMED_FRAMES.fetch_add(released, Ordering::AcqRel);
    crate::serial::trace::print("USER_FRAMES_RECLAIMED pid=");
    crate::serial::trace::print_u64(process.pid as u64);
    crate::serial::trace::print(" frames=");
    crate::serial::trace::print_u64(released);
    crate::serial::trace::println("");
    Ok(released)
}
