# Vector Protocol Bench v2 Protocol

Bench v2 upgrades head-to-head LLM RTS evaluations from 3-game exploratory series to a reproducible, statistically grounded **20-game paired-seed benchmark** with automated reporting and broadcast highlight rendering.

## Protocol Design

1. **Canonical Mirrored Seed Pool (`102-111`, 10 seeds x 2 swapped seats = 20 games):**
   - Every seed is played twice with Seat 0 (Cyan) and Seat 1 (Amber) swapped, canceling spawn geometry and map bias.
   - Seeds `102..111` cover all 6 deterministic biomes (`earth`, `desert`, `lava`, `tropical`, `moon`, `ice_boss`).
2. **Identical Sampling & Lockstep Fairness:**
   - Every seat uses identical sampling parameters (`temperature = 0.6`, `max_tokens = 16384`, `enable_thinking = false` in `config/cluster.local.toml`) and simultaneous lockstep 10-second simulation windows.
   - Every tournament match saves its own isolated per-seat console logs under `<out>/consoles/seed<S>-<A>v<B>/p0.log` and `p1.log` alongside its cryptographic `.vpr` replay.
   - Matches resume cleanly after interruption via `report.json`.
3. **Statistical Rigor (`scripts/bench_v2_report.py`):**
   - **Primary paired-seed scoring (`10` paired outcomes):** Each seed is scored as a paired outcome (`2-0` sweep = win, `1-1` split = tie, `0-2` sweep = loss), with an **exact two-sided paired sign test** across decisive seeds plus a **bootstrap 95% CI on paired score deltas**.
   - **Bradley-Terry Elo + seeded bootstrap 95% CI** (independently verifiable via `vp-arena --rate <out>/report.json`).
   - **Secondary pooled-game stats:** Total game score, **Wilson 95% CI** on win rate, pooled exact binomial p-value, and **seat-symmetry check** (Seat 0 Cyan vs Seat 1 Amber win balance).
   - **Continuous macro/micro KPIs** (mean +/- std): Peak Metal/s, Avg Metal Floated, First Factory time, Time-to-T2, Value Destroyed, Units Lost, Uplinks Captured, APM, Completion Tokens/turn, Decision Latency, and Command Acceptance %.
   - **Emergent RTS Doctrine Telemetry:** Counts of `resume` assists, `repair`, `reclaim`, explicit `attack` focus-fire, individual `move` vs `move_group`, `set_stance`, and `guard` orders mined directly from all `.vpr` replays.
4. **Automated Top-4 Highlight Selection & X.com MP4 Rendering:**
   - Ranks all completed games by an explicit excitement score (battle scale, attrition closeness, Commander assassinations, duration arc, high-tech/micro richness, and seed diversity).
   - Renders the Top 4 games (matching X.com's 4-video post limit) as **1600x900 H.264/AAC broadcast MP4s** (`--director --hud-consoles`, auto-scaled speed targeting ~3:00-3:30 runtime for X.com).

## Running Bench v2

```bash
# Full 20-game mirrored series (Ornith 1.5 122B vs Qwen 3.8 27B) + report + Top 4 MP4s
./scripts/run_bench_v2.sh \
  --entrants "ornith,qwen38" \
  --seeds "102-111" \
  --out "benchmarks/v2-ornith-vs-qwen38" \
  --render-top 4

# Re-run report or MP4 rendering alone on an existing tournament directory
python3 scripts/bench_v2_report.py benchmarks/v2-ornith-vs-qwen38 --render-top 4
```

## Scaling to a Multi-Model Leaderboard (Anchor Gauntlet)

Instead of an expensive all-pairs round robin as new models arrive, designate 2 anchor opponents (such as `ornith` and `qwen38`) and run each new entrant (`deepseek`, `glm`, etc.) across the same canonical `102-111` mirrored pool against the anchors. Bradley-Terry Elo (`vp-arena --rate`) places every model onto one unified rating scale with 95% confidence intervals.

## X.com / Public Posting Rules

- **Primary headline metric:** Lead with the **10 paired-seed outcomes (`W-T-L`)** and the **exact two-sided paired sign test** across decisive (`2-0` / `0-2`) seeds, plus the paired score-delta bootstrap 95% CI. Present the pooled 20-game score, Wilson 95% CI, Bradley-Terry Elo, and Cyan vs Amber seat-symmetry check as secondary supporting stats.
- **Video limit:** Render at most **Top 4** highlight matches (`--render-top 4`), matching X.com's 4-video per post limit.
- **Formatting:** Provide copy/paste plain text (no Markdown `#`, `**`, or backticks) in `<out>/X_LONG_POST.md`, strictly free of em-dashes and en-dashes.
- **Open-source provenance:** Vector Protocol is a 100% clean-room open-source engine (MIT / Apache-2.0); every procedural 3D model, PBR texture, icon, and SFX clip is generated from scratch by `vp-forge`.
