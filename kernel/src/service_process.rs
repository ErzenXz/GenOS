//! Trusted fixed service recipes and exact-incarnation process-group cleanup.
//! Slot zero and its live console authority remain outside every service group.
use super::*;
use kernel::supervision::{Backend, Instance, Progress};

/// Kernel-only service namespace. This is never accepted as a userspace handle.
pub const SERVICE_OWNER: ProcessKey = ProcessKey {
    slot: u8::MAX,
    incarnation: 1,
};

#[derive(Clone, Copy)]
pub struct ServiceRecipe {
    pub name: &'static [u8],
    pub elf: &'static [u8],
    pub token: u64,
    pub members: u8,
}

#[derive(Clone, Copy)]
pub(super) struct Group {
    instance: Instance,
    members: [Option<ProcessKey>; 3],
    ready: bool,
}

impl ProcessManager {
    /// Configure while no service groups or optional processes exist. The shell
    /// already owns its frames/slot; services cannot reclaim or replace it.
    pub fn configure_services(&mut self, recipes: &[ServiceRecipe]) -> Result<(), LaunchError> {
        if recipes.len() > 3
            || self.service_groups.iter().any(Option::is_some)
            || self.slots[0]
                .as_ref()
                .is_none_or(|p| !p.console_process || p.process.completed)
            || self.slots[1..].iter().any(Option::is_some)
        {
            return Err(LaunchError::InvalidResult);
        }
        let mut members = 0usize;
        for (index, recipe) in recipes.iter().enumerate() {
            if recipe.members == 0
                || recipe.members > 3
                || recipe.name.is_empty()
                || recipe.name.len() > kernel::supervision::NAME_CAPACITY
                || !recipe
                    .name
                    .iter()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
                || recipes[..index].iter().any(|r| r.name == recipe.name)
                || ImagePlan::parse(recipe.elf).is_err()
            {
                return Err(LaunchError::InvalidResult);
            }
            members += usize::from(recipe.members);
        }
        if members > 3 {
            return Err(LaunchError::ProcessTableFull);
        }
        self.service_recipes = [None; 3];
        self.service_reserved = true;
        for (slot, recipe) in self.service_recipes.iter_mut().zip(recipes) {
            *slot = Some(*recipe);
        }
        Ok(())
    }

    pub fn service_member_keys(&self, instance: Instance) -> [Option<ProcessKey>; 3] {
        self.service_groups
            .iter()
            .flatten()
            .find(|g| g.instance == instance)
            .map_or([None; 3], |g| g.members)
    }

    /// Caller first resolves discovery in the owning Supervisor. This adapter
    /// then rechecks both process incarnations and the current publication.
    /// It grants only endpoint-send authority, never console/lifecycle rights.
    pub fn delegate_service_endpoint(
        &mut self,
        instance: Instance,
        recipient: ProcessKey,
    ) -> Option<u64> {
        let members = self.service_member_keys(instance);
        // A partial construction must never be eligible for delegation.
        let group = self
            .service_groups
            .iter()
            .flatten()
            .find(|g| g.instance == instance)?;
        if !group.ready
            || group.members.iter().flatten().any(|key| {
                self.slots[key.slot as usize]
                    .as_ref()
                    .is_none_or(|p| p.key != *key || p.process.completed)
            })
        {
            return None;
        }
        let primary = members[0]?;
        let target = self.slots[primary.slot as usize].as_ref()?;
        if target.key != primary || target.process.completed {
            return None;
        }
        let target_pid = target.process.pid;
        let target_generation = target.endpoints.published_generation()?;
        let requested = recipient;
        let recipient = self
            .slots
            .get_mut(recipient.slot as usize)?
            .as_mut()
            .filter(|p| p.key == recipient && !p.process.completed)?;
        // Only the current console session and secondary members of this
        // exact service instance can receive sends.
        let console = recipient.process.profile == kernel::sandbox::Profile::Console
            && kernel::sandbox::console_session(
                recipient.key,
                requested,
                &recipient.handles,
                recipient.process.console_handle,
                recipient.process.lifecycle_handle,
            );
        let sibling = recipient.process.profile == kernel::sandbox::Profile::EndpointService
            && members[1..].contains(&Some(recipient.key));
        if !console && !sibling {
            return None;
        }
        recipient.endpoints.allocate(
            &mut recipient.handles,
            EndpointRole::Send {
                target_pid,
                target_generation,
            },
        )
    }
}

