#!/usr/bin/env python3
"""Deep gameplay and LLM behavioral analysis for Vector Protocol Bench v2 (20-game series).

Parses all 40 per-seat console logs (p0.log, p1.log) alongside analysis.json to extract:
  1. Phase-by-phase economy, stall/overflow rates, and army scaling curves
  2. Build-phase opening fingerprints (0:00 to 2:00)
  3. Unit production mix, domain/tier shares, and combined-arms adaptation
  4. Commander positioning, danger-response rate, and fatal kill autopsies
  5. LLM cognitive profile (scratchpad note revision rate, strategic focus, token/latency
     trajectory, command rejection forensics, and verbatim turning-point excerpts)
  6. Per-seed causal autopsies across all 10 mirrored seed pairs

Standard post-run tool for every 20-game benchmark series.
"""
import argparse
import json
import math
import re
import statistics
from collections import Counter, defaultdict
from pathlib import Path

ANSI_RE = re.compile(r"\x1b\[[0-9;]*m")
WIN_RE = re.compile(r"^━━ window (\d+) · (\d+):(\d+) ━━$")
YOU_RE = re.compile(
    r"YOU: metal (\d+)/(\d+) \(\+([0-9.]+)/s, demand ([0-9.]+)/s\), "
    r"energy (\d+)/(\d+) \(\+([0-9.]+)/s, demand ([0-9.]+)/s\), "
    r"score (\d+), (\d+)/(\d+) units, (\d+) structures, commander #(\d+)"
)
CMD_LINE_RE = re.compile(
    r"^\s+#(\d+) (commanders/\S+) at \(([-\d.]+),([-\d.]+)\) hp (\d+)% order (.+)$"
)
DOM_RE = re.compile(r"dom timer you (\d+)s / enemy (\d+)s")
FOOTER_RE = re.compile(
    r"([0-9.]+)s · (\d+) prompt \+ (\d+) completion tokens · ([0-9.]+) tok/s · (\d+) commands, (\d+) rejected"
)
REJECT_RE = re.compile(r"^rejected \[\d+\]: command \d+:\s*(.+)$")

T2_HINTS = ("_adv", "colossus", "artillery_long", "nuke", "anti_nuke", "teleporter", "unit_cannon", "battleship", "nuclear_sub", "hover_destroyer", "missile_ship", "orbital_battleship", "orbital_laser")
AA_UNITS = {"air/fighter", "air/fighter_adv", "land/bot_aa", "land/aa_missile_vehicle", "land/tank_flak", "land/bot_flak_adv", "land/air_defense", "land/air_defense_adv"}
ARTY_UNITS = {"land/bot_grenadier", "land/tank_heavy_mortar", "land/bot_tactical_missile", "land/tank_missile_adv", "land/artillery_short", "land/artillery_long", "land/tactical_missile_launcher", "sea/missile_ship"}
RADAR_UNITS = {"land/radar", "land/radar_adv", "orbital/deep_space_radar", "orbital/radar_satellite", "orbital/radar_satellite_adv"}

TOPICS = {
    "T2 / Tech": re.compile(r"\b(t2|adv|advanced|tech|factory_adv|tier.?2)\b", re.I),
    "Uplinks / Dom": re.compile(r"\b(uplink|domination|capture|cap|center|control)\b", re.I),
    "Eco / Stall": re.compile(r"\b(metal|energy|extractor|mex|eco|economy|stall|storage|power)\b", re.I),
    "Commander": re.compile(r"\b(commander|comm|snipe|retreat|protect|safe|hp)\b", re.I),
    "Air / AA": re.compile(r"\b(air|fighter|bomber|gunship|aa|anti.?air|sam|flak|sky)\b", re.I),
    "Flank / Push": re.compile(r"\b(push|flank|attack|assault|pressure|raid|advance|strike)\b", re.I),
    "Defense / Fortify": re.compile(r"\b(defend|defense|turret|fortify|hold|guard|border)\b", re.I),
    "Repair / Reclaim": re.compile(r"\b(repair|reclaim|assist|wreck|resume)\b", re.I),
    "Radar / Recon": re.compile(r"\b(radar|scout|vision|recon|intel)\b", re.I),
}


def clean_prose(text: str) -> str:
    """Enforce zero em-dashes / en-dashes in any extracted or quoted prose."""
    return (
        text.replace("\u2014", " - ")
        .replace("\u2013", "-")
        .replace("\n", " ")
        .strip()
    )


def classify_rejection(msg: str) -> str:
    m = msg.lower()
    if "cannot build" in m:
        return "Wrong fabber tech tier / build list"
    if "metal extractor must be placed on a metal spot" in m or "metal spot" in m:
        return "Off-spot or taken metal extractor"
    if "build queue is full" in m:
        return "Fabber 12-slot build queue full"
    if "belong to the enemy" in m or "belongs to the enemy" in m or "not yours" in m:
        return "Targeted enemy or foreign unit ID"
    if "cannot assist" in m:
        return "Invalid fabber domain assist (e.g. orbital on surface)"
    if "no longer exists" in m or "destroyed" in m or "unknown unit" in m or "not found" in m:
        return "Stale or destroyed unit ID"
    if "cannot train" in m or "factory" in m:
        return "Invalid factory train request"
    if "overlap" in m or "blocked" in m or "terrain" in m or "water" in m or "cliff" in m:
        return "Blocked or invalid terrain placement"
    if "already" in m or "idle" in m or "nothing to" in m:
        return "Redundant or no-op command"
    return f"Other ({clean_prose(msg)[:55]})"


