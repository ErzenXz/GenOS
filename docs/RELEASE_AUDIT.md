# Console release boundary review

**Partial.** This supplements the [F7.2 review](F72_REVIEW.md) for the
[offline console](CONSOLE_RELEASE.md). It does not refresh the source-bound
guarantee map. The host tests exercise the public command sequence and the
evidence checks. Actual CPU access and image restoration still need guest runs.

## Protection

| Mode | Host assertion | What to check on the guest |
| --- | --- | --- |
| Success | `protection::tests::required_and_optional_cpu_features_have_independent_bits` checks the CPUID combinations and required register bits. | `arch::init_page_protections` reads back EFER, CR0 and CR4 before announcing readiness. Check the exact feature pair and IDT ordering. Require the shared read, revoke and remap proof. |
| Negative | `page_table::tests::firmware_aliases_and_user_window_are_rejected_before_cloning` rejects unsuitable source translations. | Require the exact CPL, vector, normalized error and CR2, including NX, WP, SMEP, SMAP and alias cases. Require Ring 3 termination and reclamation or the armed kernel halt, as appropriate. |
| Exhaustion | `page_table::tests::supervisor_batch_discards_every_failed_prefix_and_split` exhausts five allocation positions before publication. `frame_grant::tests::imported_mapping_capacity_generation_and_quota_fail_before_publication` checks import admission. | `paging::run_shared_mapping_probe` injects failure at three private table allocations and checks quota and capacity denials. |
| Cancellation | The supervisor batch test abandons prefixes of length 0 through 3 via a rejected final edit. It compares the original tables and owned set and forbids the flush callback. `user_heap::tests::every_mapping_failure_rolls_back_in_reverse_without_publishing_authority` checks reverse unwind. | IRQ-excluded publication has no asynchronous cancel API. Check failed permission changes and rollback of reserved imports when a mapping fails. This is abandoned construction only. |
| Cleanup | The successful supervisor batch invokes one flush callback, retires the old child and releases the final tree. `frame_grant::tests::imported_mapping_pins_source_and_root_until_exact_retirement` rejects stale cancellation after reuse. | `paging::unmap_heap_page` requires an inactive root, clears the leaf, restores the alias and retires the pin before freeing. Check zeroed remap and the final write fault at the unmapped address. Local CR3 retirement assumes one BSP and disabled PCID/PGE. A host callback cannot establish a TLB flush. |

The [protection validator](../tools/test_exception_entry.py) also checks
mapping provenance and the page-table walk for the corresponding region
cases. The historical [archive](evidence/f4-unsafe/index.json) on `15418aa`
has 188 manifests across base, SMEP, SMAP and both (46, 47, 47, 48).
The release harness checks the archive digest, matrix membership, distinct
fixture/image pairs, profile identity and outcome. It replays the four
retained user-guard logs. Hashes alone cannot replay the other 184 logs.
Review the generated `heap-unmapped` and `user-text-write` fault injections
before relying on them. Their volatile stores deliberately target invalid
or read-only addresses and need the same language-level review as the
[earlier guard fix](F4_UNSAFE_REVIEW.md).

## Boot policy and restoration

The xtask `normal_boot` tests require ordered architecture and command
responses, reject validation traces and enforce bounded repetition. The
`validation_run` abandonment test preserves separate failed and incomplete
records. These tests do not inspect a restored FAT image.

`restore_production_after` rebuilds **normal debug** payloads and scans the
kernel for selected hooks. The release CLI test forces both validation and
rebuild to fail and requires both errors. The [boot probe](../tools/release_boot.py)
uses a fresh normal baseline, forces firmware lookup to fail after packaging
and then runs real memory validation. For each outcome it requires one fresh
manifest, the expected process result, successful hook inspection, normal
mode and byte agreement between the FAT loader, kernel and initrd and the
baseline payloads. FAT timestamps and free space are outside the comparison.
It then runs the normal debug and release reference boots. These rebuild
before booting. They do not directly boot the inspected FAT container.

This covers the memory gate's returned results only. Initial validation build
and disk setup can fail before the restoration wrapper. Process termination
can bypass it. Rebuild from clean source after interruption. Other validation
commands and exact archived payload provenance still require separate review.

## Recovery and reproduction

The [CLI regressions](../tools/test_release_cli_harness.py) start with an
independently encoded 8 MiB disk, two 1 MiB files and a directory. They check
backup, manifest verification, read-only restore, independent decoding and
selection. A different valid namespace cannot replace selection. An oversized
downgrade cannot publish. All 16 occupied staging names survive exhaustion
and retry. The xtask storage selection SIGKILL matrix separately checks
interruption at publication checkpoints. Neither exercises physical caches.

Run from a clean checkout. Keep output and failed attempts with the source ID.

```sh
cargo test --locked --offline -p kernel
cargo test --locked --offline -p xtask
python3 -m unittest discover -s tools -p 'test_release*harness.py'
```

On the pinned VM host, run sequentially with no competing builds. The boot
probe includes network-enabled developer tests. Isolate the host accordingly.

```sh
python3 tools/release_boot.py
cargo xtask test-protections && python3 tools/release_protection.py
cargo xtask test-console-workflow
cargo xtask test-recovery-transfer
```

The matrix replay checks serial hashes and assertions against clean HEAD.
Retain the original per-case QMP logs, fixture patches, build logs and
commands for independent review. Replaying serial does not rerun QMP or
establish source authenticity. Historical failure recovery, comprehensive
caller review and full candidate qualification remain open.
