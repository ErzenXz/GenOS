//! Single runtime CPU selection point. Boot admission still rejects all APs.
//!
//! No CPU index or public AP accessor exists. A future SMP implementation must
//! replace this selection, supply per-CPU architecture stacks/tables and audit
//! all field adapters and shared subsystem ownership before admitting an AP.

pub(crate) static BSP: kernel::cpu_local::CpuLocal<crate::userspace::UserProcess> =
    kernel::cpu_local::CpuLocal::new();
