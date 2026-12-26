"""Deterministic offline package origins for the console and its host tools."""
from hashlib import sha256
from pathlib import Path
import re
import tomllib

REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
TOOLS = ("coverage-fuzz", "ownership_model", "parser-stress")
OUTPUT = "docs/RELEASE_DEPENDENCIES.tsv"


def digest(data):
    return sha256(data).hexdigest()


def packages(raw, local):
    lock = tomllib.loads(raw.decode())
    if lock["version"] != 4 or not lock["package"]:
        raise ValueError("expected a nonempty Cargo lockfile v4")
    seen = set()
    for item in lock["package"]:
        name, version = item["name"], item["version"]
        if not (re.fullmatch(r"[\w-]+", name) and re.fullmatch(r"[\w.+-]+", version)):
            raise ValueError("invalid package name or version")
        if "source" in item:
            if item["source"] != REGISTRY or not re.fullmatch("[0-9a-f]{64}", item["checksum"]):
                raise ValueError(f"unreviewed origin or invalid checksum for {name}")
            origin, checksum = REGISTRY, item["checksum"]
        else:
            if "checksum" in item or (name, version) not in local:
                raise ValueError(f"unrecognized local dependency {name} {version}")
            origin, checksum = local[name, version]
        key = name, version, origin
        if key in seen:
            raise ValueError(f"duplicate package {key}")
        seen.add(key)
        yield (*key, checksum)


def inventory(root):
    workspace = (root / "Cargo.toml").read_bytes()
    members = tomllib.loads(workspace.decode())["workspace"]["members"]
    local = {}
    for directory in [*members, *(f"tools/{tool}" for tool in TOOLS)]:
        path = f"{directory}/Cargo.toml"
        raw = (root / path).read_bytes()
        package = tomllib.loads(raw.decode())["package"]
        key = package["name"], package["version"]
        if key in local:
            raise ValueError(f"ambiguous local package {key}")
        local[key] = path, digest(raw)

    lines = [f"# Cargo.toml {digest(workspace)}"]
    rows = {}
    for path in ["Cargo.lock", *(f"tools/{tool}/Cargo.lock" for tool in TOOLS)]:
        raw = (root / path).read_bytes()
        lines.append(f"# {path} {digest(raw)}")
        for package in packages(raw, local):
            rows.setdefault(package, []).append(path)
    growth = root / "kernel/growth"
    notice = (growth / "PROVENANCE.md").read_bytes()
    lines.append(f"# kernel/growth/PROVENANCE.md {digest(notice)}")
    for name in ("lfs.c", "lfs.h", "lfs_util.c", "lfs_util.h", "LICENSE.md"):
        checksum = digest((growth / name).read_bytes())
        if notice.decode().splitlines().count(f"{checksum}  {name}") != 1:
            raise ValueError(f"littlefs provenance mismatch for {name}")
        lines.append(f"# kernel/growth/{name} {checksum}")
    lines.append("name\tversion\torigin\tsha256\tlockfiles")
    for key, paths in sorted(rows.items()):
        lines.append("\t".join((*key, ",".join(paths))))
    return ("\n".join(lines) + "\n").encode()


def check_inventory(root):
    if inventory(root) != (root / OUTPUT).read_bytes():
        raise ValueError("stale dependency inventory, review tools/check_release.py --write-inventory")


def write_inventory(root):
    from tempfile import NamedTemporaryFile

    data = inventory(root)
    destination = root / OUTPUT
    temporary = NamedTemporaryFile(dir=destination.parent, delete=False)
    path = Path(temporary.name)
    try:
        with temporary:
            temporary.write(data)
        path.replace(destination)
    finally:
        path.unlink(missing_ok=True)
