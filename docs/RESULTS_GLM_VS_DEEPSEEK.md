# Vector Protocol Bench v2: Reported Results (GLM-5.3-Flash-EXL3 vs DeepSeek-V4.1-Flash-1017, 20 Games)

## 1. Executive Summary & Statistical Headline

- **Series:** 20 mirrored games across 10 paired seeds (201 to 210), identical Protocol v4 / Rules v12, temperature 0.6, `enable_thinking = false`, simultaneous 10 s lockstep windows.
- **Primary Paired-Seed Result (GLM-5.3-Flash-EXL3 vs DeepSeek-V4.1-Flash-1017):** **3-4-3** (3 glm 2-0 sweeps, 4 1-1 splits, 3 deepseek 2-0 sweeps).
  - Exact two-sided paired sign test across 6 decisive seeds: **p = 1.0000**.
  - Seeded 5,000-iteration bootstrap 95% CI on paired score delta (glm - deepseek): **[-1.00, +1.00]** games per seed.
- **Pooled 20-Game Record:** GLM-5.3-Flash-EXL3 **10W-10L-0D** (10.0/20, 50.0%, Wilson 95% CI [29.9%, 70.1%], pooled binomial p = 1.0000).
- **Bradley-Terry Elo (5,000-iter bootstrap 95% CI):**
  - **GLM-5.3-Flash-EXL3:** **1500.0** (95% CI: 1430 to 1570)
  - **DeepSeek-V4.1-Flash-1017:** **1500.0** (95% CI: 1430 to 1570)
- **Seat-Symmetry Fairness Check:** Seat 0 (Cyan) won **6**, Seat 1 (Amber) won **14**, Draws **0** (two-sided binomial p = 0.1153).

## 2. Victory Modes

| Win Reason | Total | GLM-5.3-Flash-EXL3 Wins | DeepSeek-V4.1-Flash-1017 Wins |
|---|---:|---:|---:|
| commander | 17 | 9 | 8 |
| domination | 3 | 1 | 2 |

## 3. Continuous Macro, Micro, and Efficiency Telemetry (Mean +/- Std across 20 Games)

| Metric | GLM-5.3-Flash-EXL3 | DeepSeek-V4.1-Flash-1017 |
|---|---:|---:|
| Peak Metal Income (M/s) | 189.3 +/- 31.4 | 220.8 +/- 66.6 |
| First Factory Time (s) | 75.8 +/- 21.2 | 73.3 +/- 14.8 |
| Time to First T2 Factory (s) | 5.0 +/- 8.9 | 0.0 +/- 0.0 |
| T2 Factories Queued / Game | 1.95 +/- 1.19 | 2.15 +/- 0.59 |
| Units Built / Game | 182.8 +/- 75.4 | 178.3 +/- 74.9 |
| Units Lost / Game | 184.3 +/- 89.1 | 185.4 +/- 110.6 |
| Metal Value Destroyed / Game | 39420 +/- 28396 | 34156 +/- 19042 |
| Metal Attrition Ratio (Destr/Lost) | 3.20 +/- 7.16 | 1.63 +/- 1.76 |
| Uplinks Captured / Game | 4.5 +/- 2.2 | 5.0 +/- 1.6 |
| Effective Commands / Min (APM) | 41.2 +/- 7.7 | 86.3 +/- 9.7 |
| Command Acceptance (%) | 99.26 +/- 0.74 | 99.80 +/- 0.40 |
| Avg Decision Latency (ms) | 13450 +/- 2194 | 14661 +/- 1462 |
| Avg Completion Tokens / Turn | 274 +/- 35 | 404 +/- 29 |
| Avg Prompt Tokens / Turn | 9663 +/- 663 | 10629 +/- 718 |

## 4. Emergent RTS Doctrine Profile (Total Commands across 20 Games)

| Command | GLM-5.3-Flash-EXL3 | DeepSeek-V4.1-Flash-1017 |
|---|---:|---:|
| `build` | 1043 | 1897 |
| `train` | 916 | 2596 |
| `move_group` | 1198 | 1120 |
| `move` | 1052 | 1663 |
| `attack` | 114 | 7 |
| `resume` | 1861 | 6060 |
| `repair` | 61 | 23 |
| `reclaim` | 394 | 362 |
| `rally` | 334 | 973 |
| `set_stance` | 49 | 321 |
| `guard` | 59 | 243 |

## 5. Top 4 Most Exciting Matches (Selected for Broadcast MP4)