def classify_unit_domain(uid: str) -> str:
    if "fabrication" in uid:
        return "Fabber"
    if uid.startswith("air/"):
        return "Air"
    if uid.startswith("sea/"):
        return "Naval"
    if uid.startswith("orbital/"):
        return "Orbital"
    if "tank_" in uid or "vehicle" in uid or "aa_missile_vehicle" in uid or "land_scout" in uid or "colossus" in uid:
        return "Vehicle"
    return "Bot"


def is_t2_unit(uid: str) -> bool:
    return any(h in uid for h in T2_HINTS)


def parse_console_log(path: Path):
    """Parse one seat's p0.log or p1.log into structured per-window records."""
    text = ANSI_RE.sub("", path.read_text(errors="ignore"))
    lines = text.splitlines()
    windows = []
    cur = None
    in_reply = False
    reply_buf = []

    def finish_reply():
        nonlocal in_reply, reply_buf
        if cur is not None and reply_buf:
            raw = "\n".join(reply_buf).strip()
            cur["reply_raw"] = raw
            try:
                obj = json.loads(raw)
                if isinstance(obj, dict):
                    cur["intent"] = clean_prose(str(obj.get("intent", "")))
                    cur["note"] = clean_prose(str(obj.get("note", "")))
                    cur["commands"] = obj.get("commands", []) if isinstance(obj.get("commands"), list) else []
            except Exception:
                # Fallback: try to extract JSON object inside text
                m = re.search(r"\{.*\}", raw, re.S)
                if m:
                    try:
                        obj = json.loads(m.group(0))
                        if isinstance(obj, dict):
                            cur["intent"] = clean_prose(str(obj.get("intent", "")))
                            cur["note"] = clean_prose(str(obj.get("note", "")))
                            cur["commands"] = obj.get("commands", []) if isinstance(obj.get("commands"), list) else []
                    except Exception:
                        pass
        in_reply = False
        reply_buf = []

    for ln in lines:
        s = ln.strip()
        wm = WIN_RE.match(s)
        if wm:
            finish_reply()
            if cur is not None:
                windows.append(cur)
            t_sec = int(wm.group(2)) * 60 + int(wm.group(3))
            cur = {
                "window": int(wm.group(1)),
                "t": t_sec,
                "metal": 0, "metal_cap": 2500, "metal_in": 0.0, "metal_dem": 0.0,
                "energy": 0, "energy_cap": 45000, "energy_in": 0.0, "energy_dem": 0.0,
                "score": 0, "units": 0, "unit_cap": 65, "structures": 0,
                "cmd_id": None, "cmd_lat": None, "cmd_lon": None, "cmd_hp": None, "cmd_order": "",
                "dom_you": 0, "dom_enemy": 0,
                "enemy_visible": False,
                "intent": "", "note": "", "commands": [],
                "rejections": [],
                "latency_s": None, "prompt_tok": 0, "comp_tok": 0, "tok_s": 0.0,
                "accepted_n": 0, "rejected_n": 0,
            }
            continue
        if cur is None:
            continue

        if s == "reply":
            in_reply = True
            reply_buf = []
            continue
        if in_reply:
            if s.startswith("orders") or s.startswith("rejected") or FOOTER_RE.match(s):
                finish_reply()
            else:
                reply_buf.append(ln)
                continue

        ym = YOU_RE.search(ln)
        if ym:
            cur["metal"] = int(ym.group(1))
            cur["metal_cap"] = max(1, int(ym.group(2)))
            cur["metal_in"] = float(ym.group(3))
            cur["metal_dem"] = float(ym.group(4))
            cur["energy"] = int(ym.group(5))
            cur["energy_cap"] = max(1, int(ym.group(6)))
            cur["energy_in"] = float(ym.group(7))
            cur["energy_dem"] = float(ym.group(8))
            cur["score"] = int(ym.group(9))
            cur["units"] = int(ym.group(10))
            cur["unit_cap"] = int(ym.group(11))
            cur["structures"] = int(ym.group(12))
            cur["cmd_id"] = int(ym.group(13))
            continue

        dm = DOM_RE.search(ln)
        if dm:
            cur["dom_you"] = int(dm.group(1))
            cur["dom_enemy"] = int(dm.group(2))
            continue

        cm = CMD_LINE_RE.match(ln)
        if cm:
            cur["cmd_lat"] = float(cm.group(3))
            cur["cmd_lon"] = float(cm.group(4))
            cur["cmd_hp"] = int(cm.group(5))
            cur["cmd_order"] = cm.group(6).strip()
            continue

        if ln.startswith("  #") and "enemy" in ln.lower():
            cur["enemy_visible"] = True

        rm = REJECT_RE.match(s)
        if rm:
            cur["rejections"].append(clean_prose(rm.group(1)))
            continue

        fm = FOOTER_RE.match(s)
        if fm:
            cur["latency_s"] = float(fm.group(1))
            cur["prompt_tok"] = int(fm.group(2))
            cur["comp_tok"] = int(fm.group(3))
            cur["tok_s"] = float(fm.group(4))
            cur["accepted_n"] = int(fm.group(5))
            cur["rejected_n"] = int(fm.group(6))
            continue

    finish_reply()
    if cur is not None:
        windows.append(cur)
    return windows


