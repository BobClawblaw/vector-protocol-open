# Vector Protocol Bench v2: Reported Results (20 Games) (Ornith-1.5-122B vs Qwen38-27B)

## 1. Executive Summary & Statistical Headline

- **Series:** 20 mirrored games across 10 paired seeds (201 to 210), identical Protocol v4 / Rules v12, temperature 0.6, simultaneous 10 s lockstep windows.
- **Primary Paired-Seed Result (Ornith vs Qwen38):** **1-4-5** (1 Ornith 2-0 sweeps, 4 1-1 splits, 5 Qwen38 2-0 sweeps).
  - Exact two-sided paired sign test across 6 decisive seeds: **p = 0.2188**.
  - Seeded bootstrap 95% CI on paired score delta (Ornith - Qwen38): **[-1.60, +0.00]** games per seed.
- **Pooled 20-Game Record:** Ornith **6W-14L-0D** (6.0/20, 30.0%, Wilson 95% CI [14.5%, 51.9%], pooled binomial p = 0.1153).
- **Bradley-Terry Elo (5,000-iter bootstrap 95% CI):**
  - **Ornith-1.5-122B:** **1430.3** (95% CI: 1326 to 1500)
  - **Qwen38-27B:** **1569.7** (95% CI: 1500 to 1674)
- **Seat-Symmetry Fairness Check:** Seat 0 (Cyan) won **12**, Seat 1 (Amber) won **8**, Draws **0** (two-sided binomial p = 0.5034, confirming zero first-mover or spawn-side bias).

## 2. Victory Modes

| Win Reason | Total | Ornith Wins | Qwen38 Wins |
|---|---:|---:|---:|
| commander | 20 | 6 | 14 |

## 3. Continuous Macro, Micro, and Efficiency Telemetry (Mean +/- Std across 20 Games)

| Metric | Ornith-1.5-122B | Qwen38-27B |
|---|---:|---:|
| Peak Metal Income (M/s) | 116.2 +/- 44.1 | 95.6 +/- 20.0 |
| First Factory Time (s) | 127.9 +/- 82.6 | 77.2 +/- 25.7 |
| Time to First T2 Factory (s) | 32.2 +/- 80.3 | 2.0 +/- 5.2 |
| T2 Factories Queued / Game | 1.90 +/- 1.41 | 2.60 +/- 1.10 |
| Units Built / Game | 200.7 +/- 108.6 | 119.4 +/- 60.3 |
| Units Lost / Game | 187.1 +/- 126.0 | 96.0 +/- 65.4 |
| Metal Value Destroyed / Game | 19799 +/- 13175 | 32766 +/- 23025 |
| Metal Attrition Ratio (Destr/Lost) | 3.89 +/- 13.48 | 2.65 +/- 2.24 |
| Uplinks Captured / Game | 4.2 +/- 1.6 | 3.9 +/- 2.0 |
| Effective Commands / Min (APM) | 28.5 +/- 2.8 | 22.9 +/- 4.7 |
| Command Acceptance (%) | 98.72 +/- 1.46 | 99.85 +/- 0.37 |
| Avg Decision Latency (ms) | 5767 +/- 760 | 10655 +/- 1087 |
| Avg Completion Tokens / Turn | 254 +/- 60 | 171 +/- 16 |
| Avg Prompt Tokens / Turn | 9755 +/- 555 | 9630 +/- 554 |

## 4. Emergent RTS Doctrine Profile (Total Commands across 20 Games)

| Command | Ornith-1.5-122B | Qwen38-27B |
|---|---:|---:|
| `build` | 311 | 243 |
| `train` | 398 | 516 |
| `move_group` | 1043 | 941 |
| `move` | 1932 | 486 |
| `attack` | 45 | 1 |
| `resume` | 445 | 478 |
| `repair` | 16 | 172 |
| `reclaim` | 266 | 634 |
| `rally` | 40 | 53 |
| `set_stance` | 101 | 13 |
| `guard` | 57 | 24 |

## 5. Top 4 Most Exciting Matches (Selected for Broadcast MP4)

| Rank | Match | Biome | Winner (Reason) | Duration | Value Destroyed (P0 vs P1) | Uplinks | Excitement |
|---:|---|---|---|---:|---:|---:|---:|
| #1 | `seed208_b_ornith_vs_qwen38` | moon | **qwen38** (commander) | 13:01 | 24,400 vs 68,680 | 6-8 | 104.7 |
| #2 | `seed202_a_qwen38_vs_ornith` | moon | **qwen38** (commander) | 11:30 | 58,900 vs 32,410 | 5-5 | 103.3 |
| #3 | `seed210_b_ornith_vs_qwen38` | earth | **qwen38** (commander) | 08:59 | 30,160 vs 33,225 | 7-1 | 101.1 |
| #4 | `seed204_b_ornith_vs_qwen38` | earth | **ornith** (commander) | 09:51 | 47,975 vs 32,005 | 4-4 | 100.1 |

