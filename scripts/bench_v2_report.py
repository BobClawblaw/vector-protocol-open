#!/usr/bin/env python3
"""Vector Protocol Bench v2 statistical report generator and Top-4 X.com MP4 renderer.

Reads a `vp-arena --tournament` directory (report.json, replays/*.vpr, consoles/*),
computes paired-seed statistics, binomial p-values, bootstrap 95% CIs, seat-symmetry
checks, biome/win-mode breakdowns, continuous macro/micro KPIs, and emergent RTS
doctrine metrics, then scores all matches for excitement and optionally renders the
top N (capped at 4 for X.com posts) matches as 1600x900 broadcast MP4s.
"""
import argparse
import json
import math
import os
import random
import statistics
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

PLANETS = ["earth", "desert", "lava", "tropical", "moon", "ice_boss"]
TICKS_PER_SECOND = 20


def planet_for_seed(seed: int) -> str:
    return PLANETS[seed % len(PLANETS)]


def exact_binomial_two_sided_p(k: int, n: int) -> float:
    if n <= 0:
        return 1.0
    m = min(k, n - k)
    tail = sum(math.comb(n, i) for i in range(0, m + 1)) / (2 ** n)
    return min(1.0, 2.0 * tail)


def wilson_ci(wins: float, n: int, z: float = 1.959963984540054) -> tuple[float, float]:
    if n <= 0:
        return (0.0, 1.0)
    p = wins / n
    denom = 1.0 + (z * z) / n
    center = (p + (z * z) / (2.0 * n)) / denom
    margin = (z * math.sqrt((p * (1.0 - p) + (z * z) / (4.0 * n)) / n)) / denom
    return (max(0.0, center - margin), min(1.0, center + margin))


def bootstrap_paired_ci(pair_deltas: list[float], iters: int = 5000, seed: int = 2026) -> tuple[float, float]:
    if not pair_deltas:
        return (0.0, 0.0)
    rng = random.Random(seed)
    n = len(pair_deltas)
    means = []
    for _ in range(iters):
        sample = [pair_deltas[rng.randrange(n)] for _ in range(n)]
        means.append(sum(sample) / n)
    means.sort()
    return (means[int(0.025 * iters)], means[int(0.975 * iters)])


def mean_std(vals: list[float]) -> tuple[float, float]:
    if not vals:
        return (0.0, 0.0)
    if len(vals) == 1:
        return (vals[0], 0.0)
    return (statistics.mean(vals), statistics.stdev(vals))


def parse_vpr_doctrine(vpr_path: Path) -> dict:
    """Mine emergent RTS doctrine metrics from every window in a .vpr replay file."""
    seat_cmds = [Counter(), Counter()]
    first_t2_s = [None, None]
    t2_factory_builds = [0, 0]
    superweapons = [0, 0]
    teleporters = [0, 0]
    windows = 0
    total_tokens = [0, 0]
    total_ms = [0, 0]

    if not vpr_path.is_file():
        return {
            "windows": 0,
            "seat_cmds": [dict(), dict()],
            "first_t2_s": [None, None],
            "t2_factory_builds": [0, 0],
            "superweapons": [0, 0],
            "teleporters": [0, 0],
            "total_tokens": [0, 0],
            "total_ms": [0, 0],
        }

    with vpr_path.open("r", encoding="utf-8", errors="ignore") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            try:
                rec = json.loads(line)
            except json.JSONDecodeError:
                continue
            if rec.get("type") != "window":
                continue
            windows += 1
            tick_s = rec.get("tick", 0) / float(TICKS_PER_SECOND)
            orders = rec.get("orders") or []
            stats = rec.get("stats") or []
            for s in range(min(2, len(stats))):
                st = stats[s] or {}
                total_tokens[s] += int(st.get("completion_tokens", 0))
                total_ms[s] += int(st.get("ms", 0))
            for s in range(min(2, len(orders))):
                o = orders[s]
                if not isinstance(o, dict):
                    continue
                for c in o.get("commands") or []:
                    if not isinstance(c, dict):
                        continue
                    cname = str(c.get("cmd", "")).lower()
                    seat_cmds[s][cname] += 1
                    defn = str(c.get("def", "")).lower()
                    if cname == "build":
                        if "_adv" in defn:
                            t2_factory_builds[s] += 1
                            if first_t2_s[s] is None:
                                first_t2_s[s] = tick_s
                        if "nuke" in defn or "delta_v_engine" in defn or "control_module" in defn or "unit_cannon" in defn:
                            superweapons[s] += 1
                        if "teleporter" in defn:
                            teleporters[s] += 1
                    elif cname == "train" and first_t2_s[s] is None:
                        if any(tok in defn for tok in ("_adv", "heavy", "sniper", "tactical_missile", "gunship", "colossus", "battleship", "nuclear_sub")):
                            first_t2_s[s] = tick_s

    return {
        "windows": windows,
        "seat_cmds": [dict(seat_cmds[0]), dict(seat_cmds[1])],
        "first_t2_s": first_t2_s,
        "t2_factory_builds": t2_factory_builds,
        "superweapons": superweapons,
        "teleporters": teleporters,
        "total_tokens": total_tokens,
        "total_ms": total_ms,
    }


