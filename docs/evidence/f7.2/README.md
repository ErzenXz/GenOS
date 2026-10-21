# F7.2 retained review evidence

The [old-source result](baseline-result.json), [exact appended fixture](baseline-fixture.rs)
and [failed output](baseline-ramfs.txt) reproduce malformed-archive prefix
publication on clean starting source `c5d821b05541cec548eb4e4e5727efd345f22ca0`.
Only a host test module is appended to the byte-identical old production parser.
The expected failure is retained as **failure**, not counted as a passing negative
test. The temporary Rust binary/source directory was removed afterward.

Fresh committed-source targeted/full output and result records will be retained
here after execution. The [criteria](../../F72_REVIEW.md) distinguish this bounded
implementation from the remaining historical-retention and every-site review.