## 6. Full 20-Game Match Ledger

| Seed | Biome | Leg | Cyan (P0) | Amber (P1) | Winner | Reason | Duration | Destroyed (P0/P1) | Uplinks | Excitement |
|---:|---|---|---|---|---|---|---:|---:|---:|---:|
| 201 | tropical | A | qwen38 | ornith | **qwen38** | commander | 06:38 | 19,855/2,515 | 5/3 | 64.6 |
| 201 | tropical | B | ornith | qwen38 | **qwen38** | commander | 11:08 | 16,295/50,075 | 5/6 | 92.2 |
| 202 | moon | A | qwen38 | ornith | **qwen38** | commander | 11:30 | 58,900/32,410 | 5/5 | 103.3 |
| 202 | moon | B | ornith | qwen38 | **ornith** | commander | 08:04 | 35,970/8,345 | 4/3 | 78.0 |
| 203 | ice_boss | A | qwen38 | ornith | **qwen38** | commander | 13:48 | 100,835/12,990 | 7/3 | 99.6 |
| 203 | ice_boss | B | ornith | qwen38 | **ornith** | commander | 05:16 | 21,650/355 | 4/1 | 57.7 |
| 204 | earth | A | qwen38 | ornith | **qwen38** | commander | 06:44 | 20,535/8,690 | 4/3 | 72.3 |
| 204 | earth | B | ornith | qwen38 | **ornith** | commander | 09:51 | 47,975/32,005 | 4/4 | 100.1 |
| 205 | desert | A | qwen38 | ornith | **qwen38** | commander | 05:25 | 21,470/5,450 | 4/3 | 67.6 |
| 205 | desert | B | ornith | qwen38 | **qwen38** | commander | 07:13 | 6,435/33,255 | 1/5 | 68.4 |
| 206 | lava | A | qwen38 | ornith | **qwen38** | commander | 04:36 | 23,445/6,330 | 2/3 | 58.0 |
| 206 | lava | B | ornith | qwen38 | **qwen38** | commander | 07:14 | 13,730/34,280 | 4/4 | 78.5 |
| 207 | tropical | A | qwen38 | ornith | **qwen38** | commander | 06:03 | 28,730/15,360 | 2/5 | 79.2 |
| 207 | tropical | B | ornith | qwen38 | **qwen38** | commander | 04:56 | 6,960/16,165 | 5/1 | 60.8 |
| 208 | moon | A | qwen38 | ornith | **qwen38** | commander | 09:05 | 41,305/12,230 | 5/2 | 82.2 |
| 208 | moon | B | ornith | qwen38 | **qwen38** | commander | 13:01 | 24,400/68,680 | 6/8 | 104.7 |
| 209 | ice_boss | A | qwen38 | ornith | **ornith** | commander | 07:20 | 18,670/32,210 | 5/6 | 87.8 |
| 209 | ice_boss | B | ornith | qwen38 | **ornith** | commander | 09:27 | 22,920/32,995 | 5/2 | 92.5 |
| 210 | earth | A | qwen38 | ornith | **ornith** | commander | 06:45 | 12,200/41,300 | 3/7 | 80.4 |
| 210 | earth | B | ornith | qwen38 | **qwen38** | commander | 08:59 | 30,160/33,225 | 7/1 | 101.1 |

## 7. Matchup Analysis & Engineering Notes