| Rank | Match | Seed Biome | Winner (Reason) | Duration | Value Destroyed (P0 vs P1) | Uplinks | Excitement |
|---:|---|---|---|---:|---:|---:|---:|
| #1 | `seed204_b_deepseek_vs_glm` | earth | **glm** (commander) | 11:17 | 36,325 vs 74,820 | 7-7 | 113.0 |
| #2 | `seed207_b_deepseek_vs_glm` | tropical | **deepseek** (domination) | 12:55 | 56,180 vs 65,930 | 6-5 | 106.7 |
| #3 | `seed202_b_deepseek_vs_glm` | moon | **glm** (commander) | 12:40 | 29,270 vs 71,975 | 5-7 | 105.5 |
| #4 | `seed201_a_glm_vs_deepseek` | tropical | **glm** (commander) | 11:51 | 65,875 vs 30,475 | 6-5 | 104.0 |

## 6. Full 20-Game Match Ledger

| Seed | Biome | Leg | Cyan (P0) | Amber (P1) | Winner | Reason | Duration | Destroyed (P0/P1) | Uplinks | Excitement |
|---:|---|---|---|---|---|---|---:|---:|---:|---:|
| 201 | tropical | A | glm | deepseek | **glm** | commander | 11:51 | 65,875/30,475 | 6/5 | 104.0 |
| 201 | tropical | B | deepseek | glm | **glm** | commander | 04:08 | 485/16,000 | 3/3 | 49.8 |
| 202 | moon | A | glm | deepseek | **glm** | commander | 06:51 | 45,420/20,420 | 6/5 | 89.0 |
| 202 | moon | B | deepseek | glm | **glm** | commander | 12:40 | 29,270/71,975 | 5/7 | 105.5 |
| 203 | ice_boss | A | glm | deepseek | **deepseek** | commander | 08:22 | 11,375/49,510 | 1/5 | 81.3 |
| 203 | ice_boss | B | deepseek | glm | **glm** | commander | 09:07 | 17,350/45,770 | 2/5 | 86.9 |
| 204 | earth | A | glm | deepseek | **deepseek** | commander | 05:24 | 13,420/25,300 | 2/4 | 76.2 |
| 204 | earth | B | deepseek | glm | **glm** | commander | 11:17 | 36,325/74,820 | 7/7 | 113.0 |
| 205 | desert | A | glm | deepseek | **deepseek** | commander | 08:46 | 18,675/53,040 | 5/8 | 97.1 |
| 205 | desert | B | deepseek | glm | **deepseek** | commander | 07:56 | 41,730/21,590 | 7/5 | 91.3 |
| 206 | lava | A | glm | deepseek | **deepseek** | domination | 10:37 | 26,470/51,030 | 3/4 | 80.4 |
| 206 | lava | B | deepseek | glm | **glm** | commander | 06:33 | 15,325/44,920 | 4/3 | 79.2 |
| 207 | tropical | A | glm | deepseek | **deepseek** | commander | 08:01 | 9,345/58,505 | 2/5 | 83.0 |
| 207 | tropical | B | deepseek | glm | **deepseek** | domination | 12:55 | 56,180/65,930 | 6/5 | 106.7 |
| 208 | moon | A | glm | deepseek | **deepseek** | commander | 06:37 | 13,075/40,770 | 2/4 | 75.5 |
| 208 | moon | B | deepseek | glm | **glm** | commander | 07:02 | 10,400/44,685 | 4/6 | 79.3 |
| 209 | ice_boss | A | glm | deepseek | **glm** | domination | 18:08 | 115,685/21,705 | 10/7 | 100.5 |
| 209 | ice_boss | B | deepseek | glm | **glm** | commander | 06:39 | 22,005/49,740 | 3/4 | 84.9 |
| 210 | earth | A | glm | deepseek | **deepseek** | commander | 06:52 | 16,630/26,400 | 3/7 | 85.4 |
| 210 | earth | B | deepseek | glm | **deepseek** | commander | 11:05 | 76,885/16,995 | 6/4 | 96.1 |

## 7. Matchup Analysis

