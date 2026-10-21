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
promoting that separate gate. A pre-commit memory-validation gate also passed;
clean full-suite acceptance and artifact identities will follow qualification. The memory probe executes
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