1. **Size Does Not Guarantee RTS Dominance:** Despite having 4.5x fewer parameters, Qwen38-27B defeated Ornith-1.5-122B **14-6** (70.0% win rate, 5-4-1 in paired seeds, **1569.7 vs 1430.3 Bradley-Terry Elo**, +139.4 Elo gap) with zero seat bias (Cyan 12 vs Amber 8, p = 0.5034).
2. **Turn-1 T2 Tech Discipline Beat Raw Metal Scaling:** Qwen38 queued its first T2 Advanced Factory at **2.0s** on average (completing its first factory at **77.2s** vs Ornith's **127.9s**, and queuing 2.60 vs 1.90 T2 factories/game). Even though Ornith scaled to a higher peak metal economy (**116.2 vs 95.6 M/s**) and higher APM (**28.5 vs 22.9**), Qwen38's earlier T2 heavy armor and sniper timing consistently snowballed mid-map engagements.
3. **Force Concentration & Sustainment Micro vs Swarm Attrition:** Qwen38 destroyed **65.5% more metal value per game** (**32,766 vs 19,799**) while building **40.5% fewer units** (**119.4 vs 200.7**). Doctrine logs explain why: Qwen38 issued **172 `repair` orders** (10.8x Ornith's 16), **634 `reclaim` orders** (2.4x Ornith's 266), and avoided fragmented single-unit micromanagement (486 individual `move` commands vs Ornith's 1932).
4. **Protocol Precision & Token Efficiency:** Both models achieved near-perfect Protocol v4 execution (Qwen38 **99.85%**, Ornith **98.72%**) across all 20 games with zero timeouts or invalid replies. Qwen38 used **33% fewer output tokens per turn** (171 vs 254), while Ornith ran nearly 2x faster per turn (5.8 s vs 10.7 s) and leveraged explicit `attack` focus-fire (45 vs 1) to sweep Seed 209 (2-0) and split 4 seeds.
5. **Recommended Benchmark & Agent Improvements:**
   - Add explicit mid-game Uplink-timer urgency alerts in the observation header whenever an opponent holds 3+ Uplinks for >60s.
   - Surface per-squad air-vs-ground counter ratios (enemy air units vs friendly AA count) directly in the `THREATS` line to reward adaptive composition pivots.
   - Track Commander HP delta and escape-vector safety distance in the `YOU` status block so agents pull back exposed Commanders before fatal snipe dives (20/20 matches ended in Commander kills).

## 8. Deep Gameplay & LLM Behavioral Analysis

Every turn's full observation state, command stream, rejection feedback, and LLM scratchpad (`note` / `intent`) was parsed across all 40 per-seat logs (989 turns for Qwen38-27B, 989 turns for Ornith-1.5-122B).

### 8.1 Phase-by-Phase Economy & Resource Discipline

| Economy Metric | Qwen38-27B | Ornith-1.5-122B |
|---|---:|---:|
| Metal-Starved Stall Turns (% of windows) | 34.7% | 25.2% |
| Metal-Overflow / Floating Turns (>=95% cap) | 18.7% | 34.8% |
| Energy-Stall Turns (% of windows) | 0.0% | 0.0% |
| Turn-1 T2 Factory Rush Rate | 17/20 games | 12/20 games |
| Build-Phase (0:00-2:00) T2 Queued | 20/20 games | 15/20 games |
| Mean Build-Phase Fabbers Trained | 6.25 | 2.55 |
| Mean Build-Phase Combat Units Trained | 20.40 | 20.40 |

| Match Minute | Qwen38-27B Metal/s | Ornith-1.5-122B Metal/s | Qwen38-27B Units | Ornith-1.5-122B Units |
|---:|---:|---:|---:|---:|
| 0:00 | +55.6 | +55.9 | 17.0 | 20.1 |
| 1:00 | +65.0 | +74.2 | 27.9 | 38.0 |
| 2:00 | +73.4 | +90.8 | 28.1 | 44.6 |
| 3:00 | +80.2 | +103.3 | 28.6 | 40.8 |
| 4:00 | +82.0 | +108.6 | 33.4 | 41.4 |
| 5:00 | +83.2 | +111.9 | 36.2 | 36.5 |
| 6:00 | +84.6 | +103.4 | 36.1 | 36.6 |
| 7:00 | +80.6 | +97.5 | 36.6 | 35.4 |
| 8:00 | +79.9 | +101.2 | 42.0 | 32.7 |
| 9:00 | +87.3 | +102.7 | 45.1 | 35.0 |
| 10:00 | +90.0 | +89.2 | 51.2 | 23.2 |
| 11:00 | +90.5 | +96.9 | 56.5 | 27.5 |
| 12:00 | +94.3 | +105.8 | 63.2 | 21.4 |

### 8.2 Unit Production Mix & Combined-Arms Doctrine

- **Qwen38-27B:** 1,637 total units trained (80.6% T1 / 19.4% T2). Counter-play totals: 258 AA units, 91 artillery/missile units, 11 radar structures.
- **Ornith-1.5-122B:** 1,482 total units trained (82.2% T1 / 17.8% T2). Counter-play totals: 186 AA units, 44 artillery/missile units, 1 radar structures.

| Domain Share | Qwen38-27B | Ornith-1.5-122B |
|---|---:|---:|
| Bot | 633 (38.7%) | 751 (50.7%) |
| Vehicle | 787 (48.1%) | 540 (36.4%) |
| Air | 88 (5.4%) | 133 (9.0%) |
| Fabber | 129 (7.9%) | 58 (3.9%) |

**Top 6 Units Trained (Qwen38-27B):** `land/tank_heavy_armor` 339 (20.7%), `land/tank_light_laser` 253 (15.5%), `land/assault_bot_adv` 205 (12.5%), `land/bot_rail_commando` 133 (8.1%), `land/assault_bot` 106 (6.5%), `land/bot_tactical_missile` 91 (5.6%)

**Top 6 Units Trained (Ornith-1.5-122B):** `land/assault_bot` 294 (19.8%), `land/tank_light_laser` 253 (17.1%), `land/assault_bot_adv` 236 (15.9%), `land/tank_heavy_armor` 194 (13.1%), `air/fighter` 91 (6.1%), `land/bot_sniper` 78 (5.3%)

### 8.3 Commander Positioning, Danger Response & Kill Autopsy

| Commander Telemetry | Qwen38-27B | Ornith-1.5-122B |
|---|---:|---:|
| Mean Distance from Home Spawn (world units) | 139.3 | 143.9 |
| Mean Deepest Forward Push (lon; home=52, center=0) | 21.4 | 16.0 |
| Turns Outside Base Perimeter (lon < 35) | 22.1% | 24.6% |
| Turns Near Midfield (lon < 10) | 7.7% | 5.1% |
| Danger Response (<85% HP retreat/repair rate) | 1.4% (71 turns) | 8.5% (153 turns) |
| Critical Response (<50% HP retreat/repair rate) | 0.0% (6 turns) | 11.6% (95 turns) |
| Commander Deaths (total / outside home >120u) | 6 (4 exposed) | 14 (10 exposed) |
| Final-Turn Note Mentioned Commander Danger | 4/6 deaths | 9/14 deaths |

### 8.4 LLM Cognitive Profile, Scratchpad & Rejection Forensics

| LLM Behavior Metric | Qwen38-27B | Ornith-1.5-122B |
|---|---:|---:|
| Mean Scratchpad `note` Length | 174 chars | 132 chars |
| Scratchpad `note` Revision Rate (changes turn-to-turn) | 94.9% | 94.9% |
| Mean Commands / Turn | 3.50 | 3.97 |
| Mean `resume` Assists / Turn | 0.45 | 0.33 |
| Total Rejected Commands (across 20 games) | 6 | 48 |

| Strategic Focus (% of turns mentioning topic) | Qwen38-27B | Ornith-1.5-122B |
|---|---:|---:|
| T2 / Tech | 43.0% | 35.2% |
| Uplinks / Dom | 74.7% | 66.7% |
| Eco / Stall | 56.6% | 23.7% |
| Commander | 45.6% | 41.8% |
| Air / AA | 39.6% | 39.9% |
| Flank / Push | 75.5% | 77.4% |
| Defense / Fortify | 54.1% | 28.2% |
| Repair / Reclaim | 66.7% | 33.0% |
| Radar / Recon | 4.2% | 2.6% |

**Rejection Failure Taxonomy (All 20 Games):**
- **Qwen38-27B:** Wrong fabber tech tier / build list: 5, Targeted enemy or foreign unit ID: 1
- **Ornith-1.5-122B:** Targeted enemy or foreign unit ID: 16, Wrong fabber tech tier / build list: 14, Redundant or no-op command: 8, Invalid factory train request: 3, Other (#64 is not an unfinished structure or fabber (use "stop): 1

### 8.5 Verbatim LLM Scratchpad Excerpts from Top Matches

- **`seed208_b_ornith_vs_qwen38` | Opening (0:00) | Ornith-1.5-122B (Cyan):**
  - *Intent:* "Build phase: turbo-expand metal with Commander+fabbers, tech to T2 factories, start T2 unit production"
  - *Note:* "Next: verify T2 foundations complete, add more extractors on remaining metal spots, and queue T2 combined-arms (heavy tanks, artillery, T2 bots). Stage all squads at lon=5 front line as barrier nears 02:00."
- **`seed208_b_ornith_vs_qwen38` | Mid-Game (5:00) | Ornith-1.5-122B (Cyan):**
  - *Intent:* "Finish the abandoned Apex Walker Foundry (resume with commander), rally all forces to recapture Uplink #0 at center, and attack-move the idle AA/tank to engage the enemy vanguard."
  - *Note:* "Next turn: push combined-arms toward Uplink #0; keep commander safe. Consider trading Uplink #2/#4 for enemy's #0/#1."
- **`seed208_b_ornith_vs_qwen38` | Commander Crisis (10:30, HP 47%) | Ornith-1.5-122B (Cyan):**
  - *Intent:* "Enemy combined arms (heavy tanks + flak) pushed to lon ~-2; my AA is out-ranged by their heavy tanks (130u vs my AA 145u but they kite). Concentrate all combat west to freeze Uplin"
  - *Note:* "Push AA #875/#910 + tanks #927 to intercept enemy heavy tanks at (-6,0); keep commander and damaged units defensive. Once Uplink #1 frozen, swing south for #4."
- **`seed208_b_ornith_vs_qwen38` | Opening (0:00) | Qwen38-27B (Amber):**
  - *Intent:* "Expand economy and start T2 tech: build 2 more extractors, 2 energy plants, radar; queue fabber for bot_factory_adv and vehicle fabber"
  - *Note:* "T0: Queueing metal/energy expansion + radar on commander. Fabber #34 starts bot_factory_adv (needs 157s). Fabber #36 trains fabrication_vehicle to unlock vehicle_factory_adv. Will assist T2 with commander next turn."
- **`seed208_b_ornith_vs_qwen38` | Mid-Game (5:00) | Qwen38-27B (Amber):**
  - *Intent:* "Reinforce Uplink #2 (-28,0) against enemy push and reclaim wrecks"
  - *Note:* "Enemy is pushing hard on the southern flank near Uplink #2. Send idle units to defend and have fabbers reclaim nearby wrecks for metal."
- **`seed202_a_qwen38_vs_ornith` | Opening (0:00) | Qwen38-27B (Cyan):**
  - *Intent:* "Start T2 Bot Factory, expand metal/energy, and begin training a vehicle fabber to unlock T2 vehicles."
  - *Note:* "Bot Fab #33 is building bot_factory_adv. Vehicle Fab #35 will build vehicle_factory_adv once the vehicle fabber is trained. Staging units at the border for 02:00 push."

### 8.6 Per-Seed Mirrored Breakdown (Sweeps vs Splits)

| Seed | Biome | Paired Outcome | Leg A | Leg B | Mean Peak Metal (Qwen38-27B / Ornith-1.5-122B) | Mean Destroyed (Qwen38-27B / Ornith-1.5-122B) | Mean Uplinks (Qwen38-27B / Ornith-1.5-122B) |
|---:|---|---|---|---|---:|---:|---:|
| 201 | tropical | **Qwen38-27B 2-0 Sweep** | qwen38 (commander, 6:38) | qwen38 (commander, 11:08) | 102 / 68 | 34,965 / 9,405 | 5.5 / 4.0 |
| 202 | moon | **1-1 Split** | qwen38 (commander, 11:30) | ornith (commander, 8:04) | 76 / 105 | 33,622 / 34,190 | 4.0 / 4.5 |
| 203 | ice_boss | **1-1 Split** | qwen38 (commander, 13:48) | ornith (commander, 5:16) | 79 / 121 | 50,595 / 17,320 | 4.0 / 3.5 |
| 204 | earth | **1-1 Split** | qwen38 (commander, 6:44) | ornith (commander, 9:51) | 106 / 121 | 26,270 / 28,332 | 4.0 / 3.5 |
| 205 | desert | **Qwen38-27B 2-0 Sweep** | qwen38 (commander, 5:25) | qwen38 (commander, 7:13) | 119 / 74 | 27,362 / 5,942 | 4.5 / 2.0 |
| 206 | lava | **Qwen38-27B 2-0 Sweep** | qwen38 (commander, 4:36) | qwen38 (commander, 7:14) | 113 / 90 | 28,862 / 10,030 | 3.0 / 3.5 |
| 207 | tropical | **Qwen38-27B 2-0 Sweep** | qwen38 (commander, 6:03) | qwen38 (commander, 4:56) | 82 / 154 | 22,448 / 11,160 | 1.5 / 5.0 |
| 208 | moon | **Qwen38-27B 2-0 Sweep** | qwen38 (commander, 9:05) | qwen38 (commander, 13:01) | 92 / 129 | 54,992 / 18,315 | 6.5 / 4.0 |
| 209 | ice_boss | **Ornith-1.5-122B 2-0 Sweep** | ornith (commander, 7:20) | ornith (commander, 9:27) | 96 / 137 | 25,832 / 27,565 | 3.5 / 5.5 |
| 210 | earth | **1-1 Split** | ornith (commander, 6:45) | qwen38 (commander, 8:59) | 90 / 163 | 22,712 / 35,730 | 2.0 / 7.0 |