def analyze_series(bench_dir: Path, model_a: str, disp_a: str, model_b: str, disp_b: str):
    analysis = json.loads((bench_dir / "analysis.json").read_text())
    matches = analysis["matches"]
    consoles_dir = bench_dir / "consoles"

    models = [model_a, model_b]
    disp = {model_a: disp_a, model_b: disp_b}

    # Per-model accumulators
    bucket_metal = {m: defaultdict(list) for m in models}
    bucket_units = {m: defaultdict(list) for m in models}
    bucket_score = {m: defaultdict(list) for m in models}
    bucket_energy = {m: defaultdict(list) for m in models}
    phase_tokens = {m: defaultdict(list) for m in models}
    phase_latency = {m: defaultdict(list) for m in models}

    stall_stats = {m: Counter() for m in models}  # total_win, metal_stall, metal_float, energy_stall
    build_phase_builds = {m: Counter() for m in models}
    all_builds = {m: Counter() for m in models}
    turn1_t2_games = {m: 0 for m in models}
    build_phase_t2_games = {m: 0 for m in models}
    build_phase_fabbers = {m: [] for m in models}
    build_phase_combat = {m: [] for m in models}

    trains = {m: Counter() for m in models}
    domain_trains = {m: Counter() for m in models}
    tier_trains = {m: Counter() for m in models}
    counter_play = {m: Counter() for m in models}

    cmd_positions = {m: [] for m in models}  # dist from home (0, 52)
    cmd_min_lon = {m: [] for m in models}    # per-game deepest push
    cmd_turns_forward = {m: Counter() for m in models}  # total, past_35, past_10, past_0
    cmd_danger = {m: Counter() for m in models}  # hp_lt85, reacted_lt85, hp_lt50, reacted_lt50

    note_stats = {m: {"lengths": [], "intent_lengths": [], "total": 0, "revised": 0, "empty": 0} for m in models}
    topic_hits = {m: Counter() for m in models}
    topic_turns = {m: 0 for m in models}
    rejection_cats = {m: Counter() for m in models}
    rejection_examples = {m: defaultdict(list) for m in models}
    resume_per_turn = {m: [] for m in models}
    cmd_per_turn = {m: [] for m in models}

    # Commander kill autopsies & turning-point quotes
    kill_autopsies = []
    match_excerpts = {}  # match_name -> list of curated quotes
    per_seed = defaultdict(dict)

    for m in matches:
        mname = m["tag"]
        seed = m["seed"]
        leg = "A" if "_a_" in mname else "B"
        per_seed[seed][leg] = m

        m_dir = consoles_dir / mname
        for seat, agent in ((0, m["p0"]), (1, m["p1"])):
            if agent not in models:
                continue
            log_path = m_dir / f"p{seat}.log"
            if not log_path.exists():
                continue
            wins = parse_console_log(log_path)
            if not wins:
                continue

            prev_note = None
            game_min_lon = 52.0
            bp_fab = 0
            bp_comb = 0
            had_t1_t2 = False
            had_bp_t2 = False
            turn_quotes = []

            for w in wins:
                t = w["t"]
                b = min(720, (t // 60) * 60)
                bucket_metal[agent][b].append(w["metal_in"])
                bucket_units[agent][b].append(w["units"])
                bucket_score[agent][b].append(w["score"])
                bucket_energy[agent][b].append(w["energy_in"])

                phase = (
                    "Build (0-2m)" if t < 120 else
                    "Early (2-5m)" if t < 300 else
                    "Mid (5-9m)" if t < 540 else
                    "Late (9m+)"
                )
                if w["comp_tok"] > 0:
                    phase_tokens[agent][phase].append(w["comp_tok"])
                if w["latency_s"] is not None:
                    phase_latency[agent][phase].append(w["latency_s"])

                stall_stats[agent]["total_win"] += 1
                if w["metal"] < 120 and w["metal_dem"] > w["metal_in"] * 1.15:
                    stall_stats[agent]["metal_stall"] += 1
                if w["metal"] >= w["metal_cap"] * 0.95:
                    stall_stats[agent]["metal_float"] += 1
                if w["energy"] < 500 and w["energy_dem"] > w["energy_in"] * 1.05:
                    stall_stats[agent]["energy_stall"] += 1

                # Notes & intents
                note = w["note"]
                intent = w["intent"]
                note_stats[agent]["total"] += 1
                note_stats[agent]["lengths"].append(len(note))
                note_stats[agent]["intent_lengths"].append(len(intent))
                if not note:
                    note_stats[agent]["empty"] += 1
                if prev_note is not None and note != prev_note:
                    note_stats[agent]["revised"] += 1
                prev_note = note

                combined_txt = f"{intent} {note}"
                topic_turns[agent] += 1
                for tname, rx in TOPICS.items():
                    if rx.search(combined_txt):
                        topic_hits[agent][tname] += 1

                # Commands
                cmds = w["commands"]
                cmd_per_turn[agent].append(len(cmds))
                res_n = sum(1 for c in cmds if isinstance(c, dict) and c.get("cmd") == "resume")
                resume_per_turn[agent].append(res_n)

                cmd_retreat_or_repair = False
                cid = w["cmd_id"]
                for c in cmds:
                    if not isinstance(c, dict):
                        continue
                    ctype = c.get("cmd", "")
                    if ctype == "build":
                        d = str(c.get("def", ""))
                        all_builds[agent][d] += 1
                        if d in RADAR_UNITS:
                            counter_play[agent]["radar_built"] += 1
                        if d in AA_UNITS:
                            counter_play[agent]["aa_turrets_built"] += 1
                        if d in ARTY_UNITS:
                            counter_play[agent]["arty_structures_built"] += 1
                        if t < 120:
                            build_phase_builds[agent][d] += 1
                            if "factory_adv" in d:
                                had_bp_t2 = True
                                if w["window"] == 1:
                                    had_t1_t2 = True
                    elif ctype == "train":
                        d = str(c.get("def", ""))
                        cnt = int(c.get("count", 1) or 1)
                        cnt = max(1, min(cnt, 20))
                        trains[agent][d] += cnt
                        dom = classify_unit_domain(d)
                        domain_trains[agent][dom] += cnt
                        tier_trains[agent]["T2" if is_t2_unit(d) else "T1"] += cnt
                        if d in AA_UNITS:
                            counter_play[agent]["aa_units_trained"] += cnt
                        if d in ARTY_UNITS:
                            counter_play[agent]["arty_units_trained"] += cnt
                        if t < 120:
                            if dom == "Fabber":
                                bp_fab += cnt
                            else:
                                bp_comb += cnt
                    elif ctype == "move" and cid is not None:
                        ids = c.get("ids", [])
                        if isinstance(ids, list) and cid in ids:
                            lat = float(c.get("lat", 0.0) or 0.0)
                            lon = float(c.get("lon", 52.0) or 52.0)
                            if w["cmd_lon"] is not None and lon > w["cmd_lon"] + 2.0:
                                cmd_retreat_or_repair = True
                    elif ctype == "repair" and cid is not None:
                        if c.get("target") == cid or c.get("target") is None:
                            cmd_retreat_or_repair = True

                # Commander positioning & danger response
                if w["cmd_lat"] is not None and w["cmd_lon"] is not None:
                    d_home = math.hypot(w["cmd_lat"] - 0.0, w["cmd_lon"] - 52.0) * 10.0
                    cmd_positions[agent].append(d_home)
                    if w["cmd_lon"] < game_min_lon:
                        game_min_lon = w["cmd_lon"]
                    cmd_turns_forward[agent]["total"] += 1
                    if w["cmd_lon"] < 35.0:
                        cmd_turns_forward[agent]["past_35"] += 1
                    if w["cmd_lon"] < 10.0:
                        cmd_turns_forward[agent]["past_10"] += 1
                    if w["cmd_lon"] < 0.0:
                        cmd_turns_forward[agent]["past_0"] += 1

                    if w["cmd_hp"] is not None and w["cmd_hp"] < 85:
                        cmd_danger[agent]["hp_lt85"] += 1
                        if cmd_retreat_or_repair:
                            cmd_danger[agent]["reacted_lt85"] += 1
                    if w["cmd_hp"] is not None and w["cmd_hp"] < 50:
                        cmd_danger[agent]["hp_lt50"] += 1
                        if cmd_retreat_or_repair:
                            cmd_danger[agent]["reacted_lt50"] += 1

                # Rejections
                for rmsg in w["rejections"]:
                    cat = classify_rejection(rmsg)
                    rejection_cats[agent][cat] += 1
                    if len(rejection_examples[agent][cat]) < 2:
                        rejection_examples[agent][cat].append(f"{mname} w{w['window']}: {rmsg[:110]}")

                # Save candidate quotes for turning points
                if w["window"] == 1 and intent:
                    turn_quotes.append(("Opening (0:00)", w["window"], t, agent, seat, intent, note))
                elif t in (300, 360) and intent:
                    turn_quotes.append((f"Mid-Game ({t//60}:{t%60:02d})", w["window"], t, agent, seat, intent, note))
                elif w["cmd_hp"] is not None and w["cmd_hp"] <= 60 and intent:
                    turn_quotes.append((f"Commander Crisis ({t//60}:{t%60:02d}, HP {w['cmd_hp']}%)", w["window"], t, agent, seat, intent, note))

            if had_t1_t2:
                turn1_t2_games[agent] += 1
            if had_bp_t2:
                build_phase_t2_games[agent] += 1
            build_phase_fabbers[agent].append(bp_fab)
            build_phase_combat[agent].append(bp_comb)
            cmd_min_lon[agent].append(game_min_lon)

            # Final-minute autopsy for loser in commander-kill matches
            loser = m["p1"] if m["winner"] == m["p0"] else m["p0"]
            if m["win_reason"] == "commander" and agent == loser:
                last_w = wins[-1]
                prev_hp = [w["cmd_hp"] for w in wins[-4:] if w["cmd_hp"] is not None]
                dist_end = (
                    math.hypot(last_w["cmd_lat"], last_w["cmd_lon"] - 52.0) * 10.0
                    if last_w["cmd_lat"] is not None else 0.0
                )
                aware = bool(TOPICS["Commander"].search(f"{last_w['intent']} {last_w['note']}"))
                kill_autopsies.append({
                    "match": mname,
                    "seed": seed,
                    "leg": leg,
                    "loser": agent,
                    "winner": m["winner"],
                    "duration_s": m["game_s"],
                    "last_cmd_lon": last_w["cmd_lon"],
                    "dist_from_home": round(dist_end, 1),
                    "hp_trail": prev_hp,
                    "aware_in_final_turn": aware,
                    "final_intent": last_w["intent"][:160],
                })

            match_excerpts.setdefault(mname, []).extend(turn_quotes)

    # Summarize per-model structures
    def summarize_model(agent):
        tot_w = max(1, stall_stats[agent]["total_win"])
        tot_tr = max(1, sum(trains[agent].values()))
        tot_cmd_t = max(1, cmd_turns_forward[agent]["total"])
        nt = note_stats[agent]
        rev_denom = max(1, nt["total"] - 20)  # subtract window 1 of each game
        buckets = sorted(set(bucket_metal[agent].keys()))
        curves = []
        for b in buckets:
            if len(bucket_metal[agent][b]) >= 3:
                curves.append({
                    "t_min": b // 60,
                    "n_games": len(bucket_metal[agent][b]),
                    "metal_in": round(statistics.mean(bucket_metal[agent][b]), 1),
                    "units": round(statistics.mean(bucket_units[agent][b]), 1),
                    "score": round(statistics.mean(bucket_score[agent][b]), 0),
                    "energy_in": round(statistics.mean(bucket_energy[agent][b]), 0),
                })
        return {
            "display": disp[agent],
            "total_windows": stall_stats[agent]["total_win"],
            "economy": {
                "metal_stall_pct": round(100.0 * stall_stats[agent]["metal_stall"] / tot_w, 1),
                "metal_float_pct": round(100.0 * stall_stats[agent]["metal_float"] / tot_w, 1),
                "energy_stall_pct": round(100.0 * stall_stats[agent]["energy_stall"] / tot_w, 1),
                "curves": curves,
            },
            "opening": {
                "turn1_t2_games": turn1_t2_games[agent],
                "build_phase_t2_games": build_phase_t2_games[agent],
                "mean_bp_fabbers": round(statistics.mean(build_phase_fabbers[agent]), 2) if build_phase_fabbers[agent] else 0.0,
                "mean_bp_combat": round(statistics.mean(build_phase_combat[agent]), 2) if build_phase_combat[agent] else 0.0,
                "top_bp_structures": build_phase_builds[agent].most_common(8),
                "top_all_structures": all_builds[agent].most_common(10),
            },
            "composition": {
                "total_trained": sum(trains[agent].values()),
                "t1_pct": round(100.0 * tier_trains[agent]["T1"] / tot_tr, 1),
                "t2_pct": round(100.0 * tier_trains[agent]["T2"] / tot_tr, 1),
                "domains": {k: {"count": v, "pct": round(100.0 * v / tot_tr, 1)} for k, v in domain_trains[agent].most_common()},
                "top_units": [(u, c, round(100.0 * c / tot_tr, 1)) for u, c in trains[agent].most_common(10)],
                "counter_play": dict(counter_play[agent]),
            },
            "commander": {
                "mean_dist_from_home": round(statistics.mean(cmd_positions[agent]), 1) if cmd_positions[agent] else 0.0,
                "mean_deepest_lon": round(statistics.mean(cmd_min_lon[agent]), 1) if cmd_min_lon[agent] else 52.0,
                "pct_turns_past_perimeter": round(100.0 * cmd_turns_forward[agent]["past_35"] / tot_cmd_t, 1),
                "pct_turns_near_midfield": round(100.0 * cmd_turns_forward[agent]["past_10"] / tot_cmd_t, 1),
                "pct_turns_enemy_half": round(100.0 * cmd_turns_forward[agent]["past_0"] / tot_cmd_t, 1),
                "danger_turns_lt85": cmd_danger[agent]["hp_lt85"],
                "danger_react_lt85_pct": round(100.0 * cmd_danger[agent]["reacted_lt85"] / max(1, cmd_danger[agent]["hp_lt85"]), 1),
                "danger_turns_lt50": cmd_danger[agent]["hp_lt50"],
                "danger_react_lt50_pct": round(100.0 * cmd_danger[agent]["reacted_lt50"] / max(1, cmd_danger[agent]["hp_lt50"]), 1),
            },
            "cognition": {
                "mean_note_chars": round(statistics.mean(nt["lengths"]), 1) if nt["lengths"] else 0.0,
                "mean_intent_chars": round(statistics.mean(nt["intent_lengths"]), 1) if nt["intent_lengths"] else 0.0,
                "note_revision_pct": round(100.0 * nt["revised"] / rev_denom, 1),
                "mean_cmds_per_turn": round(statistics.mean(cmd_per_turn[agent]), 2) if cmd_per_turn[agent] else 0.0,
                "mean_resumes_per_turn": round(statistics.mean(resume_per_turn[agent]), 2) if resume_per_turn[agent] else 0.0,
                "topics_pct": {k: round(100.0 * topic_hits[agent][k] / max(1, topic_turns[agent]), 1) for k in TOPICS},
                "phase_tokens": {p: round(statistics.mean(v), 1) for p, v in phase_tokens[agent].items() if v},
                "phase_latency_s": {p: round(statistics.mean(v), 2) for p, v in phase_latency[agent].items() if v},
                "total_rejections": sum(rejection_cats[agent].values()),
                "rejection_breakdown": rejection_cats[agent].most_common(),
                "rejection_examples": {k: v for k, v in rejection_examples[agent].items()},
            },
        }

    # Per-seed causal summary
    seed_rows = []
    for seed in sorted(per_seed.keys()):
        leg_a = per_seed[seed].get("A")
        leg_b = per_seed[seed].get("B")
        if not leg_a or not leg_b:
            continue
        wa, wb = leg_a["winner"], leg_b["winner"]
        if wa == wb == model_a:
            outcome = f"{disp_a} 2-0 Sweep"
        elif wa == wb == model_b:
            outcome = f"{disp_b} 2-0 Sweep"
        else:
            outcome = "1-1 Split"

        def stat_pair(key, agent):
            vals = []
            for leg in (leg_a, leg_b):
                idx = 0 if leg["p0"] == agent else 1
                vals.append(leg[key][idx])
            return statistics.mean(vals)

        seed_rows.append({
            "seed": seed,
            "biome": leg_a["planet"],
            "outcome": outcome,
            "leg_a": f"{leg_a['winner']} ({leg_a['win_reason']}, {int(leg_a['game_s']//60)}:{int(leg_a['game_s']%60):02d})",
            "leg_b": f"{leg_b['winner']} ({leg_b['win_reason']}, {int(leg_b['game_s']//60)}:{int(leg_b['game_s']%60):02d})",
            "metal_a": round(stat_pair("peak_m", model_a), 1),
            "metal_b": round(stat_pair("peak_m", model_b), 1),
            "destr_a": int(round(stat_pair("destr", model_a))),
            "destr_b": int(round(stat_pair("destr", model_b))),
            "uplinks_a": round(stat_pair("uplinks", model_a), 1),
            "uplinks_b": round(stat_pair("uplinks", model_b), 1),
        })

    # Pick 6 vivid quotes from top 2 matches (balanced across both models)
    top_names = [m["tag"] for m in sorted(matches, key=lambda x: x.get("excitement", 0), reverse=True)[:2]]
    curated_quotes = []
    for mname in top_names:
        qs = match_excerpts.get(mname, [])
        seen_keys = set()
        for label, win_i, t_s, ag, seat, intent, note in qs:
            key = (mname, ag, label.split(" ")[0])
            if key in seen_keys:
                continue
            if len(note) < 25:
                continue
            seen_keys.add(key)
            curated_quotes.append({
                "match": mname,
                "phase": label,
                "window": win_i,
                "agent": ag,
                "display": disp[ag],
                "seat": "Cyan" if seat == 0 else "Amber",
                "intent": intent[:180],
                "note": note[:260],
            })
            if len(curated_quotes) >= 6:
                break
        if len(curated_quotes) >= 6:
            break

    # Commander autopsy summary per model
    autopsy_summary = {}
    for ag in models:
        mine = [k for k in kill_autopsies if k["loser"] == ag]
        autopsy_summary[ag] = {
            "commander_deaths": len(mine),
            "mean_dist_at_death": round(statistics.mean(k["dist_from_home"] for k in mine), 1) if mine else 0.0,
            "deaths_outside_home": sum(1 for k in mine if k["dist_from_home"] > 120.0),
            "aware_in_final_turn": sum(1 for k in mine if k["aware_in_final_turn"]),
            "cases": mine,
        }

    out = {
        "model_a": model_a,
        "model_b": model_b,
        "models": {
            model_a: summarize_model(model_a),
            model_b: summarize_model(model_b),
        },
        "commander_autopsy": autopsy_summary,
        "per_seed": seed_rows,
        "curated_quotes": curated_quotes,
    }
    return out


def render_markdown_section(deep: dict) -> str:
    ma, mb = deep["model_a"], deep["model_b"]
    a, b = deep["models"][ma], deep["models"][mb]
    da, db = a["display"], b["display"]

    lines = []
    lines.append("## 8. Deep Gameplay & LLM Behavioral Analysis")
    lines.append("")
    lines.append(
        f"Every turn's full observation state, command stream, rejection feedback, and LLM scratchpad (`note` / `intent`) "
        f"was parsed across all 40 per-seat logs ({a['total_windows']} turns for {da}, {b['total_windows']} turns for {db})."
    )
    lines.append("")

    # 8.1 Economy & Stall Dynamics
    lines.append("### 8.1 Phase-by-Phase Economy & Resource Discipline")
    lines.append("")
    lines.append(f"| Economy Metric | {da} | {db} |")
    lines.append("|---|---:|---:|")
    lines.append(f"| Metal-Starved Stall Turns (% of windows) | {a['economy']['metal_stall_pct']:.1f}% | {b['economy']['metal_stall_pct']:.1f}% |")
    lines.append(f"| Metal-Overflow / Floating Turns (>=95% cap) | {a['economy']['metal_float_pct']:.1f}% | {b['economy']['metal_float_pct']:.1f}% |")
    lines.append(f"| Energy-Stall Turns (% of windows) | {a['economy']['energy_stall_pct']:.1f}% | {b['economy']['energy_stall_pct']:.1f}% |")
    lines.append(f"| Turn-1 T2 Factory Rush Rate | {a['opening']['turn1_t2_games']}/20 games | {b['opening']['turn1_t2_games']}/20 games |")
    lines.append(f"| Build-Phase (0:00-2:00) T2 Queued | {a['opening']['build_phase_t2_games']}/20 games | {b['opening']['build_phase_t2_games']}/20 games |")
    lines.append(f"| Mean Build-Phase Fabbers Trained | {a['opening']['mean_bp_fabbers']:.2f} | {b['opening']['mean_bp_fabbers']:.2f} |")
    lines.append(f"| Mean Build-Phase Combat Units Trained | {a['opening']['mean_bp_combat']:.2f} | {b['opening']['mean_bp_combat']:.2f} |")
    lines.append("")

    # Minute-by-minute curve table
    ca = {c["t_min"]: c for c in a["economy"]["curves"]}
    cb = {c["t_min"]: c for c in b["economy"]["curves"]}
    mins = sorted(set(ca.keys()) | set(cb.keys()))
    lines.append(f"| Match Minute | {da} Metal/s | {db} Metal/s | {da} Units | {db} Units |")
    lines.append("|---:|---:|---:|---:|---:|")
    for mn in mins:
        xa = ca.get(mn)
        xb = cb.get(mn)
        if not xa or not xb:
            continue
        lines.append(f"| {mn}:00 | +{xa['metal_in']:.1f} | +{xb['metal_in']:.1f} | {xa['units']:.1f} | {xb['units']:.1f} |")
    lines.append("")

    # 8.2 Unit Composition & Combined Arms
    lines.append("### 8.2 Unit Production Mix & Combined-Arms Doctrine")
    lines.append("")
    lines.append(
        f"- **{da}:** {a['composition']['total_trained']:,} total units trained "
        f"({a['composition']['t1_pct']:.1f}% T1 / {a['composition']['t2_pct']:.1f}% T2). "
        f"Counter-play totals: {a['composition']['counter_play'].get('aa_units_trained', 0)} AA units, "
        f"{a['composition']['counter_play'].get('arty_units_trained', 0)} artillery/missile units, "
        f"{a['composition']['counter_play'].get('radar_built', 0)} radar structures."
    )
    lines.append(
        f"- **{db}:** {b['composition']['total_trained']:,} total units trained "
        f"({b['composition']['t1_pct']:.1f}% T1 / {b['composition']['t2_pct']:.1f}% T2). "
        f"Counter-play totals: {b['composition']['counter_play'].get('aa_units_trained', 0)} AA units, "
        f"{b['composition']['counter_play'].get('arty_units_trained', 0)} artillery/missile units, "
        f"{b['composition']['counter_play'].get('radar_built', 0)} radar structures."
    )
    lines.append("")
    lines.append(f"| Domain Share | {da} | {db} |")
    lines.append("|---|---:|---:|")
    for dom in ("Bot", "Vehicle", "Air", "Fabber", "Naval", "Orbital"):
        va = a["composition"]["domains"].get(dom, {"count": 0, "pct": 0.0})
        vb = b["composition"]["domains"].get(dom, {"count": 0, "pct": 0.0})
        if va["count"] or vb["count"]:
            lines.append(f"| {dom} | {va['count']} ({va['pct']:.1f}%) | {vb['count']} ({vb['pct']:.1f}%) |")
    lines.append("")
    lines.append(f"**Top 6 Units Trained ({da}):** " + ", ".join(f"`{u}` {c} ({p}%)" for u, c, p in a["composition"]["top_units"][:6]))
    lines.append("")
    lines.append(f"**Top 6 Units Trained ({db}):** " + ", ".join(f"`{u}` {c} ({p}%)" for u, c, p in b["composition"]["top_units"][:6]))
    lines.append("")

    # 8.3 Commander Survival & Kill Autopsy
    lines.append("### 8.3 Commander Positioning, Danger Response & Kill Autopsy")
    lines.append("")
    aa = deep["commander_autopsy"][ma]
    ab = deep["commander_autopsy"][mb]
    lines.append(f"| Commander Telemetry | {da} | {db} |")
    lines.append("|---|---:|---:|")
    lines.append(f"| Mean Distance from Home Spawn (world units) | {a['commander']['mean_dist_from_home']:.1f} | {b['commander']['mean_dist_from_home']:.1f} |")
    lines.append(f"| Mean Deepest Forward Push (lon; home=52, center=0) | {a['commander']['mean_deepest_lon']:.1f} | {b['commander']['mean_deepest_lon']:.1f} |")
    lines.append(f"| Turns Outside Base Perimeter (lon < 35) | {a['commander']['pct_turns_past_perimeter']:.1f}% | {b['commander']['pct_turns_past_perimeter']:.1f}% |")
    lines.append(f"| Turns Near Midfield (lon < 10) | {a['commander']['pct_turns_near_midfield']:.1f}% | {b['commander']['pct_turns_near_midfield']:.1f}% |")
    lines.append(f"| Danger Response (<85% HP retreat/repair rate) | {a['commander']['danger_react_lt85_pct']:.1f}% ({a['commander']['danger_turns_lt85']} turns) | {b['commander']['danger_react_lt85_pct']:.1f}% ({b['commander']['danger_turns_lt85']} turns) |")
    lines.append(f"| Critical Response (<50% HP retreat/repair rate) | {a['commander']['danger_react_lt50_pct']:.1f}% ({a['commander']['danger_turns_lt50']} turns) | {b['commander']['danger_react_lt50_pct']:.1f}% ({b['commander']['danger_turns_lt50']} turns) |")
    lines.append(f"| Commander Deaths (total / outside home >120u) | {aa['commander_deaths']} ({aa['deaths_outside_home']} exposed) | {ab['commander_deaths']} ({ab['deaths_outside_home']} exposed) |")
    lines.append(f"| Final-Turn Note Mentioned Commander Danger | {aa['aware_in_final_turn']}/{aa['commander_deaths']} deaths | {ab['aware_in_final_turn']}/{ab['commander_deaths']} deaths |")
    lines.append("")

    # 8.4 LLM Cognition, Scratchpad & Rejection Forensics
    lines.append("### 8.4 LLM Cognitive Profile, Scratchpad & Rejection Forensics")
    lines.append("")
    lines.append(f"| LLM Behavior Metric | {da} | {db} |")
    lines.append("|---|---:|---:|")
    lines.append(f"| Mean Scratchpad `note` Length | {a['cognition']['mean_note_chars']:.0f} chars | {b['cognition']['mean_note_chars']:.0f} chars |")
    lines.append(f"| Scratchpad `note` Revision Rate (changes turn-to-turn) | {a['cognition']['note_revision_pct']:.1f}% | {b['cognition']['note_revision_pct']:.1f}% |")
    lines.append(f"| Mean Commands / Turn | {a['cognition']['mean_cmds_per_turn']:.2f} | {b['cognition']['mean_cmds_per_turn']:.2f} |")
    lines.append(f"| Mean `resume` Assists / Turn | {a['cognition']['mean_resumes_per_turn']:.2f} | {b['cognition']['mean_resumes_per_turn']:.2f} |")
    lines.append(f"| Total Rejected Commands (across 20 games) | {a['cognition']['total_rejections']} | {b['cognition']['total_rejections']} |")
    lines.append("")

    lines.append(f"| Strategic Focus (% of turns mentioning topic) | {da} | {db} |")
    lines.append("|---|---:|---:|")
    for k in TOPICS:
        lines.append(f"| {k} | {a['cognition']['topics_pct'][k]:.1f}% | {b['cognition']['topics_pct'][k]:.1f}% |")
    lines.append("")

    lines.append("**Rejection Failure Taxonomy (All 20 Games):**")
    for ag, dname in ((ma, da), (mb, db)):
        rb = deep["models"][ag]["cognition"]["rejection_breakdown"]
        if rb:
            summary = ", ".join(f"{cat}: {cnt}" for cat, cnt in rb[:5])
        else:
            summary = "0 rejections"
        lines.append(f"- **{dname}:** {summary}")
    lines.append("")

    # 8.5 Verbatim LLM Turning-Point Excerpts
    if deep["curated_quotes"]:
        lines.append("### 8.5 Verbatim LLM Scratchpad Excerpts from Top Matches")
        lines.append("")
        for q in deep["curated_quotes"]:
            lines.append(f"- **`{q['match']}` | {q['phase']} | {q['display']} ({q['seat']}):**")
            lines.append(f"  - *Intent:* \"{q['intent']}\"")
            lines.append(f"  - *Note:* \"{q['note']}\"")
        lines.append("")

    # 8.6 Per-Seed Causal Breakdown
    lines.append("### 8.6 Per-Seed Mirrored Breakdown (Sweeps vs Splits)")
    lines.append("")
    lines.append(f"| Seed | Biome | Paired Outcome | Leg A | Leg B | Mean Peak Metal ({da} / {db}) | Mean Destroyed ({da} / {db}) | Mean Uplinks ({da} / {db}) |")
    lines.append("|---:|---|---|---|---|---:|---:|---:|")
    for r in deep["per_seed"]:
        lines.append(
            f"| {r['seed']} | {r['biome']} | **{r['outcome']}** | {r['leg_a']} | {r['leg_b']} | "
            f"{r['metal_a']:.0f} / {r['metal_b']:.0f} | {r['destr_a']:,} / {r['destr_b']:,} | "
            f"{r['uplinks_a']:.1f} / {r['uplinks_b']:.1f} |"
        )
    lines.append("")
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser(description="Deep gameplay & LLM activity analysis for a 20-game Bench v2 series.")
    ap.add_argument("bench_dir", type=Path, help="Benchmark directory (containing analysis.json and consoles/)")
    ap.add_argument("--model-a", required=True)
    ap.add_argument("--disp-a", required=True)
    ap.add_argument("--model-b", required=True)
    ap.add_argument("--disp-b", required=True)
    ap.add_argument("--append-md", type=Path, default=None, help="Optional RESULTS_*.md to update with Section 8")
    args = ap.parse_args()

    deep = analyze_series(args.bench_dir, args.model_a, args.disp_a, args.model_b, args.disp_b)
    out_json = args.bench_dir / "deep_analysis.json"
    out_json.write_text(json.dumps(deep, indent=2) + "\n")

    md = render_markdown_section(deep)
    out_md = args.bench_dir / "DEEP_ANALYSIS.md"
    out_md.write_text(md + "\n")

    if args.append_md and args.append_md.exists():
        orig = args.append_md.read_text()
        marker = "## 8. Deep Gameplay & LLM Behavioral Analysis"
        if marker in orig:
            orig = orig[:orig.index(marker)].rstrip()
        else:
            orig = orig.rstrip()
        args.append_md.write_text(orig + "\n\n" + md + "\n")
        print(f"Updated {args.append_md}")

    print(f"Wrote {out_json} and {out_md}")


if __name__ == "__main__":
    main()