impl Backend for ProcessManager {
    fn start(
        &mut self,
        owner: ProcessKey,
        name: &[u8],
        instance: Instance,
        members: u8,
    ) -> Result<(), u8> {
        if owner != SERVICE_OWNER
            || self
                .service_groups
                .iter()
                .flatten()
                .any(|g| g.instance == instance)
        {
            return Err(1);
        }
        let recipe = self
            .service_recipes
            .iter()
            .flatten()
            .find(|r| r.name == name && r.members == members)
            .copied()
            .ok_or(1u8)?;
        let group_index = self
            .service_groups
            .iter()
            .position(Option::is_none)
            .ok_or(1u8)?;
        // Record the instance before the first allocation: failed construction
        // is owned here until Supervisor calls stop on the same exact instance.
        self.service_groups[group_index] = Some(Group {
            instance,
            members: [None; 3],
            ready: false,
        });
        for member in 0..usize::from(members) {
            let slot = (1..MAX_ASYNC_PROCESSES)
                .find(|&i| self.slots[i].is_none())
                .ok_or(1u8)?;
            let task_id = self.next_service_task_id.ok_or(1u8)?;
            if self.slots.iter().flatten().any(|p| p.task_id == task_id) {
                return Err(1);
            }
            self.next_service_task_id = task_id.checked_add(1);
            let pid = self.allocate_pid().map_err(|_| 1u8)?;
            let key = self.allocate_key(slot).map_err(|_| 1u8)?;
            let mut process = build_process(pid, recipe.token, recipe.elf).map_err(|_| 1u8)?;
            process.profile = kernel::sandbox::Profile::EndpointService;
            self.slots[slot] = Some(ManagedProcess::new(key, task_id, None, process));
            self.service_groups[group_index].as_mut().unwrap().members[member] = Some(key);
            DYNAMIC_PROCESSES.fetch_add(1, Ordering::AcqRel);
            let managed = self.slots[slot].as_mut().unwrap();
            let receive = managed.endpoints.create(&mut managed.handles).ok_or(1u8)?;
            managed.process.context.rsi = receive;
        }
        self.service_groups[group_index].as_mut().unwrap().ready = true;
        Ok(())
    }

    fn poll(&mut self, instance: Instance) -> Progress {
        let Some(group) = self
            .service_groups
            .iter()
            .flatten()
            .find(|g| g.instance == instance)
        else {
            return Progress::Exit(1);
        };
        if !group.ready {
            return Progress::Exit(1);
        }
        for key in group.members.iter().flatten() {
            let Some(managed) = self.slots[key.slot as usize]
                .as_ref()
                .filter(|p| p.key == *key)
            else {
                return Progress::Exit(1);
            };
            if managed.process.completed {
                return Progress::Exit(managed.process.exit_code);
            }
        }
        Progress::Running
    }

    fn stop(&mut self, instance: Instance) {
        let Some(index) = self
            .service_groups
            .iter()
            .position(|g| g.as_ref().is_some_and(|g| g.instance == instance))
        else {
            return;
        };
        let group = self.service_groups[index].take().unwrap();
        for key in group.members.iter().flatten() {
            let slot = key.slot as usize;
            if self.slots[slot].as_ref().is_some_and(|p| p.key == *key) {
                let completed = self.slots[slot].as_ref().unwrap().process.completed;
                if !completed {
                    self.terminate_process_at(slot, ManagedState::Killed, Some(137))
                        .expect("service termination must reclaim authority");
                } else {
                    self.release_endpoints(slot);
                    let managed = self.slots[slot].as_mut().unwrap();
                    managed.revoke_resources(&mut self.streams);
                    reclaim_process(&mut managed.process).expect("service terminal reclaim failed");
                }
                self.slots[slot] = None;
            }
        }
    }
}
