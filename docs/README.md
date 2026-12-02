# Docs

Accepted language behavior is in the [specification](../spec/README.md), and
the user guide is in [website/guide/](../website/guide/README.md). This folder
holds everything else.

| Path | Holds |
| --- | --- |
| [compiler/](compiler/ARCHITECTURE.md) | The Rust compiler's design: the [architecture map](compiler/ARCHITECTURE.md) first, then the cross-cutting design docs, including built designs that left future-work (ownership, lowered TIR, SIMD lowering, live execution, package host capabilities). Per-crate designs are `crates/*/DESIGN.md` ([crates table](../crates/README.md)). |
| [future-work/](future-work/README.md) | Designs accepted or proposed but not built; a design moves to `compiler/` or a crate's DESIGN.md once built. Parked work is labelled `parked` on its own GitHub issue. |
| [audit/](audit/) | Logs that are still written: [diagnostic notes](audit/diagnostic-notes.md) (owner rule, 2026-10-08) and the [hd writing log](audit/hd-writing-log.md) ([AGENTS.md](../AGENTS.md#writing-hd-code-model-choice-and-a-feedback-log); the mistake corpus in `bench/metrics/fixtures/mistakes/` cites its rows). Finished audits are deleted; git history keeps them. |
| [use-scenarios.md](use-scenarios.md) | The two product scenarios and the needs that shape the design. |
| [examples.tsv](examples.tsv) | The inventory of `hd` code fences in the root README, `website/guide`, `website/tour` and `docs/compiler`, which `crates/hd_driver/tests/conformance/examples.rs` checks. |
