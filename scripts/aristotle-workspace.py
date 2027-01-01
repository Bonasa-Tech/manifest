"""Prepare Cargo manifests for the two production crates in the staged upload."""
import sys
import tomllib
from pathlib import Path

import tomli_w


def read(path):
    return tomllib.loads(path.read_text())


def write(path, data):
    path.write_text(tomli_w.dumps(data))


root = Path(sys.argv[1])
manifest = root / "Cargo.toml"
workspace = read(manifest)
members = ["lib", "programs/manifest"]
workspace["workspace"]["members"] = members
workspace["workspace"].pop("exclude", None)
deps = workspace["workspace"]["dependencies"]
certora_deps = {name for name, spec in deps.items()
                if isinstance(spec, dict) and spec.get("path", "").startswith("certora/")}
for name in certora_deps:
    del deps[name]
inherited = set()

for member in members:
    path = root / member / "Cargo.toml"
    crate = read(path)
    crate.pop("dev-dependencies", None)
    for name in certora_deps | {"cvlr"}:
        crate["dependencies"].pop(name, None)
    for feature in ("certora", "certora_vacuity"):
        crate["features"].pop(feature, None)
    crate.get("package", {}).get("metadata", {}).pop("certora", None)
    inherited.update(name for name, spec in crate["dependencies"].items()
                     if isinstance(spec, dict) and spec.get("workspace"))
    write(path, crate)

workspace["workspace"]["dependencies"] = {name: deps[name] for name in deps if name in inherited}
write(manifest, workspace)

# Partition the canonical manifest by shared Rust implementation.
groups = {
    "tree-cancellation": {1, 2, 5, 13, 14, 15},
    "custody-settlement": {6, 7, 8, 9, 10, 11, 12},
    "matching-reverse": {3, 4, 16, 17, 18},
    "quotation-swaps": set(range(19, 29)),
}
properties = read(Path("aristotle.toml"))
requested = properties["requested_properties"]
numbers = [int(key.split("_", 1)[0].removeprefix("r")) for key in requested]
assigned = [number for group in groups.values() for number in group]
if sorted(numbers) != sorted(assigned) or len(set(assigned)) != len(assigned):
    raise ValueError("Each numbered Aristotle result must belong to exactly one group")
group = sys.argv[2]
if group != "all":
    properties["requested_properties"] = {
        key: requested[key] for key, number in zip(requested, numbers) if number in groups[group]
    }
write(root / "aristotle.toml", properties)
