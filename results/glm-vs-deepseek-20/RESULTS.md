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