1. **Series Outcome & Effect Size:** GLM-5.3-Flash-EXL3 and DeepSeek-V4.1-Flash-1017 tied **10-10** (50.0%, paired-seed score **3-4-3**, Bradley-Terry Elo **1500.0 vs 1500.0**, +0.0 Elo gap, exact paired sign test p = 1.0000, pooled binomial p = 1.0000).
2. **Macro Scaling & Tech Timing:** GLM-5.3-Flash-EXL3 averaged **189.3 M/s** peak metal (1st factory **75.8 s**, 1st T2 queued **5.0 s**) vs DeepSeek-V4.1-Flash-1017's **220.8 M/s** (1st factory **73.3 s**, 1st T2 queued **0.0 s**).
3. **Combat Trade Efficiency & Doctrine:** GLM-5.3-Flash-EXL3 built **182.8** units/game and destroyed **39,420** metal value/game (61 repairs, 394 reclaims, 114 focus-fire attacks, 1052 single moves) vs DeepSeek-V4.1-Flash-1017's **178.3** units/game and **34,156** metal destroyed (23 repairs, 362 reclaims, 7 focus-fire attacks, 1663 single moves).
4. **Protocol Precision & Inference Cost:** Command acceptance was **99.26%** (GLM-5.3-Flash-EXL3, 1 invalid, 0 timeouts, 13.45 s/turn, 274 output tok/turn) vs **99.80%** (DeepSeek-V4.1-Flash-1017, 0 invalid, 0 timeouts, 14.66 s/turn, 404 output tok/turn).

## 8. Deep Gameplay & LLM Behavioral Analysis

Every turn's full observation state, command stream, rejection feedback, and LLM scratchpad (`note` / `intent`) was parsed across all 40 per-seat logs (1096 turns for GLM-5.3-Flash-EXL3, 1096 turns for DeepSeek-V4.1-Flash-1017).

### 8.1 Phase-by-Phase Economy & Resource Discipline

| Economy Metric | GLM-5.3-Flash-EXL3 | DeepSeek-V4.1-Flash-1017 |
|---|---:|---:|
| Metal-Starved Stall Turns (% of windows) | 3.5% | 26.3% |
| Metal-Overflow / Floating Turns (>=95% cap) | 63.9% | 38.8% |
| Energy-Stall Turns (% of windows) | 0.0% | 0.4% |
| Turn-1 T2 Factory Rush Rate | 13/20 games | 20/20 games |
| Build-Phase (0:00-2:00) T2 Queued | 19/20 games | 20/20 games |
| Mean Build-Phase Fabbers Trained | 8.40 | 2.65 |
| Mean Build-Phase Combat Units Trained | 28.75 | 54.05 |

| Match Minute | GLM-5.3-Flash-EXL3 Metal/s | DeepSeek-V4.1-Flash-1017 Metal/s | GLM-5.3-Flash-EXL3 Units | DeepSeek-V4.1-Flash-1017 Units |
|---:|---:|---:|---:|---:|
| 0:00 | +61.6 | +57.5 | 19.5 | 22.7 |
| 1:00 | +98.9 | +78.8 | 38.3 | 41.5 |
| 2:00 | +137.8 | +108.0 | 53.5 | 51.4 |
| 3:00 | +158.0 | +140.0 | 51.5 | 47.5 |
| 4:00 | +166.1 | +167.5 | 46.5 | 45.6 |
| 5:00 | +167.1 | +193.1 | 39.5 | 45.2 |
| 6:00 | +164.5 | +204.7 | 39.4 | 42.5 |
| 7:00 | +157.0 | +217.4 | 34.8 | 44.3 |
| 8:00 | +164.5 | +207.5 | 40.7 | 39.3 |
| 9:00 | +167.3 | +201.5 | 42.9 | 34.3 |
| 10:00 | +167.8 | +203.2 | 41.9 | 29.7 |
| 11:00 | +174.6 | +191.5 | 48.9 | 23.8 |
| 12:00 | +169.3 | +131.5 | 57.7 | 17.1 |

### 8.2 Unit Production Mix & Combined-Arms Doctrine

- **GLM-5.3-Flash-EXL3:** 2,926 total units trained (60.4% T1 / 39.6% T2). Counter-play totals: 643 AA units, 20 artillery/missile units, 17 radar structures.
- **DeepSeek-V4.1-Flash-1017:** 7,714 total units trained (72.0% T1 / 28.0% T2). Counter-play totals: 2106 AA units, 77 artillery/missile units, 21 radar structures.

| Domain Share | GLM-5.3-Flash-EXL3 | DeepSeek-V4.1-Flash-1017 |
|---|---:|---:|
| Bot | 1503 (51.4%) | 2752 (35.7%) |
| Vehicle | 953 (32.6%) | 3070 (39.8%) |
| Air | 276 (9.4%) | 1814 (23.5%) |
| Fabber | 194 (6.6%) | 78 (1.0%) |

**Top 6 Units Trained (GLM-5.3-Flash-EXL3):** `land/assault_bot_adv` 817 (27.9%), `land/assault_bot` 332 (11.3%), `land/tank_light_laser` 316 (10.8%), `air/fighter` 227 (7.8%), `land/tank_laser_adv` 214 (7.3%), `land/bot_aa` 150 (5.1%)

