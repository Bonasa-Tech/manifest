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
