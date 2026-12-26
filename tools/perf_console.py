"""Repeat normal cold/warm console measurements on the named TCG profile.

All durations are host monotonic serial wall time, including scheduling and
transport. CPU/RSS are the QEMU host process, never guest execution attribution.
Run only from a clean commit. Writable disks live in TemporaryDirectory.
"""
from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import select
import socket
import statistics
import subprocess
import tempfile
import threading
import time

from reference_vm import environment, load_profile, qemu_args
from test_exception_entry import firmware_path, require_clean_source
from test_scripting import disk_fixture

BYTE_LIMIT = 1024 * 1024
DEADLINE = 120
DATA = "Z" * 128


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def numeric(line, marker, names):
    parts = line.split()
    if not parts or parts[0] != marker:
        raise ValueError("wrong metric marker")
    fields = {}
    for part in parts[1:]:
        key, separator, value = part.partition("=")
        if not separator or key in fields or not re.fullmatch(r"[0-9]+", value):
            raise ValueError("malformed/duplicate metric")
        fields[key] = int(value)
    if fields.keys() != set(names.split()):
        raise ValueError("missing/unknown metric")
    return fields


def decode_rusage(values, numer, denom):
    if len(values) != 12 or numer <= 0 or denom <= 0:
        raise ValueError("invalid Darwin resource/timebase record")
    return {"method": "proc_pid_rusage RUSAGE_INFO_V0; Mach absolute time",
            "raw_u64": list(values), "timebase_numer": numer, "timebase_denom": denom,
            "cpu_seconds": (values[2] + values[3]) * numer / denom / 1e9,
            "rss_kib": values[8] / 1024,
            "package_idle_wakeups": values[4], "interrupt_wakeups": values[5]}


def linux_sample(stat, ticks, page):
    # /proc/PID/stat field 2 may contain spaces and closing parentheses.
    _, separator, tail = stat.rpartition(")")
    fields = tail.split()
    if not separator or len(fields) < 22 or ticks <= 0 or page <= 0:
        raise ValueError("invalid Linux resource sample")
    user, system, rss = (int(fields[i]) for i in (11, 12, 21))
    if min(user, system) < 0 or rss <= 0:
        raise ValueError("invalid CPU or RSS counter")
    return {"method": "/proc/PID/stat", "user_ticks": user, "system_ticks": system,
            "rss_pages": rss, "ticks_per_second": ticks, "page_bytes": page,
            "cpu_seconds": (user + system) / ticks, "rss_kib": rss * page / 1024}


def cpu_sample(pid):
    if platform.system() == "Linux":
        return linux_sample(Path(f"/proc/{pid}/stat").read_text(),
                            os.sysconf("SC_CLK_TCK"), os.sysconf("SC_PAGE_SIZE"))
    if platform.system() != "Darwin":
        raise ValueError("this host-process sampler requires macOS proc_pid_rusage")
    # Local SDK sys/resource.h: v0 is UUID[16] followed by ten uint64 fields.
    # CPU time is Mach absolute units, converted with this host's timebase.
    libproc = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)
    query = libproc.proc_pid_rusage
    query.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
    query.restype = ctypes.c_int
    values = (ctypes.c_uint64 * 12)()
    if query(pid, 0, ctypes.byref(values)) != 0:
        raise OSError(ctypes.get_errno(), "proc_pid_rusage failed")
    system = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
    timebase = (ctypes.c_uint32 * 2)()
    if system.mach_timebase_info(ctypes.byref(timebase)) != 0:
        raise ValueError("mach_timebase_info failed")
    return decode_rusage(values, *timebase)


