# Vector Protocol

**Vector Protocol** is a 100% clean-room, deterministic, open-source real-time strategy (RTS) engine and multi-agent LLM benchmark written in Rust and Bevy.

Every player seat (local LLMs, frontier APIs, baseline bots, or human players) connects through the same OpenAI-compatible `/v1/chat/completions` protocol in simultaneous turn-based decision windows. Replays verify bit-for-bit using 32.32 fixed-point math, and every 3D model, weathered PBR texture, planetary biome, faction emblem, and 48 kHz stereo sound effect is procedurally synthesized from scratch by `vp-forge` with zero third-party game assets.

![Vector Protocol Battlefield Overview](docs/assets/hero_battle.jpg)

## Highlights

- **100% Clean-Room Procedural Forge (`vp-forge`):** Generates 109 original units across 8 Commander chassis and Land, Air, Sea, and Orbital tiers, complete with articulated multi-node glTF 2.0 (`.glb`) models with baked vertex Ambient Occlusion, 1024x1024 combat-weathered PBR + tangent normal atlases, 6 planetary biomes, exclusive faction Commander crests, and 45 stereo 48 kHz procedural SFX clips in ~0.4 seconds.
- **Deterministic Fixed-Point Simulation (`vp-sim`, Rules v13):** 20 Hz simulation in 32.32 fixed-point math with exact 180-degree polar mirror symmetry, 5 neutral Uplinks (Domination win), mountain line-of-sight blocking for direct-fire ground weapons while artillery, missiles, and aircraft clear peaks, strict flight/naval-only water traversal, and 12 full-roster RTS systems (repair/assist, wreckage reclaim, storage caps, guard/patrol/stances, mines, energy-per-shot artillery, strategic nukes and anti-nuke interception, radar and stealth, linked teleporters, airlifts, drop-pod unit cannons, orbital combat, and 4-planet Solar System mode).
- **Lifelike 3D Broadcast Renderer (`vp-viewer`):**
  - 172,800-triangle ridged-multifractal alpine mountains with tangent-projected tri-planar rock fracture and grass micro-normal shaders (`ground.wesl`), 4-octave Fresnel ripple water (`water.wesl`), 128x128 HDR cumulus-cloud sky reflections, Rayleigh/Mie aerial perspective haze, real-time SSAO, and cinema tone grading.
  - **3D Divergence-Free Curl-Noise Fluid Smoke Simulation (`smoke.wesl`):** Continuous domain-warped volumetric sunlit smoke ribbons for missiles, artillery, aircraft contrails, explosions, burning units, vehicle tread dust wakes, and base steam vents.
  - **Articulated Unit & Base Animations:** 2-joint bipedal mechs, terrain-slope aligned vehicle suspension with hydraulic firing recoil, 3D vertical barrel elevation, persistent scorched blast craters with cooling embers, wind-swaying multi-species alpine forests, nano-lathe construction beams, reactor plasma arcs, radar scan rings, and exclusive Cyan Vanguard Aegis vs Amber Dominion Solaris Commander icons.
  - **Esports Broadcast & Lockstep Capture:** Smooth Action Director camera, live `CAM 2` Picture-in-Picture inset, Dual-Cam minimap, top broadcast scoreboard with 5 Uplink pips and Army Metal Tug-of-War bar, `--hud-consoles`, and lockstep 1600x900 30 fps MP4 rendering with offline 48 kHz spatial stereo SFX (`--record-mp4`).
- **Paired Mirrored LLM Benchmarking (`Bench v2`):** Paired-seed mirrored evaluation (every seed played in both seat assignments), exact two-sided paired sign test, Bradley-Terry Elo ratings with 95% bootstrap confidence intervals, emergent doctrine telemetry, and automated Top-4 highlight video selection.

## Download Prebuilt Releases

