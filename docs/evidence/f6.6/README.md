# F6.6 retained local evidence

Partial qualification on the matching `genos-q35-tcg-v4` environment. The full
24-hour run is unexecuted; F6.6 remains unchecked. [Machine-readable index](index.json).

| Run | Exact source | Result |
| --- | --- | --- |
| [Lifecycle](lifecycle-10000/manifest.json) | `0609d86` | 10,000 cycles: 5,000 exits, 5,000 kills, all 255 PIDs; 100,000 frame lifetimes reclaimed, baseline 1263 after every cycle |
| [Pressure smoke](pressure-1800s/manifest.json) | `9dfbbb6` | 1800.075 seconds after READY; 160 batches; 70,560 allocations and releases; no baseline drift |
| [Initial short smoke](pressure-5s/manifest.json) | `e49791d` | 5.026 seconds, one batch; never a duration qualification |
| [Full suite](full-suite-passed.txt) | clean `0609d86` | `cargo xtask test` exit 0; 586 kernel tests, all 52 CPU probes, normal/recovery/session/scripting/pipeline/power/console acceptance |
| [Harness tests](harness-tests.txt) | `0609d86` | 33 passed, including resource, malformed evidence, deadline, exhaustion and VM cleanup regressions |
| [Strict xtask Clippy](clippy.txt) | `0609d86` | passed; formatting also passed |

The pressure baseline is exactly 1263 live frames, 115907 free frames, 11 VFS
nodes, zero active processes, eight valid cache entries and zero dirty entries.
Every batch asserts the allocator totals/regions and failure counters are
unchanged, and cumulative allocations equal releases. The unchanged production
stream fixture checks its slots, registries and pool internally. The workload
and limits are described in [the harness contract](../../PRESSURE_QUALIFICATION.md).

Replay raw hashes, source archives, additive fixtures, QMP and serial proofs:

```sh
python3 tools/audit_lifecycle_churn.py docs/evidence/f6.6/lifecycle-10000
python3 tools/audit_pressure.py docs/evidence/f6.6/pressure-1800s
```

The stored [lifecycle audit](lifecycle-audit.json) and [pressure audit](pressure-audit.json)
passed with exact source replay. These are consistency checks, not a signed
attestation or independent reproduction. Source `0609d86` differs from the
pressure source only by the lifecycle fixture's required stream-registry argument.

Earlier failures remain failed. The initial pressure warmup omitted the decoder's
`/USER` parent; the first lifecycle build found a stale fixture API. Both were
corrected before successful runs. Three full-suite attempts hit unchanged host
liveness budgets: 30-second serial input during generation setup; 60-second full
serial observation with readiness at 51.556 seconds and a required additional
12 seconds; then 30-second no-HTTP startup with readiness at 29.364 seconds and an
incomplete live challenge. The later unchanged full suite passed, including the
no-HTTP case at 26.613 seconds readiness. No budget, test or acceptance parser was
weakened. Original manifests/transcripts and full attempt logs are retained here.

To start the full proposed duration on an uninterrupted host:

```sh
cargo xtask qualify pressure --seconds 86400
```

General applications, simultaneous saturation, network/reset pressure, physical
hardware and C5's 72-hour console workload remain separate coverage.