**Top 6 Units Trained (DeepSeek-V4.1-Flash-1017):** `land/assault_bot_adv` 1736 (22.5%), `air/fighter` 1378 (17.9%), `land/tank_heavy_armor` 1311 (17.0%), `land/tank_armor` 1143 (14.8%), `air/bomber` 428 (5.5%), `land/bot_flak_adv` 377 (4.9%)

### 8.3 Commander Positioning, Danger Response & Kill Autopsy

| Commander Telemetry | GLM-5.3-Flash-EXL3 | DeepSeek-V4.1-Flash-1017 |
|---|---:|---:|
| Mean Distance from Home Spawn (world units) | 139.8 | 170.0 |
| Mean Deepest Forward Push (lon; home=52, center=0) | 23.8 | 11.4 |
| Turns Outside Base Perimeter (lon < 35) | 22.8% | 24.4% |
| Turns Near Midfield (lon < 10) | 5.7% | 9.0% |
| Danger Response (<85% HP retreat/repair rate) | 14.6% (82 turns) | 12.5% (64 turns) |
| Critical Response (<50% HP retreat/repair rate) | 32.0% (25 turns) | 50.0% (6 turns) |
| Commander Deaths (total / outside home >120u) | 8 (4 exposed) | 9 (5 exposed) |
| Final-Turn Note Mentioned Commander Danger | 5/8 deaths | 6/9 deaths |

### 8.4 LLM Cognitive Profile, Scratchpad & Rejection Forensics

| LLM Behavior Metric | GLM-5.3-Flash-EXL3 | DeepSeek-V4.1-Flash-1017 |
|---|---:|---:|
| Mean Scratchpad `note` Length | 218 chars | 193 chars |
| Scratchpad `note` Revision Rate (changes turn-to-turn) | 95.6% | 94.3% |
| Mean Commands / Turn | 6.43 | 14.11 |
| Mean `resume` Assists / Turn | 1.69 | 5.52 |
| Total Rejected Commands (across 20 games) | 30 | 32 |

| Strategic Focus (% of turns mentioning topic) | GLM-5.3-Flash-EXL3 | DeepSeek-V4.1-Flash-1017 |
|---|---:|---:|
| T2 / Tech | 46.6% | 84.3% |
| Uplinks / Dom | 88.2% | 77.4% |
| Eco / Stall | 48.5% | 65.5% |
| Commander | 26.9% | 63.4% |
| Air / AA | 48.5% | 31.5% |
| Flank / Push | 89.7% | 86.5% |
| Defense / Fortify | 38.1% | 32.1% |
| Repair / Reclaim | 38.4% | 49.8% |
| Radar / Recon | 6.6% | 8.5% |

**Rejection Failure Taxonomy (All 20 Games):**
- **GLM-5.3-Flash-EXL3:** Wrong fabber tech tier / build list: 15, Targeted enemy or foreign unit ID: 5, Stale or destroyed unit ID: 5, Off-spot or taken metal extractor: 4, Blocked or invalid terrain placement: 1
- **DeepSeek-V4.1-Flash-1017:** Stale or destroyed unit ID: 10, Fabber 12-slot build queue full: 9, Invalid fabber domain assist (e.g. orbital on surface): 6, Wrong fabber tech tier / build list: 4, Off-spot or taken metal extractor: 3

### 8.5 Verbatim LLM Scratchpad Excerpts from Top Matches

- **`seed204_b_deepseek_vs_glm` | Opening (0:00) | DeepSeek-V4.1-Flash-1017 (Cyan):**
  - *Intent:* "Kick off T2 bot factory, expand economy, and start unit production"
  - *Note:* "Build bot_factory_adv with both fabbers assisting, add metal extractors on nearby spots, queue units in existing factories, then tech to vehicle/air T2."
- **`seed204_b_deepseek_vs_glm` | Mid-Game (5:00) | DeepSeek-V4.1-Flash-1017 (Cyan):**
  - *Intent:* "Reinforce Uplink #3 battle, push main force to capture it, keep production flowing"
  - *Note:* "Main force at (-21,25) is fighting for Uplink #3 (enemy-owned). Concentrate idle combat units there to clear and hold. Keep T2 factories on repeat. Fabbers finish queued builds."
