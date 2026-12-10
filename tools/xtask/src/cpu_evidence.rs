//! Exact proof of the bounded eager process CPU-state policy.
pub const POLICY: &str =
    "CPU_XSTATE_READY mode=fxsave64 bytes=512 user=x87,mmx,sse,sse2 kernel=soft-float";
pub const BOOT_SEQUENCE: &[&str] = &[
    "BOOT_MEMORY_MAP_VALIDATED",
    POLICY,
    "CPU_AUX_STATE_READY selectors=private fsbase=0 gsbase=0 kernelgsbase=0 debug=off ldt=off",
    "CPU_FAST_ENTRY_DISABLED syscall=off sysenter=off",
    "CPU_MACHINE_CHECK_READY available=1 policy=halt",
    "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5",
    "CPU_TLB_POLICY_READY pcid=off global=off",
    "KERNEL_IMAGE_PROTECTED text=rx rodata=r data=rw-nx",
    "KERNEL_STACK_GUARDS_READY stacks=7 guards=14 bytes=4096",
    "IDT_READONLY_READY",
    "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx",
    "IRQ_HARDWARE_ON",
];
const PROBE: &str = "USER_XSTATE_OK processes=8 rounds=2 components=x87,mmx,xmm0-15,mxcsr syscalls=direct,yield faults=6 fresh=8 reclaimed=true";
const PHASES: &str = "USER_XSTATE_PHASES_OK x87_min=2 mmx_min=2 pending_min=1 faults=x87-ud,mmx-ud,mf mxcsr_status=private";
const PREEMPTIONS: &str = "USER_XSTATE_PREEMPTIONS count=";
const CONTEXT: &str = "USER_CPU_CONTEXT_OK processes=8 selectors=ds,es,fs,gs bases=zero pending_mf=2 fresh=8 reclaimed=true";
pub const INTEGER: &[&str] = &[
    "USER_INTEGER_FRESH_OK processes=6 gprs=15 rsp=initial flags=0x202",
    "USER_INTEGER_DIRECT_OK processes=6 preserved=14 rax=unknown-syscall flags=exact",
    "USER_INTEGER_YIELD_OK processes=6 gprs=15 args=zero flags=exact",
    "USER_INTEGER_TIMER_OK processes=6 captures=12 flags=arithmetic,df,ac,id",
    "USER_INTEGER_REUSE_OK rounds=2 faults=2 vector=6 exits=4 reclaimed=true",
];

pub fn validation_ready(output: &str) -> bool {
    let lines: Vec<_> = output.lines().collect();
    let exact = |marker| {
        let positions: Vec<_> = lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| (*line == marker).then_some(index))
            .collect();
        (positions.len() == 1).then(|| positions[0])
    };
    let mut previous = None;
    for marker in BOOT_SEQUENCE
        .iter()
        .copied()
        .chain(["USERMODE_READY", PROBE, PHASES])
    {
        let Some(position) = exact(marker) else {
            return false;
        };
        if previous.is_some_and(|earlier| position <= earlier) {
            return false;
        }
        previous = Some(position);
    }
    let Some(probe) = previous else {
        return false;
    };
    let samples: Vec<_> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            line.strip_prefix(PREEMPTIONS)
                .map(|count| (index, count.parse::<u64>()))
        })
        .collect();
    if samples.len() != 1
        || !samples[0].1.as_ref().is_ok_and(|count| *count >= 30)
        || probe >= samples[0].0
    {
        return false;
    }
    let Some(mut previous) = exact(CONTEXT).filter(|context| *context > samples[0].0) else {
        return false;
    };
    for marker in INTEGER {
        let Some(position) = exact(marker) else {
            return false;
        };
        if position <= previous {
            return false;
        }
        previous = position;
    }
    lines
        .iter()
        .all(|line| !line.starts_with("USER_INTEGER_") || INTEGER.contains(line))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_duplicate_embedded_and_wrong_phase_state_evidence_cannot_pass() {
        let records: Vec<_> = BOOT_SEQUENCE
            .iter()
            .copied()
            .chain([
                "USERMODE_READY",
                PROBE,
                PHASES,
                "USER_XSTATE_PREEMPTIONS count=30",
                CONTEXT,
            ])
            .chain(INTEGER.iter().copied())
            .collect();
        let good = records.join("\n");
        assert!(validation_ready(&good));
        for index in 0..records.len() {
            let omitted = records
                .iter()
                .enumerate()
                .filter_map(|(i, line)| (i != index).then_some(*line))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(!validation_ready(&omitted));
            assert!(!validation_ready(&format!("{good}\n{}", records[index])));
            assert!(!validation_ready(
                &good.replace(records[index], &format!("forged {}", records[index]))
            ));
        }
        for index in 0..records.len() - 1 {
            let mut swapped = records.clone();
            swapped.swap(index, index + 1);
            assert!(!validation_ready(&swapped.join("\n")));
        }
        for field in [
            "x87_min=2",
            "mmx_min=2",
            "pending_min=1",
            "faults=x87-ud,mmx-ud,mf",
            "mxcsr_status=private",
        ] {
            assert!(!validation_ready(&good.replace(field, "forged=false")));
        }
        for count in [
            "0",
            "14",
            "25",
            "26",
            "29",
            "30 suffix",
            "18446744073709551616",
        ] {
            assert!(!validation_ready(
                &good.replace("count=30", &format!("count={count}"))
            ));
        }
        for forged in [
            "USER_INTEGER_MISMATCH",
            "USER_INTEGER_SAMPLE_MISMATCH pid=130 sample=0",
            "USER_INTEGER_TIMER_OK processes=6 captures=11 flags=arithmetic,df,ac,id",
        ] {
            assert!(!validation_ready(&format!("{good}\n{forged}")));
        }
    }
}
