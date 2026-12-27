//! Validation of ordinary console dispatch alongside supervised services.
use super::*;

impl RuntimeCoordinator {
    pub fn run_service_console_probe(&mut self) -> bool {
        use kernel::{process_handle::ProcessKey, restart::Policy, supervision::State};
        let baseline = crate::memory::allocated_frames();
        let image = userspace::service_probe_image();
        let recipes = [
            userspace::ServiceRecipe {
                name: b"crash",
                elf: image,
                token: 1,
                members: 1,
            },
            userspace::ServiceRecipe {
                name: b"peer",
                elf: image,
                token: 0,
                members: 1,
            },
        ];
        if !self.configure_services(
            &recipes,
            Policy {
                max_restarts: 3,
                window: 10_000,
                initial_backoff: 1,
                max_backoff: 4,
            },
        ) {
            return false;
        }
        let initial_starts = self.service_starts;
        let mut crash = None;
        let mut commands = 0;
        // Use hardware time so the same production advance path services both
        // the restart clock and normal dispatch. Bound work and elapsed time.
        let started = crate::interrupts::ticks();
        for _ in 0..8192 {
            self.advance(crate::interrupts::ticks());
            self.finish_iteration(false, crate::interrupts::ticks());
            if let Some(instance) = self.services.discover(userspace::SERVICE_OWNER, b"crash") {
                crash = Some(instance.service());
            }
            // Exercise actual Ring 3 shell input/output while optional members
            // are runnable/restarting; ordinary advance keeps supervising them.
            if crash.is_some() && commands < 3 && self.console_input_ready() {
                let mut prompt = false;
                let mut output = false;
                if !self.drive_console_command(
                    b"echo service-alive",
                    &mut prompt,
                    &mut output,
                    b"/> echo service-alive",
                    b"service-alive",
                ) || !prompt
                    || !output
                {
                    return false;
                }
                commands += 1;
            }
            if crash.is_some_and(|id| {
                self.services.state(userspace::SERVICE_OWNER, id) == Ok(State::Exhausted)
            }) {
                break;
            }
            if crate::interrupts::ticks().saturating_sub(started) > 1000 {
                return false;
            }
        }
        let Some(peer) = self.services.discover(userspace::SERVICE_OWNER, b"peer") else {
            return false;
        };
        let primary = self.services.backend().service_member_keys(peer)[0].unwrap();
        let Some(console) = self.console_waiter() else {
            return false;
        };
        // The trusted adapter admits only the live console session here. It
        // must still reject a stale incarnation and the service's own primary.
        if self
            .connect_service(
                b"peer",
                ProcessKey {
                    incarnation: console.incarnation + 1,
                    ..console
                },
            )
            .is_some()
            || self.connect_service(b"peer", primary).is_some()
            || self.connect_service(b"peer", console).is_none()
            || self.service_starts - initial_starts != 5
            || commands == 0
            || self
                .services
                .state(userspace::SERVICE_OWNER, crash.unwrap())
                != Ok(State::Exhausted)
            || !self.services.resolve(userspace::SERVICE_OWNER, peer)
            || !self.console_input_ready()
        {
            return false;
        }
        // A separate post-exhaustion command rules out an output captured only
        // before the service's first terminal outcome.
        let mut prompt = false;
        let mut output = false;
        if !self.drive_console_command(
            b"echo service-after",
            &mut prompt,
            &mut output,
            b"/> echo service-after",
            b"service-after",
        ) || !prompt
            || !output
        {
            return false;
        }
        #[cfg(feature = "memory-test-faults")]
        {
            // Physical allocation denial cannot take the existing console's
            // already owned buffers/frames away while its peer remains alive.
            let frames = crate::memory::allocated_frames();
            crate::memory::fail_after(Some(0));
            let denied = crate::memory::alloc_frame(
                kernel::frame_grant::Owner::KERNEL,
                kernel::frame_grant::Kind::Buffer,
            )
            .is_none();
            let mut prompt = false;
            let mut output = false;
            let usable = self.drive_console_command(
                b"echo service-oom",
                &mut prompt,
                &mut output,
                b"/> echo service-oom",
                b"service-oom",
            );
            crate::memory::fail_after(None);
            if !denied
                || !usable
                || !prompt
                || !output
                || crate::memory::allocated_frames() != frames
                || !self.services.resolve(userspace::SERVICE_OWNER, peer)
            {
                return false;
            }
            serial::println("USER_SERVICE_CONSOLE_PRESSURE_READY allocation=denied console=live peer=preserved reclaimed=true");
        }
        self.stop_services();
        if crate::memory::allocated_frames() != baseline
            || !self.process_snapshot_is_authoritative()
        {
            return false;
        }
        serial::println("USER_SERVICE_CONSOLE_READY storms=1 restarts=3 commands=live peer=preserved reclaimed=true");
        true
    }
}
