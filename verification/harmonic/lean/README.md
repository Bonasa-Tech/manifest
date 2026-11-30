# Manifest Lean statement catalog

Start with the [verification report](../report.md), the [section summaries](Manifest/Properties.lean) or the [case index](index.md). [Manifest.lean](Manifest.lean) is the aggregate module.

The project contains proposition definitions, operation signatures and their mathematical dependencies. The complete conditions and outcomes of each proved result are retained. A standalone build checks that the statements are well formed; the implementation proofs and their checked correspondence supply the correctness evidence.

Run `lake build` from this directory with the supplied `lean-toolchain`, `lakefile.toml` and `lake-manifest.json`. The dependency revisions are pinned.
