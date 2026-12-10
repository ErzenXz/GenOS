//! Ordered serial evidence after the normal transcript consumed two restarts.

const STEPS: &[(&str, &[&str])] = &[
    (
        "exit 1\r",
        &["genos> exit 1", "GenOS shell - type help to list commands."],
    ),
    (
        "exit 1\r",
        &[
            "genos> exit 1",
            "SHELL_SESSION_RESTART_EXHAUSTED limit=3",
            "RECOVERY_CONSOLE_READY",
        ],
    ),
    (
        "status\r",
        &[
            "recovery> status",
            "recovery view=mounted-ram access=readonly",
            "state=healthy",
        ],
    ),
    (
        "ls\r",
        &[
            "recovery> ls",
            "/USER/NORMAL.TXT file bytes=14",
            "recovery listing complete",
        ],
    ),
    (
        "cat /USER/NORMAL.TXT\r",
        &[
            "recovery> cat /USER/NORMAL.TXT",
            "NORMAL_BOOT_OK",
            "recovery read complete",
        ],
    ),
    (
        "export /USER/NORMAL.TXT\r",
        &[
            "recovery> export /USER/NORMAL.TXT",
            "RECOVERY_EXPORT_BEGIN bytes=14",
            "hex=4e4f524d414c5f424f4f545f4f4b",
            "RECOVERY_EXPORT_END",
        ],
    ),
    (
        "mount rw\r",
        &["recovery> mount rw", "recovery command rejected; type help"],
    ),
    (
        "mount readonly\r",
        &[
            "recovery> mount readonly",
            "RECOVERY_MOUNT_READONLY_OK generation=1",
        ],
    ),
    (
        "status\r",
        &[
            "recovery> status",
            "recovery view=media-snapshot access=readonly",
            "state=readonly",
            "view=recovered-media",
        ],
    ),
    (
        "export /USER/NORMAL.TXT\r",
        &[
            "recovery> export /USER/NORMAL.TXT",
            "RECOVERY_EXPORT_BEGIN bytes=14",
            "hex=4e4f524d414c5f424f4f545f4f4b",
            "RECOVERY_EXPORT_END",
        ],
    ),
    (
        "write /USER/NORMAL.TXT damaged\r",
        &[
            "recovery> write /USER/NORMAL.TXT damaged",
            "recovery command rejected; type help",
        ],
    ),
    (
        "repair\r",
        &["recovery> repair", "recovery command rejected; type help"],
    ),
    (
        "shutdown\r",
        &["recovery> shutdown", "recovery command rejected; type help"],
    ),
    (
        "cat /MISSING\r",
        &["recovery> cat /MISSING", "recovery file unavailable"],
    ),
    (
        concat!(
            "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\r"
        ),
        &[
            concat!(
                "recovery> ",
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
            ),
            "recovery line rejected: limit=80",
        ],
    ),
    (
        "cat /USER/NORMAL.TXT\x03",
        &["recovery> cat /USER/NORMAL.TXT^C"],
    ),
    (
        "cat /USER/NORMAL.TXT\r",
        &[
            "recovery> cat /USER/NORMAL.TXT",
            "NORMAL_BOOT_OK",
            "recovery read complete",
        ],
    ),
    (
        "help\r",
        &[
            "recovery> help",
            "recovery: help status ls cat /PATH export /PATH",
            "mount readonly: recover media snapshot; no writes or durability acknowledgement",
        ],
    ),
];

#[derive(Default)]
pub struct Transcript {
    step: usize,
    reply: usize,
    started: bool,
}