def excitement_score(match: dict, doc: dict, entrants: list[dict]) -> tuple[float, list[str]]:
    """Compute a transparent excitement score so we pick the best games for X.com MP4s."""
    if not match.get("finished") or match.get("error"):
        return (-1.0, ["unfinished or error"])
    p0, p1 = match["players"][0], match["players"][1]
    d0 = float(p0.get("value_destroyed", 0.0))
    d1 = float(p1.get("value_destroyed", 0.0))
    total_destr = d0 + d1
    dur_s = float(match.get("ticks", 0)) / float(TICKS_PER_SECOND)
    reason = str(match.get("win_reason", "")).lower()
    total_lost = int(p0.get("units_lost", 0)) + int(p1.get("units_lost", 0))
    uplinks = int(p0.get("uplinks_captured", 0)) + int(p1.get("uplinks_captured", 0))

    reasons = []
    # 1. Scale of battle (0..35 pts)
    battle_pts = min(35.0, (total_destr / 180000.0) * 35.0)
    # 2. Closeness of attrition (0..25 pts)
    closeness = 1.0 - (abs(d0 - d1) / max(1.0, total_destr))
    close_pts = closeness * 25.0
    if closeness >= 0.72:
        reasons.append(f"razor-close attrition ({d0/1000:.1f}k vs {d1/1000:.1f}k)")
    elif total_destr >= 110000:
        reasons.append(f"massive battle ({total_destr/1000:.1f}k total value destroyed)")

    # 3. Commander kill drama (+22 pts)
    cmd_pts = 22.0 if "commander" in reason else 0.0
    if cmd_pts > 0:
        reasons.append("Commander assassination finish")

    # 4. Duration arc sweet spot: 12-30 min (0..12 pts)
    if 720 <= dur_s <= 1800:
        dur_pts = 12.0
    elif dur_s < 720:
        dur_pts = max(0.0, (dur_s / 720.0) * 12.0)
    else:
        dur_pts = max(4.0, 12.0 - ((dur_s - 1800.0) / 600.0) * 8.0)

    # 5. Micro / high-tech spice (0..16 pts)
    spice = 0.0
    t2_both = (doc["first_t2_s"][0] is not None) and (doc["first_t2_s"][1] is not None)
    if t2_both:
        spice += 5.0
    sw = sum(doc["superweapons"]) + sum(doc["teleporters"])
    if sw > 0:
        spice += min(6.0, sw * 3.0)
        reasons.append("late-game superweapon/teleporter play")
    repairs = doc["seat_cmds"][0].get("repair", 0) + doc["seat_cmds"][1].get("repair", 0)
    focus = doc["seat_cmds"][0].get("attack", 0) + doc["seat_cmds"][1].get("attack", 0)
    if repairs >= 20 or focus >= 10:
        spice += 5.0
        reasons.append(f"high micro ({repairs} repairs, {focus} focus-fire)")
    if uplinks >= 12:
        reasons.append(f"{uplinks} Uplink captures")
    if total_lost >= 600:
        reasons.append(f"{total_lost} units destroyed")

    score = battle_pts + close_pts + cmd_pts + dur_pts + spice
    return (round(score, 2), reasons[:3])


