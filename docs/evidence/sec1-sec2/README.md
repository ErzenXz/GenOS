# SEC1/SEC2 bounded close-out work

The [criterion checklist](../../SECURITY.md#sec1sec2-acceptance-checklist-and-evidence-map)
keeps both roadmap items partial. This change closes READ-directory permission
amplification and discarded continuing native-spawn quotas, and revalidates live
VFS authority before deferred dispatch. It does not implement authenticated
users/sessions, migrate legacy developer launches, or qualify physical entropy.

Clean implementation `0a22fda48c943d7b00ee3ff488c1604dd493e753` passed 675
kernel host tests, all 103 xtask tests and strict library/target Clippy.
[Targeted output](targeted.txt) and [result](targeted-result.json) retain
commands, exact source, clean-tree checks and exit zero. Sixteen F7.2 proof
references whose source changed are rebound to this fresh execution without
promoting that separate gate. The complete `CARGO_INCREMENTAL=0 cargo xtask test` then passed (exit zero)
on clean `4d44348827f60efedc6d5dbdd98bfdcef7059e37` in 2,595.359 seconds.
The tree was clean before and after execution. [Full output](full-suite.txt),
[result](full-result.json) and [summary](summary.json) retain that identity.
This was one uninterrupted full run; no retry or source correction was needed. The memory probe executes
Ring 3 denied syscalls and heap exhaustion, real manager handle/page close/reuse,
all six revoked VFS operation kinds, one error wakeup, replay denial and exact
frame/process reclamation. The evidence parser requires both new proofs uniquely
and in order, and normal-image checks forbid them.

The unsafe review/inventory refresh changes no lexical Rust construct. The only
changed unsafe construct is the retained Ring 3 assembly fixture: three extra
permission/discovery denials and an actual exhausted heap syscall; its ELF data
extent includes the added eight-byte pathname. All other record changes are
source pins or shifted source locations. This is a scoped review, not an
independent security audit. The duplicate GET/SET quota result branches were
combined without changing authority checks or evaluation order to satisfy strict
Clippy on the target.

No existing test, resource budget, deadline or profile is relaxed. Generated
images/compiler output are disposable; final tracked records exclude them.

## Retained criterion evidence

| Check | Retained evidence |
| --- | --- |
| Whole suite | `full-suite.txt`, `full-result.json`: 675 kernel cases, eleven growth-provider cases, 103 xtask cases, SDK, network/storage variants, 188 CPU mapping cases, normal debug/release/recovery, session recovery, ten scripting cases, both pipeline modes, console modes, four power cases and final console workflow. |
| Scope, permissions, quota exhaustion/reuse, revocation and cleanup | `memory/manifest.txt` and `memory/serial.log`: clean current-source memory gate; `SECURITY_SANDBOX_READY` and `SECURITY_VFS_REVALIDATION_READY` each appear once, in order. Existing native-spawn rollback/runtime/utility proofs also pass. |
| Negative physical mapping and syscall layer | The same serial runs the Ring 3 assembly fixture's READ-to-WRITE/MANAGE and ambient entry denials plus exhausted heap syscall; the manager probe separately proves denied opens/file tools, close/unmap reuse and exact frame/process/stream baselines. The VFS probe closes the authoritative handle while parked; it does not claim a separate cross-process path-removal/runtime-scheduler campaign. |
| Entropy unavailable/failure/reseed | `targeted.txt` and `full-suite.txt` run all eight deterministic entropy tests; the reference memory boot reports unavailable without weak fallback. |
| Emulated positive entropy sources | `entropy-variants/{both,rdrand,rdseed}/{serial.log,qemu.log,result.json}` and `results.json` retain all three successful `ENTROPY_READY`/`GENOS_READY` boots. `entropy-variants.py` is the actual bounded runner. The final normal boot image and source stay unchanged. Each CPU variant has a separate profile name; no physical entropy-quality or snapshot-uniqueness claim follows. |
| Other unchanged gates | `boot-manifests.json` retains thirteen current-source validation/normal manifests. `harness-manifests.json` retains 261 passing current-source harness manifests; `protection-manifests.txt` retains the CPU case records. These are outcome/identity records, not a complete raw archive of every unrelated gate. |

The memory capsule retains raw serial/QEMU bytes and their original manifest.
Full-suite coverage of existing gates supplements its focused proofs. Compiler
output, images, source archives and exported SDK targets are regenerable and
excluded. The [file hash index](index.json) covers retained files; run
`python3 docs/evidence/sec1-sec2/verify.py` after output cleanup to verify the
capsule. Hash consistency is not independent source review or an authenticity
signature. Cleanup sizes and exact removed directories are in `cleanup.json`.

SEC1 still needs legacy native/developer-launch migration, general delegation/
egress policy and broader hostile-workload evidence. SEC2 still needs supported
authenticated user/service/session permissions, general writable/delegation
profiles, crypto-consumer migration and wider per-identity resource qualification.
An independent reviewer and a named physical x86_64 CPU/microcode platform remain
external dependencies. The roadmap checkboxes stay unchecked.
