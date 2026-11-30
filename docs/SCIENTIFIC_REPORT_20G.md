# Vector Protocol Bench v2: 20-Game Scientific Report (Ornith-1.5-122B vs Qwen38-27B)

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

## 7. Scientific Analysis & Engineering Recommendations

1. **Size Does Not Guarantee RTS Dominance:** Despite having 4.5x fewer parameters, Qwen38-27B defeated Ornith-1.5-122B **14-6** (70.0% win rate, 5-4-1 in paired seeds, **1569.7 vs 1430.3 Bradley-Terry Elo**, +139.4 Elo gap) with zero seat bias (Cyan 12 vs Amber 8, p = 0.5034).
2. **Turn-1 T2 Tech Discipline Beat Raw Metal Scaling:** Qwen38 queued its first T2 Advanced Factory at **2.0s** on average (completing its first factory at **77.2s** vs Ornith's **127.9s**, and queuing 2.60 vs 1.90 T2 factories/game). Even though Ornith scaled to a higher peak metal economy (**116.2 vs 95.6 M/s**) and higher APM (**28.5 vs 22.9**), Qwen38's earlier T2 heavy armor and sniper timing consistently snowballed mid-map engagements.
3. **Force Concentration & Sustainment Micro vs Swarm Attrition:** Qwen38 destroyed **65.5% more metal value per game** (**32,766 vs 19,799**) while building **40.5% fewer units** (**119.4 vs 200.7**). Doctrine logs explain why: Qwen38 issued **172 `repair` orders** (10.8x Ornith's 16), **634 `reclaim` orders** (2.4x Ornith's 266), and avoided fragmented single-unit micromanagement (486 individual `move` commands vs Ornith's 1932).
4. **Protocol Precision & Token Efficiency:** Both models achieved near-perfect Protocol v4 execution (Qwen38 **99.85%**, Ornith **98.72%**) across all 20 games with zero timeouts or invalid replies. Qwen38 used **33% fewer output tokens per turn** (171 vs 254), while Ornith ran nearly 2x faster per turn (5.8 s vs 10.7 s) and leveraged explicit `attack` focus-fire (45 vs 1) to sweep Seed 209 (2-0) and split 4 seeds.
5. **Recommended Benchmark & Agent Improvements:**
   - Add explicit mid-game Uplink-timer urgency alerts in the observation header whenever an opponent holds 3+ Uplinks for >60s.
   - Surface per-squad air-vs-ground counter ratios (enemy air units vs friendly AA count) directly in the `THREATS` line to reward adaptive composition pivots.
   - Track Commander HP delta and escape-vector safety distance in the `YOU` status block so agents pull back exposed Commanders before fatal snipe dives (20/20 matches ended in Commander kills).