def host_identity():
    if platform.system() == "Linux":
        return {"platform": platform.platform(), "machine": platform.machine(),
                "cpu": Path("/proc/cpuinfo").read_text().split("\n\n")[0],
                "mem_total": Path("/proc/meminfo").read_text().splitlines()[0]}
    lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib", use_errno=True)
    result = {"platform": platform.platform(), "machine": platform.machine()}
    for key, binary in (("machdep.cpu.brand_string", False), ("hw.model", False), ("hw.memsize", True)):
        size = ctypes.c_size_t(256)
        value = ctypes.create_string_buffer(256)
        if lib.sysctlbyname(key.encode(), value, ctypes.byref(size), None, 0) != 0:
            raise OSError(ctypes.get_errno(), "host identity unavailable: " + key)
        raw = value.raw[:size.value]
        result[key] = int.from_bytes(raw, "little") if binary else raw.rstrip(b"\0").decode("ascii")
    return result


class EchoServices:
    """Bounded local echo fixtures; only the loopback interface is bound."""
    def __init__(self, tcp_port=18080, udp_port=18081):
        self.tcp_port, self.udp_port = tcp_port, udp_port

    def __enter__(self):
        self.stop = threading.Event()
        self.sockets = []
        self.threads = []
        try:
            for kind, port in ((socket.SOCK_DGRAM, self.udp_port), (socket.SOCK_STREAM, self.tcp_port)):
                channel = socket.socket(socket.AF_INET, kind)
                self.sockets.append(channel)
                channel.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                channel.bind(("127.0.0.1", port))
                channel.settimeout(0.1)
                if kind == socket.SOCK_STREAM:
                    channel.listen(1)
                worker = threading.Thread(target=self.serve, args=(channel, kind), daemon=True)
                worker.start()
                self.threads.append(worker)
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def serve(self, channel, kind):
        while not self.stop.is_set():
            try:
                if kind == socket.SOCK_DGRAM:
                    payload, peer = channel.recvfrom(129)
                    if payload == DATA.encode():
                        channel.sendto(payload, peer)
                else:
                    connection, _ = channel.accept()
                    with connection:
                        connection.settimeout(2)
                        payload = bytearray()
                        while len(payload) < 128 and not self.stop.is_set():
                            chunk = connection.recv(128 - len(payload))
                            if not chunk:
                                break
                            payload.extend(chunk)
                        if payload == DATA.encode():
                            connection.sendall(payload)
            except (OSError, TimeoutError):
                continue

    def __exit__(self, *_):
        self.stop.set()
        for channel in self.sockets:
            channel.close()
        for worker in self.threads:
            worker.join(timeout=3)
            if worker.is_alive():
                raise RuntimeError("echo fixture did not stop")