- **`seed204_b_deepseek_vs_glm` | Opening (0:00) | GLM-5.3-Flash-EXL3 (Amber):**
  - *Intent:* "Expand economy, start T2 bot factory, train fabbers & staging units"
  - *Note:* "Build phase: fabbers expand mexes/energy, commander assists bot_factory_adv. Train fab vehicle + assault bots at vehicle factory. Stage army at lon~20 for 02:00 push toward Uplink #1 (28,0)."
- **`seed204_b_deepseek_vs_glm` | Mid-Game (5:00) | GLM-5.3-Flash-EXL3 (Amber):**
  - *Intent:* "Consolidate strike force on Uplink #3, contest Uplink #0, counter enemy fighter swarm, keep T2 production flowing"
  - *Note:* "Strike force converges (20,-25) then attack-moves to #0 (0,0). Enemy fighter swarm near (22,-15)  -  keep fighters on patrol over #3/#0 corridor. Fabbers keep reclaiming wrecks. Watch for enemy push toward #3; if they take it, regroup at (14,-12)."
- **`seed204_b_deepseek_vs_glm` | Commander Crisis (7:30, HP 36%) | GLM-5.3-Flash-EXL3 (Amber):**
  - *Intent:* "Finish center fight, capture Uplink #0, then push to #1"
  - *Note:* "Air blob nearly dead; keep Centurions/Lancers on #695/#733. Once #0 clears, send #794/#796/#810/#816/#825 group to capture #0 then push toward #1 (28,0). Keep factories on repeat; watch enemy Paladins near (2,-6)."
- **`seed207_b_deepseek_vs_glm` | Opening (0:00) | DeepSeek-V4.1-Flash-1017 (Cyan):**
  - *Intent:* "Start T2 bot factory, expand metal, train fabbers/vehicles"
  - *Note:* "Queue bot_factory_adv via both fabbers+commander assist; build extractors at nearby spots; train fab vehicle then vehicle_factory_adv; keep staging army."

### 8.6 Per-Seed Mirrored Breakdown (Sweeps vs Splits)

| Seed | Biome | Paired Outcome | Leg A | Leg B | Mean Peak Metal (GLM-5.3-Flash-EXL3 / DeepSeek-V4.1-Flash-1017) | Mean Destroyed (GLM-5.3-Flash-EXL3 / DeepSeek-V4.1-Flash-1017) | Mean Uplinks (GLM-5.3-Flash-EXL3 / DeepSeek-V4.1-Flash-1017) |
|---:|---|---|---|---|---:|---:|---:|
| 201 | tropical | **GLM-5.3-Flash-EXL3 2-0 Sweep** | glm (commander, 11:51) | glm (commander, 4:08) | 173 / 166 | 40,938 / 15,480 | 4.5 / 4.0 |
| 202 | moon | **GLM-5.3-Flash-EXL3 2-0 Sweep** | glm (commander, 6:51) | glm (commander, 12:40) | 233 / 172 | 58,698 / 24,845 | 6.5 / 5.0 |
| 203 | ice_boss | **1-1 Split** | deepseek (commander, 8:22) | glm (commander, 9:07) | 174 / 248 | 28,572 / 33,430 | 3.0 / 3.5 |
| 204 | earth | **1-1 Split** | deepseek (commander, 5:24) | glm (commander, 11:17) | 204 / 228 | 44,120 / 30,812 | 4.5 / 5.5 |
| 205 | desert | **DeepSeek-V4.1-Flash-1017 2-0 Sweep** | deepseek (commander, 8:46) | deepseek (commander, 7:56) | 178 / 253 | 20,132 / 47,385 | 5.0 / 7.5 |
| 206 | lava | **1-1 Split** | deepseek (domination, 10:37) | glm (commander, 6:33) | 162 / 180 | 35,695 / 33,178 | 3.0 / 4.0 |
| 207 | tropical | **DeepSeek-V4.1-Flash-1017 2-0 Sweep** | deepseek (commander, 8:01) | deepseek (domination, 12:55) | 190 / 301 | 37,638 / 57,342 | 3.5 / 5.5 |
| 208 | moon | **1-1 Split** | deepseek (commander, 6:37) | glm (commander, 7:02) | 193 / 188 | 28,880 / 25,585 | 4.0 / 4.0 |
| 209 | ice_boss | **GLM-5.3-Flash-EXL3 2-0 Sweep** | glm (domination, 18:08) | glm (commander, 6:39) | 176 / 202 | 82,712 / 21,855 | 7.0 / 5.0 |
| 210 | earth | **DeepSeek-V4.1-Flash-1017 2-0 Sweep** | deepseek (commander, 6:52) | deepseek (commander, 11:05) | 208 / 271 | 16,812 / 51,642 | 3.5 / 6.5 |