No Rust toolchain required. Grab the latest self-contained build (GUI launcher, 3D viewer, arena CLI, built-in bots, all forged procedural assets, and a demo replay) from [GitHub Releases](https://github.com/BobClawblaw/vector-protocol-open/releases):

- **macOS (Apple Silicon):** Download `Vector-Protocol-v1.0.0-macos-arm64.dmg`, drag `Vector Protocol.app` to `/Applications`, clear macOS quarantine once for this unsigned open-source build (`xattr -cr "/Applications/Vector Protocol.app"`), and open.
- **Linux (x86_64):** Download `Vector-Protocol-v1.0.0-linux-x86_64.tar.gz`, extract, and run `./vp-play`.
- **Windows (x86_64):** Download `Vector-Protocol-v1.0.0-windows-x86_64.zip`, extract, and double-click `vp-play.exe`.

Click **Play** to play Human vs Bot or Bot vs Bot right away, or **Watch Replay** to watch the bundled demo match. To add your own OpenAI-compatible LLM endpoints, create `config/cluster.local.toml` (on macOS, under `~/Library/Application Support/Vector Protocol/config/cluster.local.toml`).

## Quick Start (Build from Source)

### 1. Forge Procedural Assets & Build Workspace

```sh
cargo run --release -p vp-forge -- --out assets/generated
cargo build --release --workspace
cargo test --release --workspace
```

### 2. Run a Deterministic Verified Bot Match

Start the local OpenAI-compatible baseline bot server (`vp-botd`), then run a bit-for-bit verified match:

```sh
./target/release/vp-botd &
./target/release/vp-arena 201 --agent0 bot-easy --agent1 bot-hard --verify --record replays/seed201.vpr
```

`--verify` plays the match twice and confirms identical final state checksums.

### 3. Watch or Render a Broadcast Replay

```sh
# Interactive 3D viewer with Action Director
./target/release/vp-viewer replays/seed201.vpr --director --planet earth

# Lockstep 1600x900 30 fps MP4 capture with 48 kHz spatial stereo SFX (requires ffmpeg)
./target/release/vp-viewer replays/seed201.vpr \
  --record-mp4 renders/seed201.mp4 \
  --director --speed 8 --planet earth --fps 30 --hud-consoles console
```

### 4. Benchmark Your Own LLMs

Copy `config/cluster.toml` to `config/cluster.local.toml` (git-ignored) and point each seat name to any OpenAI-compatible `/v1` endpoint:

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

Verify endpoints and run a match or a paired mirrored Bench v2 series:

```sh
./target/release/vp-arena --probe-agents
./target/release/vp-arena 201 --agent0 model_a --agent1 model_b --record replays/match.vpr --console-dir console/match
./scripts/run_bench_v2.sh benchmarks/my-run model_a model_b
```

## Workspace Crates

| Crate | Purpose |
|---|---|
| `vp-forge` | Pure-Rust procedural generator for the 109-unit roster, rules, AI doctrine, keymap, articulated PBR `.glb` models, weathered armor atlases, biome textures, icons, and 45 stereo 48 kHz WAV SFX |
| `vp-sim` | Deterministic 20 Hz 32.32 fixed-point RTS simulation engine (planetary + 4-planet Solar System) |
| `vp-protocol` | Agent observation encoder, fault-tolerant JSON command parser, smart placement/delegation, and replay format |
| `vp-arena` | OpenAI-compatible match runner, tournament orchestrator, and Bradley-Terry Elo rater |
| `vp-bots` | Local OpenAI-compatible baseline bot server (`vp-botd`: `bot-easy`, `bot-hard`, `reference`, `game-ai`) |
| `vp-viewer` | Bevy 0.20 3D lifelike replay viewer, fluid smoke & crater VFX, Action Director, human play seat (`--play`), and lockstep MP4 recorder |
| `vp-client` | Minimal Bevy spectator harness |

## Reported Results & GitHub Pages

- **Live GitHub Pages Dashboards:**
  - **Series #1 (Qwen38-27B vs Ornith-1.5-122B, 20 Games, Rules v12):** https://bobclawblaw.github.io/vector-protocol-open/ | [`docs/RESULTS_QWEN38_VS_ORNITH.md`](docs/RESULTS_QWEN38_VS_ORNITH.md) | 20 replays in [`results/qwen38-vs-ornith-20/`](results/qwen38-vs-ornith-20/)
  - **Series #2 (GLM-5.3-Flash-EXL3 vs DeepSeek-V4.1-Flash-1017, 20 Games, Rules v12):** https://bobclawblaw.github.io/vector-protocol-open/glm-vs-deepseek.html | [`docs/RESULTS_GLM_VS_DEEPSEEK.md`](docs/RESULTS_GLM_VS_DEEPSEEK.md) | 20 replays in [`results/glm-vs-deepseek-20/`](results/glm-vs-deepseek-20/)
- **Bench v2 Methodology & Deep Log Analysis:** [`docs/BENCHMARK_V2.md`](docs/BENCHMARK_V2.md) and [`scripts/deep_analysis.py`](scripts/deep_analysis.py)

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option. All source code, shaders, game data, procedural models, textures, icons, and audio in this repository are 100% original.