impl Transcript {
    pub fn start(&mut self) -> Result<&'static str, String> {
        if self.started {
            return Err("recovery transcript already started".into());
        }
        self.started = true;
        Ok(STEPS[0].0)
    }

    pub fn observe(&mut self, line: &str) -> Result<Option<&'static str>, String> {
        // Keep the raw generation in the retained serial log, but compare a
        // validated positive u64 as one ordered proof event.
        let line =
            if let Some(generation) = line.strip_prefix("RECOVERY_MOUNT_READONLY_OK generation=") {
                if generation.is_empty()
                    || !generation.bytes().all(|byte| byte.is_ascii_digit())
                    || generation
                        .parse::<u64>()
                        .ok()
                        .filter(|value| *value > 0)
                        .is_none()
                {
                    return Err("malformed recovery mount generation".into());
                }
                "RECOVERY_MOUNT_READONLY_OK generation=1"
            } else {
                line
            };
        if [
            "KERNEL PANIC",
            "EXCEPTION_FATAL_HALT",
            "EXCEPTION_TERMINAL",
            "_FAILED",
        ]
        .iter()
        .any(|marker| line.contains(marker))
            || crate::normal_boot::FORBIDDEN
                .iter()
                .any(|marker| line.contains(marker))
        {
            return Err(format!("recovery halted: {line}"));
        }
        if !self.started {
            return Err("recovery evidence before command".into());
        }
        let known = STEPS.iter().any(|(_, replies)| replies.contains(&line));
        let Some((_, replies)) = STEPS.get(self.step) else {
            return if known {
                Err("duplicate completed recovery evidence".into())
            } else {
                Ok(None)
            };
        };
        if known && replies[self.reply] != line {
            return Err(format!(
                "duplicate or out-of-order recovery response: {line}"
            ));
        }
        if replies[self.reply] == line {
            self.reply += 1;
            if self.reply == replies.len() {
                self.step += 1;
                self.reply = 0;
                return Ok(STEPS.get(self.step).map(|step| step.0));
            }
        }
        Ok(None)
    }

    pub fn complete(&self) -> bool {
        self.started && self.step == STEPS.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_requires_every_ordered_reply_and_command() {
        let mut proof = Transcript::default();
        assert!(proof.observe("RECOVERY_CONSOLE_READY").is_err());
        assert_eq!(proof.start().unwrap(), STEPS[0].0);
        assert!(proof.start().is_err());
        for (index, (_, replies)) in STEPS.iter().enumerate() {
            for (reply_index, reply) in replies.iter().enumerate() {
                assert!(!proof.complete());
                let next = proof.observe(reply).unwrap();
                assert_eq!(
                    next,
                    if reply_index + 1 == replies.len() {
                        STEPS.get(index + 1).map(|step| step.0)
                    } else {
                        None
                    }
                );
            }
        }
        assert!(proof.complete());
    }

    #[test]
    fn omitted_duplicate_forged_and_wrong_order_evidence_fail() {
        let mut proof = Transcript::default();
        proof.start().unwrap();
        assert!(proof.observe(STEPS[0].1[1]).is_err());
        proof.observe(STEPS[0].1[0]).unwrap();
        assert!(proof.observe(STEPS[0].1[0]).is_err());
        proof.observe("forged shell ready").unwrap();
        assert!(!proof.complete());
        assert!(proof.observe("EXCEPTION_FATAL_HALT").is_err());
    }

    #[test]
    fn every_required_response_rejects_omission_duplication_and_substitution() {
        let replies: Vec<_> = STEPS
            .iter()
            .flat_map(|(_, replies)| replies.iter().copied())
            .collect();
        for index in 0..replies.len() {
            for mutation in 0..3 {
                let mut altered = replies.clone();
                match mutation {
                    0 => {
                        altered.remove(index);
                    }
                    1 => altered.insert(index, replies[index]),
                    _ => altered[index] = "forged response",
                }
                let mut proof = Transcript::default();
                proof.start().unwrap();
                let rejected = altered.iter().any(|line| proof.observe(line).is_err());
                assert!(
                    rejected || !proof.complete(),
                    "response {index}, mutation {mutation}"
                );
            }
        }
    }

    #[test]
    fn remount_proof_requires_a_positive_bounded_generation_in_order() {
        for value in ["", "0", "-1", "+1", "1 ", "x", "18446744073709551616"] {
            let mut proof = Transcript::default();
            proof.start().unwrap();
            assert!(proof
                .observe(&format!("RECOVERY_MOUNT_READONLY_OK generation={value}"))
                .is_err());
        }
        let mut proof = Transcript::default();
        proof.start().unwrap();
        assert!(proof
            .observe("RECOVERY_MOUNT_READONLY_OK generation=18446744073709551615")
            .is_err());
        for (_, replies) in STEPS {
            for reply in *replies {
                let reply = if reply.starts_with("RECOVERY_MOUNT_READONLY_OK") {
                    "RECOVERY_MOUNT_READONLY_OK generation=18446744073709551615"
                } else {
                    reply
                };
                proof.observe(reply).unwrap();
            }
        }
        assert!(proof.complete());
    }
}