def fmt_clock(seconds: float) -> str:
    s = int(round(seconds))
    return f"{s // 60}:{s % 60:02d}"


def build_report(tourney_dir: Path, render_top: int, repo_root: Path, viewer_bin: Path):
    report_path = tourney_dir / "report.json"
    if not report_path.is_file():
        sys.exit(f"Missing {report_path}")

    report = json.loads(report_path.read_text(encoding="utf-8"))
    entrants = report["entrants"]
    matches = report["matches"]
    standings = report.get("standings", [])

    # Enrich each match with VPR doctrine telemetry and excitement score
    enriched = []
    doc_totals = [Counter() for _ in entrants]
    t2_times = [[] for _ in entrants]
    kpi_lists = [defaultdict(list) for _ in entrants]
    seat_wins = [0, 0]  # seat 0 (Cyan), seat 1 (Amber)
    biome_wins = defaultdict(lambda: [0] * len(entrants))
    reason_wins = defaultdict(lambda: [0] * len(entrants))

    for idx, m in enumerate(matches):
        rel_rep = m.get("replay")
        vpr_path = (tourney_dir / rel_rep) if rel_rep else Path()
        doc = parse_vpr_doctrine(vpr_path)
        score, exc_reasons = excitement_score(m, doc, entrants)
        biome = planet_for_seed(int(m["seed"]))
        console_dir = tourney_dir / "consoles" / f"seed{m['seed']}-{m['seats'][0]}v{m['seats'][1]}"
        enriched.append({
            "index": idx + 1,
            "match": m,
            "biome": biome,
            "doctrine": doc,
            "excitement": score,
            "excitement_reasons": exc_reasons,
            "vpr_path": vpr_path,
            "console_dir": console_dir if console_dir.is_dir() else None,
        })

        if m.get("finished") and not m.get("error"):
            w = m.get("winner")
            if w is not None:
                if w == m["seats"][0]:
                    seat_wins[0] += 1
                elif w == m["seats"][1]:
                    seat_wins[1] += 1
                biome_wins[biome][w] += 1
                reason_wins[m.get("win_reason") or "other"][w] += 1

        for seat_idx, p in enumerate(m.get("players", [])):
            e = int(p["entrant"])
            for k, v in doc["seat_cmds"][seat_idx].items():
                doc_totals[e][k] += v
            if doc["first_t2_s"][seat_idx] is not None:
                t2_times[e].append(doc["first_t2_s"][seat_idx])
            kpi_lists[e]["peak_metal"].append(float(p.get("peak_metal_income", 0.0)))
            kpi_lists[e]["metal_floated"].append(float(p.get("avg_metal_floated", 0.0)))
            kpi_lists[e]["value_destroyed"].append(float(p.get("value_destroyed", 0.0)))
            kpi_lists[e]["value_lost"].append(float(p.get("value_lost", 0.0)))
            kpi_lists[e]["units_built"].append(float(p.get("units_built", 0)))
            kpi_lists[e]["units_lost"].append(float(p.get("units_lost", 0)))
            kpi_lists[e]["uplinks"].append(float(p.get("uplinks_captured", 0)))
            kpi_lists[e]["avg_ms"].append(float(p.get("avg_decision_ms", 0.0)))
            dec = max(1, int(p.get("decisions", 1)))
            kpi_lists[e]["tok_per_dec"].append(float(p.get("completion_tokens", 0)) / dec)
            kpi_lists[e]["cmds_per_dec"].append(float(p.get("commands", 0)) / dec)
            if p.get("first_factory_s") is not None:
                kpi_lists[e]["first_factory_s"].append(float(p["first_factory_s"]))

    # Paired-seed analysis (for 2-entrant head-to-head)
    paired_rows = []
    pair_deltas = []  # +1.0 for 2-0 entrant0, 0.0 for 1-1, -1.0 for 0-2
    e0_wins_total = 0
    e1_wins_total = 0
    draws_total = 0
    if len(entrants) == 2:
        by_seed = defaultdict(list)
        for item in enriched:
            by_seed[int(item["match"]["seed"])].append(item)
        for seed in sorted(by_seed.keys()):
            games = by_seed[seed]
            w0 = sum(1 for g in games if g["match"].get("finished") and not g["match"].get("error") and g["match"].get("winner") == 0)
            w1 = sum(1 for g in games if g["match"].get("finished") and not g["match"].get("error") and g["match"].get("winner") == 1)
            dr = sum(1 for g in games if g["match"].get("finished") and not g["match"].get("error") and g["match"].get("winner") is None)
            e0_wins_total += w0
            e1_wins_total += w1
            draws_total += dr
            if len(games) == 2 and (w0 + w1 + dr) == 2:
                pair_deltas.append((w0 - w1) / 2.0)
            paired_rows.append({
                "seed": seed,
                "biome": planet_for_seed(seed),
                "w0": w0,
                "w1": w1,
                "draws": dr,
                "games": games,
            })

    decided = e0_wins_total + e1_wins_total
    p_binom = exact_binomial_two_sided_p(e0_wins_total, decided) if decided > 0 else 1.0
    w0_ci = wilson_ci(e0_wins_total + 0.5 * draws_total, decided + draws_total)
    pair_ci = bootstrap_paired_ci(pair_deltas)
    pair_2_0 = sum(1 for d in pair_deltas if d > 0.5)
    pair_1_1 = sum(1 for d in pair_deltas if abs(d) < 0.1)
    pair_0_2 = sum(1 for d in pair_deltas if d < -0.5)
    decisive_pairs = pair_2_0 + pair_0_2
    p_paired = exact_binomial_two_sided_p(pair_2_0, decisive_pairs) if decisive_pairs > 0 else 1.0

    # Select Top N most exciting games with seed diversity preference (X.com allows at most 4 videos/post)
    top_limit = min(4, render_top) if render_top > 0 else 4
    ranked = sorted(enriched, key=lambda x: x["excitement"], reverse=True)
    top_games = []
    used_seeds = set()
    for item in ranked:
        if len(top_games) >= top_limit:
            break
        if item["excitement"] <= 0:
            continue
        if item["match"]["seed"] not in used_seeds:
            top_games.append(item)
            used_seeds.add(item["match"]["seed"])
    for item in ranked:
        if len(top_games) >= top_limit:
            break
        if item["excitement"] <= 0 or item in top_games:
            continue
        top_games.append(item)

    # Render Top N MP4s if requested
    rendered_mp4s = []
    if render_top > 0 and top_games:
        renders_dir = tourney_dir / "renders"
        renders_dir.mkdir(parents=True, exist_ok=True)
        for rank_idx, item in enumerate(top_games, start=1):
            m = item["match"]
            s0_name = entrants[m["seats"][0]]["name"]
            s1_name = entrants[m["seats"][1]]["name"]
            win_idx = m.get("winner")
            win_name = entrants[win_idx]["name"] if win_idx is not None else "draw"
            dur_s = float(m.get("ticks", 0)) / float(TICKS_PER_SECOND)
            # Target ~180-220s MP4 for X.com (well under X limits, fast-paced and readable)
            speed = max(4.0, min(10.0, round((dur_s / 195.0) * 2.0) / 2.0))
            mp4_name = f"top{rank_idx}_seed{m['seed']}_{s0_name}_vs_{s1_name}_{item['biome']}_win-{win_name}.mp4"
            mp4_path = renders_dir / mp4_name
            cmd = [
                str(viewer_bin),
                str(item["vpr_path"]),
                "--record-mp4", str(mp4_path),
                "--director",
                "--speed", f"{speed:.1f}",
                "--planet", item["biome"],
            ]
            if item["console_dir"] is not None:
                cmd.extend(["--hud-consoles", str(item["console_dir"])])
            print(f"[render {rank_idx}/{len(top_games)}] {' '.join(cmd)}", flush=True)
            if not mp4_path.is_file():
                subprocess.run(cmd, cwd=str(repo_root), check=True)
            rendered_mp4s.append({
                "rank": rank_idx,
                "seed": m["seed"],
                "biome": item["biome"],
                "seat0": s0_name,
                "seat1": s1_name,
                "winner": win_name,
                "win_reason": m.get("win_reason", ""),
                "duration": fmt_clock(dur_s),
                "speed": speed,
                "excitement": item["excitement"],
                "reasons": item["excitement_reasons"],
                "mp4": str(mp4_path),
            })

    # Write REPORT.md (zero em-dashes!)
    e0_name = entrants[0]["name"]
    e1_name = entrants[1]["name"] if len(entrants) > 1 else "Opponent"
    total_games = sum(1 for m in matches if m.get("finished") and not m.get("error"))
    total_windows = sum(int(m.get("windows", 0)) for m in matches)
    total_game_mins = sum(float(m.get("ticks", 0)) for m in matches) / float(TICKS_PER_SECOND) / 60.0
    total_cmds = sum(int(p.get("commands", 0)) for m in matches for p in m.get("players", []))

    lines = []
    lines.append(f"# Vector Protocol Bench v2 Report: {e0_name} vs {e1_name}")
    lines.append("")
    lines.append(f"- **Protocol:** Rules v{report.get('rules')} | Protocol v{report.get('protocol_version')} | Window: {int(report.get('window_ticks', 200)) // TICKS_PER_SECOND}s | Prompt digest: `{report.get('prompt_hash', '')}`")
    lines.append(f"- **Design:** {len(report.get('seeds', []))} frozen deterministic seeds (`{report.get('seeds', [])[0]}..{report.get('seeds', [])[-1]}`) x 2 mirrored seats = **{total_games} decided games**")
    lines.append(f"- **Scale:** {total_game_mins:.1f} minutes of RTS game time, {total_windows:,} simultaneous decision windows, {total_cmds:,} commands issued")
    lines.append("")

    if len(entrants) == 2:
        lines.append("## Headline Statistical Verdict")
        lines.append("")
        lines.append(f"- **Paired-Seed Record ({len(pair_deltas)} mirrored seeds, primary):** **{e0_name} {pair_2_0}W - {pair_1_1}T - {pair_0_2}L {e1_name}** (only `2-0` sweeps from both seats count as decisive; `1-1` splits are ties)")
        lines.append(f"- **Exact Paired Sign Test ({decisive_pairs} decisive seeds, {pair_2_0} vs {pair_0_2}):** `p = {p_paired:.4f}` ({'statistically significant at alpha=0.05' if p_paired < 0.05 else 'not statistically significant at alpha=0.05'}); paired score-delta bootstrap 95% CI: `[{pair_ci[0]:+.2f}, {pair_ci[1]:+.2f}]`")
        lines.append(f"- **Pooled Game Score ({total_games} games, secondary):** **{e0_name} {e0_wins_total} - {e1_wins_total} {e1_name}**" + (f" ({draws_total} draws)" if draws_total else "") + f" ({100.0 * (e0_wins_total + 0.5 * draws_total) / max(1, decided + draws_total):.1f}%, Wilson 95% CI: `{100.0 * w0_ci[0]:.1f}%` to `{100.0 * w0_ci[1]:.1f}%`, pooled binomial `p = {p_binom:.4f}`)")
        lines.append(f"- **Seat Symmetry Check:** Seat 0 (Cyan) won `{seat_wins[0]}` vs Seat 1 (Amber) won `{seat_wins[1]}` (binomial `p = {exact_binomial_two_sided_p(seat_wins[0], sum(seat_wins)):.4f}`)")
        lines.append("")

    lines.append("## Bradley-Terry Elo Standings")
    lines.append("")
    lines.append("| Rank | Entrant | Elo (95% Bootstrap CI) | W-D-L | Cmd / Dom / Score | Cmd OK | Bad/TO | ms/dec | tok/dec | Trade Ratio |")
    lines.append("|---:|---|---:|:---:|:---:|---:|:---:|---:|---:|---:|")
    for rank, st in enumerate(standings, start=1):
        lines.append(
            f"| {rank} | **{st['name']}** | {st['rating']:.1f} ({st['rating_ci_low']:.0f} to {st['rating_ci_high']:.0f}) | "
            f"{st['wins']}-{st['draws']}-{st['losses']} | {st['wins_commander']}/{st['wins_domination']}/{st['wins_score']} | "
            f"{100.0 * st['command_validity']:.2f}% | {st['invalid_replies']}/{st['timeouts']} | "
            f"{st['avg_decision_ms']:.0f} | {st['tokens_per_decision']:.0f} | {st['value_traded_ratio']:.2f}x |"
        )
    lines.append("")

    lines.append("## Continuous Macro, Micro & Doctrine KPIs (Mean +/- Std across all games)")
    lines.append("")
    lines.append(f"| Metric | {e0_name} | {e1_name} |")
    lines.append("|---|---:|---:|")
    def fmt_ms(e_idx: int, key: str, unit: str = "", prec: int = 1) -> str:
        mu, sd = mean_std(kpi_lists[e_idx][key])
        return f"{mu:.{prec}f} +/- {sd:.{prec}f}{unit}"
    lines.append(f"| Peak Metal Income (M/s) | {fmt_ms(0, 'peak_metal')} | {fmt_ms(1, 'peak_metal')} |")
    lines.append(f"| Avg Metal Floated | {fmt_ms(0, 'metal_floated', '', 0)} | {fmt_ms(1, 'metal_floated', '', 0)} |")
    lines.append(f"| First Factory Time (s) | {fmt_ms(0, 'first_factory_s', 's', 0)} | {fmt_ms(1, 'first_factory_s', 's', 0)} |")
    t2_0 = mean_std(t2_times[0])
    t2_1 = mean_std(t2_times[1])
    lines.append(f"| Time to T2 (s, reached n={len(t2_times[0])} vs {len(t2_times[1])}) | {t2_0[0]:.0f} +/- {t2_0[1]:.0f}s | {t2_1[0]:.0f} +/- {t2_1[1]:.0f}s |")
    lines.append(f"| Value Destroyed / game | {fmt_ms(0, 'value_destroyed', '', 0)} | {fmt_ms(1, 'value_destroyed', '', 0)} |")
    lines.append(f"| Units Lost / game | {fmt_ms(0, 'units_lost', '', 0)} | {fmt_ms(1, 'units_lost', '', 0)} |")
    lines.append(f"| Uplinks Captured / game | {fmt_ms(0, 'uplinks')} | {fmt_ms(1, 'uplinks')} |")
    lines.append(f"| Commands / turn (APM) | {fmt_ms(0, 'cmds_per_dec', '', 2)} | {fmt_ms(1, 'cmds_per_dec', '', 2)} |")
    lines.append(f"| Completion Tokens / turn | {fmt_ms(0, 'tok_per_dec', '', 0)} | {fmt_ms(1, 'tok_per_dec', '', 0)} |")
    lines.append(f"| Decision Latency (ms) | {fmt_ms(0, 'avg_ms', ' ms', 0)} | {fmt_ms(1, 'avg_ms', ' ms', 0)} |")
    for cmd_key, label in [
        ("resume", "Fabber Assist (`resume`) orders"),
        ("repair", "Field Repair (`repair`) orders"),
        ("reclaim", "Wreck Reclaim (`reclaim`) orders"),
        ("attack", "Explicit Focus-Fire (`attack`) orders"),
        ("move", "Individual Squad Move (`move`) orders"),
        ("move_group", "Group Move (`move_group`) orders"),
        ("set_stance", "Tactical Stance (`set_stance`) orders"),
        ("guard", "Escort (`guard`) orders"),
    ]:
        lines.append(f"| Total {label} | {doc_totals[0].get(cmd_key, 0):,} | {doc_totals[1].get(cmd_key, 0):,} |")
    lines.append("")

    if paired_rows:
        lines.append("## Paired-Seed Breakdown (Each Seed Played From Both Sides)")
        lines.append("")
        lines.append(f"| Seed | Biome | {e0_name} - {e1_name} | Game A (Seat 0 = {e0_name}) | Game B (Seat 0 = {e1_name}) |")
        lines.append("|---:|---|:---:|---|---|")
        for row in paired_rows:
            g_a = next((g for g in row["games"] if g["match"]["seats"][0] == 0), None)
            g_b = next((g for g in row["games"] if g["match"]["seats"][0] == 1), None)
            def fmt_g(g):
                if not g:
                    return "-"
                m = g["match"]
                w = entrants[m["winner"]]["name"] if m.get("winner") is not None else "Draw"
                return f"{w} ({m.get('win_reason', '')}, {fmt_clock(m['ticks'] / TICKS_PER_SECOND)})"
            lines.append(f"| {row['seed']} | {row['biome']} | {row['w0']}-{row['w1']} | {fmt_g(g_a)} | {fmt_g(g_b)} |")
        lines.append("")

    top_n = len(top_games)
    lines.append(f"## Top {top_n} Most Exciting Games (Selected for X.com MP4 Renders)")
    lines.append("")
    lines.append(f"| Rank | Seed | Biome | Matchup (Cyan vs Amber) | Winner | Duration | Score | Why It Made Top {top_n} |")
    lines.append("|---:|---:|---|---|---|---|---:|---|")
    for rank_idx, item in enumerate(top_games, start=1):
        m = item["match"]
        s0 = entrants[m["seats"][0]]["name"]
        s1 = entrants[m["seats"][1]]["name"]
        w = entrants[m["winner"]]["name"] if m.get("winner") is not None else "Draw"
        lines.append(
            f"| #{rank_idx} | {m['seed']} | {item['biome']} | {s0} vs {s1} | **{w}** ({m.get('win_reason', '')}) | "
            f"{fmt_clock(m['ticks'] / TICKS_PER_SECOND)} | {item['excitement']:.1f} | {', '.join(item['excitement_reasons'])} |"
        )
    lines.append("")

    lines.append("## Full Match Log")
    lines.append("")
    lines.append("| # | Seed | Biome | Cyan (Seat 0) | Amber (Seat 1) | Winner | Reason | Duration | Value Destroyed (C vs A) | Excitement |")
    lines.append("|---:|---:|---|---|---|---|---|---:|---:|---:|")
    for item in enriched:
        m = item["match"]
        s0 = entrants[m["seats"][0]]["name"]
        s1 = entrants[m["seats"][1]]["name"]
        w = entrants[m["winner"]]["name"] if m.get("winner") is not None else "Draw"
        players = m.get("players") or []
        d0 = players[0]["value_destroyed"] if len(players) > 0 else 0.0
        d1 = players[1]["value_destroyed"] if len(players) > 1 else 0.0
        lines.append(
            f"| {item['index']} | {m['seed']} | {item['biome']} | {s0} | {s1} | {w} | {m.get('win_reason', '')} | "
            f"{fmt_clock(m['ticks'] / TICKS_PER_SECOND)} | {d0/1000:.1f}k vs {d1/1000:.1f}k | {item['excitement']:.1f} |"
        )
    lines.append("")

    report_md = "\n".join(lines)
    (tourney_dir / "REPORT.md").write_text(report_md, encoding="utf-8")

    # Write X_POST.md (copy-paste ready, zero em-dashes!)
    winner_name = e0_name if e0_wins_total >= e1_wins_total else e1_name
    hi_w = max(e0_wins_total, e1_wins_total)
    lo_w = min(e0_wins_total, e1_wins_total)
    if e0_wins_total == e1_wins_total:
        score_line = f"Final score: Tied {e0_wins_total}-{e1_wins_total}" + (f" ({draws_total} draws)" if draws_total else "") + "."
    else:
        score_line = f"Final score: {winner_name} wins {hi_w}-{lo_w}" + (f" ({draws_total} draws)" if draws_total else "") + "."
    if pair_2_0 == pair_0_2:
        paired_line = f"Paired-seed record ({len(pair_deltas)} mirrored seeds): Tied {pair_2_0}W-{pair_1_1}T-{pair_0_2}L (exact paired sign test p = {p_paired:.4f}, paired delta 95% CI [{pair_ci[0]:+.2f}, {pair_ci[1]:+.2f}])."
    else:
        p_win = e0_name if pair_2_0 > pair_0_2 else e1_name
        paired_line = f"Paired-seed record ({len(pair_deltas)} mirrored seeds): {p_win} leads {max(pair_2_0, pair_0_2)}W-{pair_1_1}T-{min(pair_2_0, pair_0_2)}L (exact paired sign test p = {p_paired:.4f}, paired delta 95% CI [{pair_ci[0]:+.2f}, {pair_ci[1]:+.2f}])."
    e0_wr = 100.0 * (e0_wins_total + 0.5 * draws_total) / max(1, decided + draws_total)
    x_lines = [
        f"We ran 10 paired mirrored seeds (20 games with Cyan/Amber seats swapped) of {e0_name} vs {e1_name} in Vector Protocol.",
        "",
        paired_line,
        f"{score_line} ({e0_name} {e0_wr:.1f}%, Wilson 95% CI {100.0 * w0_ci[0]:.1f}%-{100.0 * w0_ci[1]:.1f}%, pooled p = {p_binom:.4f}).",
        f"Seat symmetry check: Cyan {seat_wins[0]} - Amber {seat_wins[1]} (p = {exact_binomial_two_sided_p(seat_wins[0], sum(seat_wins)):.4f}).",
        "",
        f"Scale: {total_game_mins:.0f} min game time, {total_windows:,} simultaneous turns, {total_cmds:,} commands across all 6 biomes.",
        "",
        f"Top {top_n} most exciting matches (rendered in 1600x900 with live dual-cam PiP + LLM thought terminals):",
    ]
    for rank_idx, item in enumerate(top_games, start=1):
        m = item["match"]
        w = entrants[m["winner"]]["name"] if m.get("winner") is not None else "Draw"
        x_lines.append(
            f"{rank_idx}. Seed {m['seed']} ({item['biome']}) - {w} via {m.get('win_reason', '')} ({fmt_clock(m['ticks'] / TICKS_PER_SECOND)}): {', '.join(item['excitement_reasons'])}"
        )
    (tourney_dir / "X_POST.md").write_text("\n".join(x_lines) + "\n", encoding="utf-8")

    # Write machine-readable summary.json
    summary = {
        "entrants": entrants,
        "total_decided_games": total_games,
        "series_score": {e0_name: e0_wins_total, e1_name: e1_wins_total, "draws": draws_total},
        "binomial_p_two_sided": p_binom,
        "wilson_ci_95": list(w0_ci),
        "paired_seeds": {
            "sweeps_e0": pair_2_0,
            "splits": pair_1_1,
            "sweeps_e1": pair_0_2,
            "decisive_pairs": decisive_pairs,
            "paired_sign_test_p_two_sided": p_paired,
            "delta_ci_95": list(pair_ci),
        },
        "seat_symmetry": {"cyan": seat_wins[0], "amber": seat_wins[1]},
        "standings": standings,
        "doctrine_totals": [dict(c) for c in doc_totals],
        "top_games": rendered_mp4s if rendered_mp4s else [
            {
                "rank": i + 1,
                "seed": g["match"]["seed"],
                "biome": g["biome"],
                "excitement": g["excitement"],
                "reasons": g["excitement_reasons"],
                "replay": str(g["vpr_path"]),
            }
            for i, g in enumerate(top_games)
        ],
    }
    (tourney_dir / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(f"Wrote {tourney_dir / 'REPORT.md'}, {tourney_dir / 'X_POST.md'}, and {tourney_dir / 'summary.json'}")
    if rendered_mp4s:
        print(f"Rendered {len(rendered_mp4s)} X.com MP4s in {tourney_dir / 'renders'}")


def main():
    ap = argparse.ArgumentParser(description="Generate Bench v2 statistical report and render Top-N X.com MP4s.")
    ap.add_argument("tourney_dir", help="Tournament output directory containing report.json and replays/")
    ap.add_argument("--render-top", type=int, default=0, help="Render the top N most exciting games as 1600x900 MP4s")
    ap.add_argument("--repo-root", default=".", help="Path to vector-protocol repository root")
    ap.add_argument("--viewer", default="./target/release/vp-viewer", help="Path to vp-viewer binary")
    args = ap.parse_args()
    repo_root = Path(args.repo_root).resolve()
    viewer_bin = Path(args.viewer)
    if not viewer_bin.is_absolute():
        viewer_bin = (repo_root / viewer_bin).resolve()
    build_report(Path(args.tourney_dir).resolve(), args.render_top, repo_root, viewer_bin)


if __name__ == "__main__":
    main()
