# Contributing to Vector Protocol

Thank you for your interest in contributing to **Vector Protocol**!

## Clean-Room & Licensing Policy

Vector Protocol is a **100% clean-room open-source project** dual-licensed under MIT and Apache-2.0.

- All code, shaders, procedural 3D models, PBR textures, icons, and audio must be original work.
- Do not submit third-party game assets, copyrighted art/audio, or scraped proprietary data.
- Binary procedural assets (`assets/generated/models/`, `textures/`, `audio/`, `ui/`) are git-ignored and regenerated locally in under 1 second via:

```sh
cargo run --release -p vp-forge -- --out assets/generated
```

## Determinism & Mirror-Fairness Requirements

Every simulation change in `crates/vp-sim` must preserve:

1. **Bit-identical determinism:** `vp-arena <seed> --agent0 bot-easy --agent1 bot-hard --verify` must print `IDENTICAL`.
2. **Exact mirror symmetry:** `cargo test --release -p vp-sim --test mirror` must pass (Seat 1 stays the exact 180-degree polar-axis mirror of Seat 0).
3. **Rules version pin:** If a simulation change alters gameplay outcomes, bump `vp_sim::RULES_VERSION` and update the checksum pin in `crates/vp-sim/tests/rules_version.rs` together.

## Running Tests Before Opening a PR

```sh
cargo run --release -p vp-forge -- --out assets/generated
cargo test --release --workspace
```