class Session:
    def __init__(self, root, directory, disk):
        self.root, self.directory = root, directory
        profile = load_profile(root)
        args = qemu_args(root=root) + ["-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
            "-drive", profile["boot_drive"] + ",file=build/genos.img", "-device", profile["storage_controller"],
            "-drive", f"if=none,id=genos-data,format=raw,file={disk}", "-device", profile["storage_device"],
            "-netdev", profile["network_backend"], "-device", profile["network_device"],
            "-display", "none", "-monitor", "none", "-serial", "stdio"]
        directory.mkdir()
        (directory / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
        self.serial = (directory / "serial.bin").open("wb")
        self.stderr = (directory / "qemu.txt").open("wb")
        self.pending = bytearray()
        self.total = 0
        self.events = []
        self.started = time.monotonic_ns()
        try:
            self.guest = subprocess.Popen(args, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                          stderr=self.stderr)
        except BaseException:
            self.serial.close()
            self.stderr.close()
            raise

    def close(self):
        self.guest.terminate()
        try:
            self.guest.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.guest.kill()
            self.guest.wait(timeout=5)
        finally:
            self.guest.stdin.close()
            self.guest.stdout.close()
            self.serial.close()
            self.stderr.close()
            (self.directory / "events.json").write_text(json.dumps(self.events, indent=2) + "\n")

    def receive(self, deadline):
        if self.guest.poll() is not None:
            raise RuntimeError("QEMU exited before response")
        if time.monotonic() > deadline:
            raise TimeoutError("serial deadline")
        ready, _, _ = select.select([self.guest.stdout], [], [], 0.01)
        if not ready:
            return
        chunk = os.read(self.guest.stdout.fileno(), 4096)
        if not chunk:
            raise RuntimeError("serial ended before response")
        self.total += len(chunk)
        if self.total > BYTE_LIMIT:
            raise ValueError("serial byte budget exceeded")
        self.serial.write(chunk)
        self.serial.flush()
        self.pending.extend(chunk)

    def line(self, deadline):
        while b"\n" not in self.pending:
            self.receive(deadline)
        raw, _, rest = self.pending.partition(b"\n")
        self.pending[:] = rest
        text = raw.decode("ascii").rstrip("\r")
        # Bracketed paste setup precedes a newline on normal startup.
        text = text.replace("\x1b[?2004h", "").replace("\x1b[?2004l", "")
        self.events.append({"elapsed_ns": time.monotonic_ns() - self.started, "line": text})
        if any(token in text for token in ("KERNEL PANIC", "BOOTLOADER_PANIC", "EXCEPTION_FATAL",
                "RECOVERY_CONSOLE_READY", "PERF_FAILED", "PERF_NET_FAILED", "userspace lifecycle error")):
            raise ValueError("guest failure: " + text)
        return text

    def prompt(self, deadline):
        while len(self.pending) < len(b"genos> "):
            self.receive(deadline)
        if self.pending != b"genos> ":
            raise ValueError("unexpected prompt bytes: " + repr(self.pending))
        self.pending.clear()

    def ready(self):
        deadline = time.monotonic() + DEADLINE
        seen = []
        while True:
            line = self.line(deadline)
            seen.append(line)
            if line == "NORMAL_SHELL_READY":
                break
        if seen.count("BOOT_MODE normal") != 1 or seen.count("GENOS_READY") != 1:
            raise ValueError("wrong boot policy/readiness")
        self.prompt(deadline)

    def send(self, data):
        self.guest.stdin.write(data)
        self.guest.stdin.flush()

    def command(self, command, expected, *, ordered=True):
        started = time.monotonic_ns()
        self.events.append({"elapsed_ns": started - self.started, "command": command})
        self.send((command + "\r").encode())
        deadline = time.monotonic() + DEADLINE
        lines, remaining, times = [], list(expected), {}
        while remaining:
            line = self.line(deadline)
            lines.append(line)
            matches = [item for item in remaining if line == item or item.endswith("*") and line.startswith(item[:-1])]
            if matches:
                if ordered and matches[0] != remaining[0]:
                    raise ValueError("out-of-order command evidence")
                item = matches[0]
                remaining.remove(item)
                times[item] = time.monotonic_ns() - started
            elif any(line == item or item.endswith("*") and line.startswith(item[:-1]) for item in expected):
                raise ValueError("duplicate command evidence")
        self.prompt(deadline)
        elapsed = time.monotonic_ns() - started
        return {"wall_ms": elapsed / 1e6, "lines": lines, "response_ns": times}

    def input_echo(self, nonce):
        deadline = time.monotonic() + DEADLINE
        started = time.monotonic_ns()
        self.send(b"e")
        while not self.pending:
            self.receive(deadline)
        if self.pending != b"e":
            raise ValueError("unexpected single-key echo")
        elapsed = (time.monotonic_ns() - started) / 1e6
        self.events.append({"elapsed_ns": time.monotonic_ns() - self.started,
                            "input_byte": "e", "echo_wall_ms": elapsed})
        self.pending.clear()
        self.send(("cho " + nonce + "_KEY\r").encode())
        while self.line(deadline) != nonce + "_KEY":
            pass
        self.prompt(deadline)
        return elapsed

    def memory(self):
        result = self.command("mem", ["consistent=yes", "owner_limit=*"])
        samples = [re.fullmatch(r"frames_total=(\d+) live=(\d+) free=(\d+)", line) for line in result["lines"]]
        samples = [tuple(map(int, match.groups())) for match in samples if match]
        if len(samples) != 1 or samples[0][0] != samples[0][1] + samples[0][2]:
            raise ValueError("invalid guest frame sample")
        return {"total": samples[0][0], "live": samples[0][1], "free": samples[0][2]}

    def metrics(self):
        result = self.command("cat /PERF.STATUS", ["PERF_QUEUE *"])
        schema = {"PERF_CLOCK": "ticks timer_irqs",
                  "PERF_DEVICE": "keyboard_irqs mouse_irqs network_irqs",
                  "PERF_IDLE": "polls wakes",
                  "PERF_TIME": "poll total",
                  "PERF_MASKED": "samples max_tsc",
                  "PERF_IRQ": "irq_samples irq_max_tsc",
                  "PERF_MEMORY": "stack_bytes reserved_dma_bytes",
                  "PERF_NET": "active_streams pending_syns max_buffered queue_capacity",
                  "PERF_QUEUE": "rx_batch_max tx_outstanding_max"}
        output = {}
        for marker, names in schema.items():
            records = [line for line in result["lines"] if line.startswith(marker + " ")]
            if len(records) != 1:
                raise ValueError("missing/duplicate guest snapshot: " + marker)
            output[marker] = numeric(records[0], marker, names)
        return output


SPAN_KINDS = ("CLI", "GATE", "SYS", "IRET", "DROP")
U64_MAX = (1 << 64) - 1


def idle_activity(before, after):
    def delta(row, key):
        start, end = before[row][key], after[row][key]
        if not 0 <= start < end < U64_MAX:
            raise ValueError("stalled, regressed or exhausted idle counter: " + key)
        return end - start

    polls = delta("PERF_IDLE", "polls")
    wakes = delta("PERF_IDLE", "wakes")
    poll = delta("PERF_TIME", "poll")
    total = delta("PERF_TIME", "total")
    # Allow one idle run already in progress at the first sample.
    if wakes > polls + 1 or poll > total:
        raise ValueError("inconsistent terminal activity")
    return {"idle_timer_irqs": delta("PERF_CLOCK", "timer_irqs"),
            "idle_guest_polls": polls, "idle_guest_dispatch_wakes": wakes,
            "idle_guest_poll_tsc": poll, "idle_guest_loop_tsc": total,
            "idle_guest_poll_percent": 100 * poll / total}


def read_spans(session):
    markers = ["SPAN_" + kind for kind in SPAN_KINDS]
    result = session.command("cat /SPAN.STATUS", [marker + " *" for marker in markers])
    lines = [line for line in result["lines"] if line.startswith("SPAN_")]
    if len(lines) != len(markers):
        raise ValueError("incomplete or duplicate span evidence")
    return {kind: numeric(line, marker, "n inner upper")
            for kind, marker, line in zip(SPAN_KINDS, markers, lines, strict=True)}


def check_spans(before, after, limit):
    # Maxima are cumulative since the first STI. Never subtract two maxima.
    summary = {}
    for kind in SPAN_KINDS:
        first, last = before[kind], after[kind]
        for row in (first, last):
            if not (0 <= row["n"] < U64_MAX and 0 <= row["inner"] <= row["upper"] < U64_MAX
                    and (row["n"] > 0 or row["upper"] == 0)):
                raise ValueError("invalid or exhausted span counters: " + kind)
        count = last["n"] - first["n"]
        if (count <= 0 or last["inner"] < first["inner"] or last["upper"] < first["upper"]
                or last["upper"] == 0):
            raise ValueError("missing progress or regressed span: " + kind)
        if limit is not None and last["upper"] > limit:
            raise ValueError(f"{kind} upper TSC {last['upper']} exceeds budget {limit}")
        prefix = "span_" + kind.lower()
        summary[prefix + "_count"] = count
        summary[prefix + "_inner_max_tsc"] = last["inner"]
        summary[prefix + "_upper_max_tsc"] = last["upper"]
    total = sum(summary["span_" + kind + "_count"] for kind in ("cli", "gate", "sys"))
    if max(summary["span_iret_count"], summary["span_drop_count"]) > total:
        raise ValueError("more tagged spans than origins")
    # The measured interval includes 128 checked pings plus eight exchanges
    # per protocol. WC is reclaimed before the separate pipeline is launched.
    if summary["span_sys_count"] < 128 + 8 + 8 or summary["span_drop_count"] < 2:
        raise ValueError("span counts cannot cover the checked workload")
    return summary


def spread(values):
    if len(values) < 3 or any(type(value) not in (int, float) or not math.isfinite(value) or value < 0 for value in values):
        raise ValueError("require at least three nonnegative samples")
    return {"n": len(values), "min": min(values), "median": statistics.median(values),
            "max": max(values), "range": max(values) - min(values)}


def run_sample(root, directory, disk, nonce, span_limit=None):
    session = Session(root, directory, disk)
    result = {"data_image_initial_sha256": digest(disk)}
    try:
        session.ready()
        # Readiness ends after a nonce is returned by the actual input owner.
        session.command("echo " + nonce, [nonce])
        result["cold_launch_to_input_roundtrip_ms"] = (time.monotonic_ns() - session.started) / 1e6
        session.command("echo WARMUP", ["WARMUP"])
        baseline = session.memory()
        before = session.metrics()
        cpu_before = cpu_sample(session.guest.pid)
        idle_started = time.monotonic_ns()
        # No guest commands run in this measured two-second interval.
        time.sleep(2)
        cpu_after = cpu_sample(session.guest.pid)
        result["idle_wall_seconds"] = (time.monotonic_ns() - idle_started) / 1e9
        after = session.metrics()
        result["idle"] = {"before": before, "after": after, "host_before": cpu_before, "host_after": cpu_after}
        result["idle_qemu_cpu_percent"] = (cpu_after["cpu_seconds"] - cpu_before["cpu_seconds"]) / result["idle_wall_seconds"] * 100
        result["idle_qemu_rss_kib"] = cpu_after["rss_kib"]
        if "package_idle_wakeups" in cpu_before:
            result["idle_host_package_wakeups"] = cpu_after["package_idle_wakeups"] - cpu_before["package_idle_wakeups"]
            result["idle_host_interrupt_wakeups"] = cpu_after["interrupt_wakeups"] - cpu_before["interrupt_wakeups"]
        result.update(idle_activity(before, after))
        result["single_key_echo_ms"] = session.input_echo(nonce)
        result["input_command_echo_ms"] = session.command("echo " + nonce + "_INPUT", [nonce + "_INPUT"])["wall_ms"]
        result["spans_before"] = read_spans(session)
        result["denied_write"] = session.command("write /PERF.STATUS invalid", ["file change denied; use /USER/FILE"])
        ping = session.command("perfping", ["PERF_BEGIN timing=host_serial_wall",
            "PERF_SYSCALL operations=128 correct=true", "PERF_OK"])
        stream = session.command("perfstream", ["PERF_STREAM_BEGIN",
            "PERF_STREAM rounds=128 bytes=4096 correct=true",
            "PERF_CHECKS capacity=32 full=blocked empty=blocked stale=denied cleanup=reused", "PERF_OK"])
        result["ping128_command_wall_ms"] = ping["wall_ms"]
        result["stream128_command_wall_ms"] = stream["wall_ms"]
        result["guest_probe"] = {"ping": ping, "stream": stream}
        result["storage_write_ack_ms"] = session.command("write /USER/OUT " + nonce, ["file written"])["wall_ms"]
        result["storage_reopen_read_ms"] = session.command("cat /USER/OUT", [nonce])["wall_ms"]
        launched = time.monotonic_ns()
        result["process"] = session.command("wc /USER/IN", ["job 1 started *", "lines=0 words=1 bytes=128"], ordered=False)
        session.command("help", ["Use /USER/... for files; JOB is the number shown by run or ps."])
        session.command("wait 1", ["reaped job 1 exited status=0"])
        result["process_launch_execute_reap_ms"] = (time.monotonic_ns() - launched) / 1e6
        result["pipeline_128_bytes_ms"] = session.command("cat < /USER/IN | cat > /USER/OUT", ["pipeline stages=0,0", "pipeline status=0"])["wall_ms"]
        session.command("cat /USER/OUT", [DATA[:80], DATA[80:]])
        result["pipeline_payload_bytes_per_second"] = 128000 / result["pipeline_128_bytes_ms"]
        result["stream_payload_bytes_per_second"] = 4096000 / stream["wall_ms"]
        cpu_net_before = cpu_sample(session.guest.pid)
        result["network_probe"] = {}
        for protocol in ("UDP", "TCP"):
            probe = session.command("perf" + protocol.lower(), [f"PERF_{protocol}_BEGIN",
                f"PERF_{protocol} rounds=8 bytes=1024 correct=true", "PERF_NET_OK"])
            result["network_probe"][protocol.lower()] = probe
            elapsed = probe["wall_ms"] / 1000
            result[protocol.lower() + "_8x128_command_wall_ms"] = probe["wall_ms"]
            result[protocol.lower() + "_payload_bytes_per_second"] = 1024 / elapsed
        cpu_net_after = cpu_sample(session.guest.pid)
        result["network_host_samples"] = {"before": cpu_net_before, "after": cpu_net_after}
        result["network_qemu_cpu_seconds"] = cpu_net_after["cpu_seconds"] - cpu_net_before["cpu_seconds"]
        result["resource_baseline"] = baseline
        result["resource_after"] = session.memory()
        if result["resource_after"] != baseline:
            raise ValueError("guest frame baseline changed after cleanup")
        result["spans_after"] = read_spans(session)
        result.update(check_spans(result["spans_before"], result["spans_after"], span_limit))
        result["final_metrics"] = session.metrics()
        result["guest_live_frames"] = baseline["live"]
        result["masked_callback_samples"] = result["final_metrics"]["PERF_MASKED"]["samples"]
        result["masked_callback_max_tsc"] = result["final_metrics"]["PERF_MASKED"]["max_tsc"]
        result["irq_callback_max_tsc"] = result["final_metrics"]["PERF_IRQ"]["irq_max_tsc"]
        result["rx_batch_high_water"] = result["final_metrics"]["PERF_QUEUE"]["rx_batch_max"]
        result["tx_outstanding_high_water"] = result["final_metrics"]["PERF_QUEUE"]["tx_outstanding_max"]
        result["network_stack_bytes"] = result["final_metrics"]["PERF_MEMORY"]["stack_bytes"]
        result["network_reserved_dma_bytes"] = result["final_metrics"]["PERF_MEMORY"]["reserved_dma_bytes"]
        if result["final_metrics"]["PERF_NET"]["active_streams"] or result["final_metrics"]["PERF_NET"]["pending_syns"]:
            raise ValueError("network slots not reclaimed")
        # A native guest reboot uses the same QEMU process and data volume.
        warm_started = time.monotonic_ns()
        session.send(b"reboot\r")
        session.ready()
        session.command("echo " + nonce + "_WARM", [nonce + "_WARM"])
        result["warm_guest_reboot_to_input_roundtrip_ms"] = (time.monotonic_ns() - warm_started) / 1e6
        session.command("cat /USER/OUT", [DATA[:80], DATA[80:]])
        result["post_reboot_memory"] = session.memory()
        result["data_image_final_sha256"] = digest(disk)
        return result
    finally:
        session.close()
        (directory / "sample.json").write_text(json.dumps(result, indent=2) + "\n")


def evaluate_budgets(proposal, profile, summaries):
    if proposal["profile"] != profile or not proposal["metrics"]:
        raise ValueError("wrong or empty performance budget")
    metrics = dict(proposal["metrics"])
    metrics["masked_callback_max_tsc"] = {"ceiling": proposal["sampled_masked_callback_ceiling_raw_tsc"]}
    violations = []
    for name, spec in metrics.items():
        limits = {"floor", "ceiling"} & spec.keys()
        if len(limits) != 1 or name not in summaries:
            raise ValueError("missing sample or invalid limit for " + name)
        kind = limits.pop()
        limit = spec[kind]
        if type(limit) not in (int, float) or not math.isfinite(limit) or limit <= 0:
            raise ValueError("invalid performance limit")
        observed = summaries[name]["min" if kind == "floor" else "max"]
        if (kind == "floor" and observed < limit) or (kind == "ceiling" and observed > limit):
            violations.append({"metric": name, kind: limit, "observed": observed})
    return violations


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--span-limit-tsc", type=int,
                        help="reject any cumulative enclosing maximum above this raw TSC value")
    parser.add_argument("--budgets", type=Path, help="predeclared console metric limits")
    args = parser.parse_args()
    if args.span_limit_tsc is not None and not 0 < args.span_limit_tsc < U64_MAX:
        parser.error("span limit must be positive and below u64::MAX")
    if not 3 <= args.samples <= 100:
        parser.error("samples must be 3..100")
    root = Path(__file__).resolve().parents[1]
    commit = require_clean_source(root)
    args.output.mkdir(parents=True, exist_ok=False)
    record = {"status": "incomplete", "commit": commit, "source_clean": True, "samples": [],
        "host": {},
        "profile": "genos-q35-tcg-v4-perf-release-v2", "clock": "host monotonic serial wall; raw TCG TSC only in snapshots",
        "cache_policy": "cold=fresh QEMU process/fresh seeded disk; warm=guest reboot/same process+disk; host caches not evicted",
        "idle_policy": "guest poll TSC and dispatch resumptions include snapshot commands; no HLT; host QEMU CPU/RSS",
        "budgets": {"seconds_per_response": DEADLINE, "serial_bytes_per_vm": BYTE_LIMIT,
                    "idle_seconds": 2, "samples": args.samples,
                    "span_upper_tsc": args.span_limit_tsc}, "failures": []}
    try:
        if args.budgets:
            raw = args.budgets.read_bytes()
            record["limits_sha256"] = hashlib.sha256(raw).hexdigest()
            record["limits"] = json.loads(raw)
        record["host"] = host_identity()
        record["environment"] = environment(firmware_path(), root)
        if not record["environment"]["reference_environment_match"]:
            raise ValueError("reference environment mismatch")
        with (args.output / "build.txt").open("w") as build:
            subprocess.run(["cargo", "xtask", "build-perf"], cwd=root, stdout=build, stderr=subprocess.STDOUT,
                           check=True, timeout=600)
        record["image_sha256"] = digest(root / "build/genos.img")
        with tempfile.TemporaryDirectory(prefix="genos-performance-") as temporary, EchoServices():
            disk = Path(temporary) / "data.img"
            for index in range(args.samples):
                disk.write_bytes(disk_fixture({"IN": DATA.encode(), "OUT": b"old"}))
                sample = run_sample(root, args.output / f"sample-{index + 1:03d}", disk, "PERF_" + str(time.time_ns()),
                                    args.span_limit_tsc)
                record["samples"].append(sample)
                if require_clean_source(root) != commit or digest(root / "build/genos.img") != record["image_sha256"]:
                    raise ValueError("source/image changed during measurement")
        keys = [key for key, value in record["samples"][0].items() if type(value) in (int, float)]
        record["spread"] = {key: spread([sample[key] for sample in record["samples"]]) for key in keys}
        if args.budgets:
            record["violations"] = evaluate_budgets(record["limits"], record["profile"], record["spread"])
            if record["violations"] or digest(args.budgets) != record["limits_sha256"]:
                raise ValueError("performance limits exceeded or changed")
        record["status"] = "passed"
    except BaseException as error:
        record["status"] = "failed"
        record["failures"].append(f"{type(error).__name__}: {error}")
        raise
    finally:
        record["files_sha256"] = {str(p.relative_to(args.output)): digest(p)
                                  for p in args.output.rglob("*") if p.is_file()}
        (args.output / "manifest.json").write_text(json.dumps(record, indent=2) + "\n")
        print(f"PERFORMANCE status={record['status']} evidence={args.output}", flush=True)


if __name__ == "__main__":
    main()
