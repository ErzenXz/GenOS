"""Cross-check the complete xtask protection matrix and replay serial assertions."""
from hashlib import sha256
import json
from pathlib import Path
import re

from reference_vm import load_profile, profile_path
from test_exception_entry import (FEATURE_PROFILES, cpu_variant, protection_cases,
                                  require_clean_source, validate_log)

ROOT = Path(__file__).resolve().parents[1]
ARTIFACTS = ("serial.log", "qmp.json", "qemu.log", "qemu-command.json")


def read_matrix(path):
    with path.open("rb") as stream:
        raw = stream.read((1 << 20) + 1)
    if len(raw) > 1 << 20:
        raise ValueError("matrix exceeds 1 MiB")
    return [json.loads(item) for item in raw.strip().split(b"\n\n")]


def check_matrix(records, commit):
    vm = load_profile(ROOT)
    profile_hash = sha256(profile_path(ROOT).read_bytes()).hexdigest()
    pending = {(mode, fault, profile) for profile in FEATURE_PROFILES
               for mode, fault in protection_cases(profile)}
    fixtures = {}
    if len(pending) != 188:
        raise ValueError("review changed protection scope")
    for item in records:
        mode, fault, profile = item["mode"], item["fault"], item["feature_profile"]
        key = mode, fault, profile
        if key not in pending:
            raise ValueError(f"unexpected or duplicated protection case {key}")
        pending.remove(key)
        cpu = cpu_variant(profile)
        reference_cpu = cpu == vm["cpu"]
        execution = vm["profile"] + (f"-protection-{profile}" if not reference_cpu else "")
        if (item["status"] != "passed" or "failure" in item
                or item["source_clean"] is not True or item["commit"] != commit
                or item["cpu_backend"] != "tcg" or item["accelerator"] != vm["accel"]
                or item["reference_profile"] != vm["profile"]
                or item["profile_sha256"] != profile_hash
                or item["firmware_sha256"] != vm["firmware_sha256"]
                or item["qemu"].splitlines()[0] != vm["qemu_version"]
                or "release: " + vm["rust_release"] not in item["rust"].splitlines()
                or item["cpu_model"] != cpu or item["cpu_variant"] != cpu
                or item["execution_profile"] != execution
                or item["reference_environment_match"] is not reference_cpu
                or item["reference_mismatches"] != (["cpu_variant"] if not reference_cpu else [])):
            raise ValueError(f"incorrect outcome or provenance {key}")
        for name in ("fixture", "image", *ARTIFACTS):
            if not re.fullmatch("[0-9a-f]{64}", item[name + "_sha256"]):
                raise ValueError(f"invalid digest for {key} {name}")
        pair = item["fixture_sha256"], item["image_sha256"]
        if fixtures.setdefault((mode, fault), pair) != pair:
            raise ValueError(f"fixture or image changed across profiles {key}")
    if pending or len(set(fixtures.values())) != len(fixtures):
        raise ValueError("missing cases or reused probe identity")


def replay(item, path):
    raw = path.read_bytes()
    if sha256(raw).hexdigest() != item["serial.log_sha256"]:
        raise ValueError(f"serial identity mismatch for {path}")
    validate_log(raw.decode(), item["mode"], item["fault"], item["feature_profile"])


if __name__ == "__main__":
    commit = require_clean_source(ROOT)
    build = ROOT / "build"
    cases = read_matrix(build / "serial-protection-manifests.log")
    check_matrix(cases, commit)
    for case in cases:
        replay(case, build / "serial-protection-{feature_profile}-{mode}-{fault}.log".format(**case))
    if require_clean_source(ROOT) != commit:
        raise ValueError("source changed during review")
    print(f"{commit}: replayed {len(cases)} protection serial assertions")
