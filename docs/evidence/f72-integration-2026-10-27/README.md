# F7.2 integration host refresh — October 27

Merge `72e6157` preserves the target branch's source changes and historical evidence
alongside the continuation checker, counterexamples and open criteria. The initial
merged map correctly rejected the continuation's stale production closure: two
inputs were missing and nineteen existing inputs had changed. This refresh keeps
all historical runs and moves the 145 active proofs to new execution evidence.

[Result](result.json) and [complete output](host-tests.txt) pin clean `00684c9`.
All five locked, offline host suites passed: ABI, bootloader library, kernel
library, shell library and xtask. The map hashes 321 production inputs and checks
them against that commit. These are host results, not a full `cargo xtask test`
or VM qualification; F7.2 remains Partial.

Before concluding the merge, `cargo build --locked -p xtask` and the same five
host suites passed on the conflicted working tree after resolution. The clean
committed rerun above supplies the retained evidence. The first offline build
could not resolve cached `tough`; a temporary APFS clone of the shared Cargo
registry allowed fetching the locked dependencies and the successful build.
The shared registry was unchanged; temporary cache and logs were removed afterward.

The merge also introduced 21 archived Rust files for historical framebuffer
replays. The unsafe scanners originally treated those as active source, invalidating
review coverage. Follow-up `00684c9` excludes only the exact archived capsule path
and records that scope explicitly. Production and neighboring evidence remain
scanned, with regression tests. Existing semantic review records are unchanged;
719 active sites retain checked coverage.

The final validation record is [checks.json](checks.json). Strict F7.2 completion
must still fail because protection, boot-policy and historical review work remain
open. Original raw logs remain byte-for-byte intact, including trailing blank
lines needed by their recorded hashes.
