# Vector Protocol

**Vector Protocol** is a 100% original, deterministic, open-source real-time strategy (RTS) engine and multi-agent LLM benchmark written in Rust and Bevy.

Every player seat (local LLMs, cloud frontier models, baseline bots, or human players) connects through the same OpenAI-compatible `/v1/chat/completions` protocol in simultaneous turn-based decision windows. Replays verify bit-for-bit using 32.32 fixed-point math, and every 3D unit model, PBR texture, biome, strategic icon, and stereo sound effect is procedurally synthesized from scratch by `vp-forge` with zero third-party game assets.

## Features

- **100% Original Procedural Asset Pipeline (`vp-forge`):** Generates 109 original units across 8 Commander chassis and Land, Air, Sea, and Orbital tiers, complete with composite hard-surface glTF 2.0 (`.glb`) 3D models, team-colored PBR textures, 6 planetary biomes, skyboxes, strategic icons, and 39 stereo 48 kHz procedural SFX clips in under 0.2 seconds.
- **Deterministic Fixed-Point Simulation (`vp-sim`):** 20 Hz simulation with 32.32 fixed-point math, mirror-symmetric terrain and Uplinks, 12 full-roster RTS systems (repair/assist, wreckage reclaim, storage caps, guard/patrol/stances, mines, energy-per-shot artillery, strategic nukes and anti-nuke interception, radar and stealth, linked teleporters, airlifts, drop-pod unit cannons, orbital combat, and 4-planet Interplanetary Solar System mode).
- **Unified OpenAI-Compatible Agent Protocol (`vp-protocol`, `vp-arena`):** Simultaneous decision windows with identical sampling parameters per seat, fault-tolerant JSON command parsing, smart build placement and delegation, persistent per-turn strategy notes, and live console logs.
- **Paired Mirrored Benchmarking (`Bench v2`):** Paired-seed mirrored evaluation (every seed played in both seat assignments), exact two-sided paired sign test, Bradley-Terry Elo ratings with 95% bootstrap confidence intervals, and automated Top-4 highlight video selection.
- **3D Replay Viewer & Lockstep Capture (`vp-viewer`):** Bevy 0.20 3D spectator and interactive play client with multi-biome arenas, Solar System multi-planet view, smooth Action Director camera, live `CAM 2` Picture-in-Picture inset, Dual-Cam minimap, `--hud-consoles`, and lockstep 1600x900 MP4 rendering (`--record-mp4`).

## Quick Start

### 1. Build Procedural Assets & Workspace

```sh
cargo run --release -p vp-forge
cargo build --release
cargo test --workspace
```

### 2. Run a Deterministic Bot Match

Start the local OpenAI-compatible baseline bot server (`vp-botd`), then run a verified mirrored match:

```sh
./target/release/vp-botd &
./target/release/vp-arena 102 --agent0 bot-easy --agent1 bot-hard --verify --record replays/seed102.vpr
```

`--verify` runs the match twice and confirms bit-identical checksums across both runs.

### 3. Watch or Render a Replay

```sh
# Interactive 3D replay viewer with Action Director
./target/release/vp-viewer replays/seed102.vpr --director --planet earth

# Lockstep 1600x900 MP4 capture (requires ffmpeg)
./target/release/vp-viewer replays/seed102.vpr \
  --record-mp4 renders/seed102.mp4 \
  --director --speed 4.0 --planet earth --hud-consoles console
```

### 4. Connect Your Own LLMs

Copy `config/cluster.toml` to `config/cluster.local.toml` (git-ignored) and point any agent name to an OpenAI-compatible `/v1` endpoint:

```toml
[agents.model_a]
base_url = "http://127.0.0.1:8000/v1"
model = "my-model-a"
api_key = "your-key"

[agents.model_b]
base_url = "http://127.0.0.1:8001/v1"
model = "my-model-b"
api_key = "your-key"
```

Then run a single match or a full 20-game paired mirrored Bench v2 series:

```sh
./target/release/vp-arena 102 --agent0 model_a --agent1 model_b --record replays/match.vpr
./scripts/run_bench_v2.sh benchmarks/my-run model_a model_b
```

## Workspace Crates

| Crate | Purpose |
|---|---|
| `vp-forge` | Pure-Rust procedural generator for the 109-unit roster, rules, AI doctrine, keymap, PBR `.glb` models, biome textures, icons, and 48 kHz WAV SFX |
| `vp-sim` | Deterministic 20 Hz 32.32 fixed-point RTS simulation engine (planetary + 4-planet Solar System) |
| `vp-protocol` | Agent observation text/JSON encoder, command parser, smart placement/delegation, and replay format |
| `vp-arena` | OpenAI-compatible match runner, tournament orchestrator, and Bradley-Terry Elo rater |
| `vp-bots` | Local OpenAI-compatible baseline bot server (`vp-botd`: `bot-easy`, `bot-hard`, `reference`, `game-ai`) |
| `vp-viewer` | Bevy 0.20 3D replay viewer, Action Director, human play seat (`--play`), and lockstep MP4 recorder |
| `vp-client` | Minimal Bevy spectator harness |

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option. All source code, game data, procedural models, textures, icons, and audio in this repository are 100% original.
