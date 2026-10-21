//! Single runtime CPU selection point. Boot admission still rejects all APs.
//!
//! No CPU index or public AP accessor exists. A future SMP implementation must
//! replace this selection, instantiate a companion for each CPU and audit
//! all field adapters and shared subsystem ownership before admitting an AP.

pub(crate) static BSP: kernel::cpu_local::CpuLocal<crate::userspace::UserProcess> =
    kernel::cpu_local::CpuLocal::new();

// Architecture companion selected at the same BSP boundary. No reference to
// this whole record is formed: hardware and assembly own disjoint live fields.
pub(crate) static mut BSP_ARCH: crate::arch::Architecture = crate::arch::Architecture::new();
