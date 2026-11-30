#!/usr/bin/env python3
"""Build interactive GitHub Pages dashboards with custom retina SVG charts,
curated gameplay galleries, deep gameplay & LLM behavioral analysis, and direct replay links
for Vector Protocol Reported Results."""
import html
import json
import statistics
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
REPO_URL = "https://github.com/BobClawblaw/vector-protocol-open"


def svg_elo_forest(model_a, disp_a, elo_a, ci_a, model_b, disp_b, elo_b, ci_b, col_a, col_b):
    lo_x = min(ci_a[0], ci_b[0], 1300) - 40
    hi_x = max(ci_a[1], ci_b[1], 1700) + 40
    w, h = 560, 190
    pad_l, pad_r = 165, 36

    def sx(val):
        return pad_l + (val - lo_x) / max(hi_x - lo_x, 1.0) * (w - pad_l - pad_r)

    ticks = list(range(int(lo_x // 50 * 50) + 50, int(hi_x), 50))
    grid = []
    for tk in ticks:
        x = sx(tk)
        is_mid = tk == 1500
        stroke = "rgba(255,255,255,0.32)" if is_mid else "rgba(255,255,255,0.08)"
        dash = "" if is_mid else 'stroke-dasharray="3,4"'
        grid.append(f'<line x1="{x:.1f}" y1="22" x2="{x:.1f}" y2="146" stroke="{stroke}" {dash}/>')
        grid.append(f'<text x="{x:.1f}" y="166" fill="#8fa6c2" font-size="11" text-anchor="middle">{tk}</text>')

    rows = [
        (disp_a, elo_a, ci_a, col_a, 58),
        (disp_b, elo_b, ci_b, col_b, 114),
    ]
    bars = []
    for name, rating, ci, col, y in rows:
        x0, xm, x1 = sx(ci[0]), sx(rating), sx(ci[1])
        bars.append(f'<text x="{pad_l - 12}" y="{y + 4}" fill="#e6eef8" font-size="12" font-weight="600" text-anchor="end">{html.escape(name)}</text>')
        bars.append(f'<line x1="{x0:.1f}" y1="{y}" x2="{x1:.1f}" y2="{y}" stroke="{col}" stroke-width="5" stroke-linecap="round" opacity="0.45"/>')
        bars.append(f'<line x1="{x0:.1f}" y1="{y-7}" x2="{x0:.1f}" y2="{y+7}" stroke="{col}" stroke-width="2"/>')
        bars.append(f'<line x1="{x1:.1f}" y1="{y-7}" x2="{x1:.1f}" y2="{y+7}" stroke="{col}" stroke-width="2"/>')
        bars.append(f'<circle cx="{xm:.1f}" cy="{y}" r="7.5" fill="{col}" stroke="#070b12" stroke-width="2"/>')
        bars.append(f'<text x="{xm:.1f}" y="{y - 14}" fill="{col}" font-size="12" font-weight="700" text-anchor="middle">{rating:.1f} ({ci[0]:.0f}..{ci[1]:.0f})</text>')

    return (
        f'<svg viewBox="0 0 {w} {h}" class="chart-svg" role="img" aria-label="Bradley-Terry Elo 95% CI Forest Plot">'
        f'{"".join(grid)}{"".join(bars)}'
        f'<text x="{(pad_l + w - pad_r)/2:.1f}" y="184" fill="#6f87a6" font-size="10.5" text-anchor="middle">Bradley-Terry Elo (5,000-Iteration Bootstrap 95% CI, Baseline = 1500)</text>'
        f'</svg>'
    )


def svg_efficiency_scatter(matches, model_a, disp_a, model_b, disp_b, col_a, col_b):
    pts_a, pts_b = [], []
    for m in matches:
        for seat, name in ((0, m["p0"]), (1, m["p1"])):
            pt = (m["built"][seat], m["destr"][seat], m["winner"] == name, m["seed"])
            if name == model_a:
                pts_a.append(pt)
            elif name == model_b:
                pts_b.append(pt)
    max_x = max([p[0] for p in pts_a + pts_b] + [200]) * 1.08
    max_y = max([p[1] for p in pts_a + pts_b] + [40000]) * 1.08
    w, h = 560, 290
    pl, pr, pt_m, pb = 68, 24, 24, 44

    def sx(v):
        return pl + (v / max_x) * (w - pl - pr)

    def sy(v):
        return h - pb - (v / max_y) * (h - pt_m - pb)

    elems = []
    for i in range(1, 5):
        yv = max_y * i / 4.0
        y = sy(yv)
        elems.append(f'<line x1="{pl}" y1="{y:.1f}" x2="{w-pr}" y2="{y:.1f}" stroke="rgba(255,255,255,0.07)"/>')
        elems.append(f'<text x="{pl-8}" y="{y+4:.1f}" fill="#8fa6c2" font-size="10.5" text-anchor="end">{yv/1000:.0f}k</text>')
    for i in range(0, 5):
        xv = max_x * i / 4.0
        x = sx(xv)
        elems.append(f'<line x1="{x:.1f}" y1="{pt_m}" x2="{x:.1f}" y2="{h-pb}" stroke="rgba(255,255,255,0.07)"/>')
        elems.append(f'<text x="{x:.1f}" y="{h-pb+16}" fill="#8fa6c2" font-size="10.5" text-anchor="middle">{xv:.0f}</text>')

    elems.append(f'<line x1="{pl}" y1="{h-pb}" x2="{w-pr}" y2="{h-pb}" stroke="rgba(255,255,255,0.22)"/>')
    elems.append(f'<line x1="{pl}" y1="{pt_m}" x2="{pl}" y2="{h-pb}" stroke="rgba(255,255,255,0.22)"/>')

    for pts, col, label in ((pts_a, col_a, disp_a), (pts_b, col_b, disp_b)):
        for bx, dy, won, seed in pts:
            r = 5.6 if won else 3.8
            op = "0.92" if won else "0.42"
            stroke = "#ffffff" if won else col
            elems.append(f'<circle cx="{sx(bx):.1f}" cy="{sy(dy):.1f}" r="{r}" fill="{col}" fill-opacity="{op}" stroke="{stroke}" stroke-width="1.2"><title>{html.escape(label)} Seed {seed}: built {bx}, destroyed {dy:,} ({"WIN" if won else "LOSS"})</title></circle>')
        if pts:
            mx = statistics.mean(p[0] for p in pts)
            my = statistics.mean(p[1] for p in pts)
            cx, cy = sx(mx), sy(my)
            elems.append(f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="11" fill="none" stroke="{col}" stroke-width="2" stroke-dasharray="3,2"/>')
            elems.append(f'<line x1="{cx-14:.1f}" y1="{cy:.1f}" x2="{cx+14:.1f}" y2="{cy:.1f}" stroke="{col}" stroke-width="1.5"/>')
            elems.append(f'<line x1="{cx:.1f}" y1="{cy-14:.1f}" x2="{cx:.1f}" y2="{cy+14:.1f}" stroke="{col}" stroke-width="1.5"/>')

    elems.append(f'<circle cx="{pl+12}" cy="12" r="5" fill="{col_a}"/><text x="{pl+22}" y="16" fill="#e6eef8" font-size="11">{html.escape(disp_a)} (large ring = mean, solid = win)</text>')
    elems.append(f'<circle cx="{pl+300}" cy="12" r="5" fill="{col_b}"/><text x="{pl+310}" y="16" fill="#e6eef8" font-size="11">{html.escape(disp_b)}</text>')
    elems.append(f'<text x="{(pl+w-pr)/2:.1f}" y="{h-6}" fill="#6f87a6" font-size="10.5" text-anchor="middle">Units Built per Game</text>')
    elems.append(f'<text x="16" y="{(pt_m+h-pb)/2:.1f}" fill="#6f87a6" font-size="10.5" text-anchor="middle" transform="rotate(-90 16 {(pt_m+h-pb)/2:.1f})">Metal Value Destroyed</text>')

    return f'<svg viewBox="0 0 {w} {h}" class="chart-svg" role="img" aria-label="Combat Trade Efficiency Scatter Plot">{"".join(elems)}</svg>'


def svg_doctrine_butterfly(matches, model_a, disp_a, model_b, disp_b, col_a, col_b):
    doc = {model_a: Counter(), model_b: Counter()}
    for m in matches:
        for seat, name in ((0, m["p0"]), (1, m["p1"])):
            if name in doc:
                for k, v in m["cmds"][seat].items():
                    doc[name][k] += v
    keys = ["move", "move_group", "reclaim", "train", "resume", "build", "repair", "set_stance", "guard", "attack"]
    w, h = 560, 295
    mid = w / 2.0
    half_bar = 185.0
    elems = [
        f'<text x="{mid-52:.1f}" y="18" fill="{col_a}" font-size="12" font-weight="700" text-anchor="end">{html.escape(disp_a)}</text>',
        f'<text x="{mid+52:.1f}" y="18" fill="{col_b}" font-size="12" font-weight="700" text-anchor="start">{html.escape(disp_b)}</text>',
        f'<line x1="{mid:.1f}" y1="26" x2="{mid:.1f}" y2="{h-12}" stroke="rgba(255,255,255,0.14)"/>',
    ]
    row_h = 25.5
    for idx, k in enumerate(keys):
        y = 32 + idx * row_h
        va, vb = doc[model_a][k], doc[model_b][k]
        mx = max(va, vb, 1)
        wa = (va / mx) * half_bar
        wb = (vb / mx) * half_bar
        elems.append(f'<rect x="{mid - 44 - wa:.1f}" y="{y}" width="{wa:.1f}" height="16" rx="4" fill="{col_a}" fill-opacity="0.72"/>')
        elems.append(f'<rect x="{mid + 44:.1f}" y="{y}" width="{wb:.1f}" height="16" rx="4" fill="{col_b}" fill-opacity="0.72"/>')
        elems.append(f'<text x="{mid:.1f}" y="{y+12}" fill="#c7ddf5" font-size="10.5" font-weight="600" text-anchor="middle">{k}</text>')
        elems.append(f'<text x="{mid - 48 - wa:.1f}" y="{y+12}" fill="#e6eef8" font-size="10" text-anchor="end">{va}</text>')
        elems.append(f'<text x="{mid + 48 + wb:.1f}" y="{y+12}" fill="#e6eef8" font-size="10" text-anchor="start">{vb}</text>')
    return f'<svg viewBox="0 0 {w} {h}" class="chart-svg" role="img" aria-label="Emergent RTS Doctrine Comparison">{"".join(elems)}</svg>'


def svg_paired_timeline(matches, model_a, disp_a, model_b, disp_b, col_a, col_b):
    by_seed = defaultdict(list)
    for m in matches:
        by_seed[m["seed"]].append(m)
    seeds = sorted(by_seed.keys())
    w, h = 560, 290
    pl, pr = 64, 24
    max_s = max([m["game_s"] for m in matches] + [720]) * 1.05
    bar_max = (w - pl - pr) / 2.0 - 18
    mid = pl + (w - pl - pr) / 2.0
    elems = [
        f'<text x="{mid - 20:.1f}" y="18" fill="#8fa6c2" font-size="11" text-anchor="end">Leg A (Cyan = {html.escape(matches[0]["p0"])})</text>',
        f'<text x="{mid + 20:.1f}" y="18" fill="#8fa6c2" font-size="11" text-anchor="start">Leg B (Swapped Seats)</text>',
        f'<line x1="{mid:.1f}" y1="26" x2="{mid:.1f}" y2="{h-24}" stroke="rgba(255,255,255,0.18)"/>',
    ]
    row_h = 23.5
    for idx, s in enumerate(seeds):
        y = 32 + idx * row_h
        legs = sorted(by_seed[s], key=lambda x: x["tag"])
        elems.append(f'<text x="{pl - 8}" y="{y + 12}" fill="#e6eef8" font-size="11" font-weight="600" text-anchor="end">Seed {s}</text>')
        if len(legs) >= 1:
            m0 = legs[0]
            bw = (m0["game_s"] / max_s) * bar_max
            c0 = col_a if m0["winner"] == model_a else col_b
            dur0 = f"{int(m0['game_s']//60):02d}:{int(m0['game_s']%60):02d}"
            elems.append(f'<rect x="{mid - 10 - bw:.1f}" y="{y}" width="{bw:.1f}" height="15" rx="4" fill="{c0}" fill-opacity="0.82"/>')
            elems.append(f'<text x="{mid - 14 - bw:.1f}" y="{y+11}" fill="#c7ddf5" font-size="9.5" text-anchor="end">{dur0}</text>')
        if len(legs) >= 2:
            m1 = legs[1]
            bw = (m1["game_s"] / max_s) * bar_max
            c1 = col_a if m1["winner"] == model_a else col_b
            dur1 = f"{int(m1['game_s']//60):02d}:{int(m1['game_s']%60):02d}"
            elems.append(f'<rect x="{mid + 10:.1f}" y="{y}" width="{bw:.1f}" height="15" rx="4" fill="{c1}" fill-opacity="0.82"/>')
            elems.append(f'<text x="{mid + 14 + bw:.1f}" y="{y+11}" fill="#c7ddf5" font-size="9.5" text-anchor="start">{dur1}</text>')
    elems.append(f'<rect x="{pl}" y="{h-16}" width="12" height="10" rx="2" fill="{col_a}"/><text x="{pl+17}" y="{h-7}" fill="#e6eef8" font-size="10.5">{html.escape(disp_a)} Win</text>')
    elems.append(f'<rect x="{pl+180}" y="{h-16}" width="12" height="10" rx="2" fill="{col_b}"/><text x="{pl+197}" y="{h-7}" fill="#e6eef8" font-size="10.5">{html.escape(disp_b)} Win</text>')
    return f'<svg viewBox="0 0 {w} {h}" class="chart-svg" role="img" aria-label="Paired-Seed Win and Duration Matrix">{"".join(elems)}</svg>'


def svg_phase_curves(deep, model_a, disp_a, model_b, disp_b, col_a, col_b, metric_key, y_label, suffix):
    ca = {c["t_min"]: c[metric_key] for c in deep["models"][model_a]["economy"]["curves"]}
    cb = {c["t_min"]: c[metric_key] for c in deep["models"][model_b]["economy"]["curves"]}
    mins = sorted(set(ca.keys()) & set(cb.keys()))
    if not mins:
        return ""
    max_y = max(max(ca[m] for m in mins), max(cb[m] for m in mins), 10.0) * 1.12
    max_x = max(mins[-1], 1)
    w, h = 560, 260
    pl, pr, pt_m, pb = 58, 22, 26, 40

    def sx(t):
        return pl + (t / max_x) * (w - pl - pr)

    def sy(v):
        return h - pb - (v / max_y) * (h - pt_m - pb)

    elems = []
    # Shade Build Phase (0 to 2 min)
    x_bp = sx(min(2, max_x))
    elems.append(f'<rect x="{pl}" y="{pt_m}" width="{x_bp - pl:.1f}" height="{h - pt_m - pb}" fill="rgba(56,229,154,0.06)"/>')
    elems.append(f'<line x1="{x_bp:.1f}" y1="{pt_m}" x2="{x_bp:.1f}" y2="{h-pb}" stroke="rgba(56,229,154,0.35)" stroke-dasharray="4,3"/>')
    elems.append(f'<text x="{(pl+x_bp)/2:.1f}" y="{pt_m+12}" fill="#38e59a" font-size="9.5" text-anchor="middle">Build Phase</text>')

    for i in range(1, 5):
        yv = max_y * i / 4.0
        y = sy(yv)
        elems.append(f'<line x1="{pl}" y1="{y:.1f}" x2="{w-pr}" y2="{y:.1f}" stroke="rgba(255,255,255,0.07)"/>')
        elems.append(f'<text x="{pl-8}" y="{y+4:.1f}" fill="#8fa6c2" font-size="10" text-anchor="end">{yv:.0f}{suffix}</text>')
    for m in mins:
        x = sx(m)
        elems.append(f'<line x1="{x:.1f}" y1="{pt_m}" x2="{x:.1f}" y2="{h-pb}" stroke="rgba(255,255,255,0.05)"/>')
        elems.append(f'<text x="{x:.1f}" y="{h-pb+15}" fill="#8fa6c2" font-size="10" text-anchor="middle">{m}m</text>')

    elems.append(f'<line x1="{pl}" y1="{h-pb}" x2="{w-pr}" y2="{h-pb}" stroke="rgba(255,255,255,0.22)"/>')
    elems.append(f'<line x1="{pl}" y1="{pt_m}" x2="{pl}" y2="{h-pb}" stroke="rgba(255,255,255,0.22)"/>')

    for curve, col, label in ((ca, col_a, disp_a), (cb, col_b, disp_b)):
        pts = " ".join(f"{sx(m):.1f},{sy(curve[m]):.1f}" for m in mins)
        elems.append(f'<polyline fill="none" stroke="{col}" stroke-width="2.6" stroke-linejoin="round" points="{pts}"/>')
        for m in mins:
            elems.append(f'<circle cx="{sx(m):.1f}" cy="{sy(curve[m]):.1f}" r="3.4" fill="{col}" stroke="#070b12" stroke-width="1.2"><title>{html.escape(label)} at {m}:00: {curve[m]:.1f}{suffix}</title></circle>')

    elems.append(f'<rect x="{pl+4}" y="7" width="12" height="4" rx="2" fill="{col_a}"/><text x="{pl+21}" y="13" fill="#e6eef8" font-size="11">{html.escape(disp_a)}</text>')
    elems.append(f'<rect x="{pl+230}" y="7" width="12" height="4" rx="2" fill="{col_b}"/><text x="{pl+247}" y="13" fill="#e6eef8" font-size="11">{html.escape(disp_b)}</text>')
    elems.append(f'<text x="{(pl+w-pr)/2:.1f}" y="{h-6}" fill="#6f87a6" font-size="10" text-anchor="middle">Match Clock (Minutes)</text>')
    elems.append(f'<text x="15" y="{(pt_m+h-pb)/2:.1f}" fill="#6f87a6" font-size="10" text-anchor="middle" transform="rotate(-90 15 {(pt_m+h-pb)/2:.1f})">{html.escape(y_label)}</text>')
    return f'<svg viewBox="0 0 {w} {h}" class="chart-svg" role="img" aria-label="{html.escape(y_label)} Curve">{"".join(elems)}</svg>'


def svg_topic_cognition(deep, model_a, disp_a, model_b, disp_b, col_a, col_b):
    ta = deep["models"][model_a]["cognition"]["topics_pct"]
    tb = deep["models"][model_b]["cognition"]["topics_pct"]
    keys = list(ta.keys())
    w, h = 560, 268
    pl, pr = 128, 34
    bar_max = w - pl - pr
    elems = [
        f'<rect x="{pl}" y="8" width="11" height="8" rx="2" fill="{col_a}"/><text x="{pl+16}" y="16" fill="#e6eef8" font-size="11">{html.escape(disp_a)}</text>',
        f'<rect x="{pl+210}" y="8" width="11" height="8" rx="2" fill="{col_b}"/><text x="{pl+226}" y="16" fill="#e6eef8" font-size="11">{html.escape(disp_b)}</text>',
    ]
    row_h = 26.5
    for idx, k in enumerate(keys):
        y = 28 + idx * row_h
        va, vb = ta[k], tb[k]
        wa = (va / 100.0) * bar_max
        wb = (vb / 100.0) * bar_max
        elems.append(f'<text x="{pl-10}" y="{y+13}" fill="#c7ddf5" font-size="10.5" font-weight="600" text-anchor="end">{html.escape(k)}</text>')
        elems.append(f'<rect x="{pl}" y="{y}" width="{wa:.1f}" height="8.5" rx="3" fill="{col_a}" fill-opacity="0.82"/>')
        elems.append(f'<text x="{pl+wa+5:.1f}" y="{y+8}" fill="{col_a}" font-size="9.5">{va:.0f}%</text>')
        elems.append(f'<rect x="{pl}" y="{y+10.5}" width="{wb:.1f}" height="8.5" rx="3" fill="{col_b}" fill-opacity="0.82"/>')
        elems.append(f'<text x="{pl+wb+5:.1f}" y="{y+18.5}" fill="{col_b}" font-size="9.5">{vb:.0f}%</text>')
    return f'<svg viewBox="0 0 {w} {h}" class="chart-svg" role="img" aria-label="LLM Strategic Focus Across Turns">{"".join(elems)}</svg>'


def svg_domain_mix(deep, model_a, disp_a, model_b, disp_b, col_a, col_b):
    domains = [("Bot", "#2ae0ff"), ("Vehicle", "#ffaa2b"), ("Air", "#a78bfa"), ("Fabber", "#38e59a"), ("Naval", "#38bdf8"), ("Orbital", "#fb7185")]
    w, h = 560, 175
    pl, pr = 148, 22
    bw = w - pl - pr
    elems = []
    # Legend
    lx = pl
    for dname, dcol in domains[:4]:
        elems.append(f'<rect x="{lx}" y="10" width="10" height="10" rx="2" fill="{dcol}"/><text x="{lx+14}" y="19" fill="#c7ddf5" font-size="10.5">{dname}</text>')
        lx += 92
    for row_i, (ag, dname) in enumerate(((model_a, disp_a), (model_b, disp_b))):
        y = 42 + row_i * 58
        comp = deep["models"][ag]["composition"]
        elems.append(f'<text x="{pl-10}" y="{y+17}" fill="#e6eef8" font-size="11.5" font-weight="700" text-anchor="end">{html.escape(dname)}</text>')
        elems.append(f'<text x="{pl-10}" y="{y+32}" fill="#8fa6c2" font-size="9.5" text-anchor="end">{comp["total_trained"]:,} units ({comp["t2_pct"]:.0f}% T2)</text>')
        cx = pl
        for dom, dcol in domains:
            info = comp["domains"].get(dom)
            if not info or info["pct"] <= 0.1:
                continue
            seg = (info["pct"] / 100.0) * bw
            elems.append(f'<rect x="{cx:.1f}" y="{y}" width="{max(seg-1.5, 1.0):.1f}" height="28" rx="4" fill="{dcol}" fill-opacity="0.82"><title>{html.escape(dname)} {dom}: {info["count"]} ({info["pct"]:.1f}%)</title></rect>')
            if seg >= 38:
                elems.append(f'<text x="{cx + seg/2:.1f}" y="{y+18}" fill="#04101a" font-size="10.5" font-weight="700" text-anchor="middle">{info["pct"]:.0f}%</text>')
            cx += seg
    elems.append(f'<text x="{(pl+w-pr)/2:.1f}" y="{h-8}" fill="#6f87a6" font-size="10" text-anchor="middle">Share of All Trained Units Across 20 Games (Bot / Vehicle / Air / Fabber)</text>')
    return f'<svg viewBox="0 0 {w} {h}" class="chart-svg" role="img" aria-label="Army Domain Mix Comparison">{"".join(elems)}</svg>'


def build_deep_section_html(deep: dict, model_a: str, disp_a: str, model_b: str, disp_b: str, col_a: str, col_b: str) -> str:
    if not deep:
        return ""
    a = deep["models"][model_a]
    b = deep["models"][model_b]
    aa = deep["commander_autopsy"][model_a]
    ab = deep["commander_autopsy"][model_b]

    svg_metal = svg_phase_curves(deep, model_a, disp_a, model_b, disp_b, col_a, col_b, "metal_in", "Mean Metal Income (+M/s)", "")
    svg_units = svg_phase_curves(deep, model_a, disp_a, model_b, disp_b, col_a, col_b, "units", "Mean Live Units", "")
    svg_dom = svg_domain_mix(deep, model_a, disp_a, model_b, disp_b, col_a, col_b)
    svg_top = svg_topic_cognition(deep, model_a, disp_a, model_b, disp_b, col_a, col_b)

    # Top units pills
    def top_unit_pills(comp, col):
        pills = []
        for u, c, p in comp["top_units"][:6]:
            short = u.split("/")[-1]
            pills.append(f"<span class='unit-pill' style='border-color:{col}55'><code>{html.escape(short)}</code> <strong>{c}</strong> ({p:.1f}%)</span>")
        return " ".join(pills)

    # Rejection list
    def rej_list(cog):
        rb = cog["rejection_breakdown"]
        if not rb:
            return "<li class='stat-note'>0 rejected commands across all 20 games</li>"
        return "".join(f"<li><strong>{cnt}x</strong> {html.escape(cat)}</li>" for cat, cnt in rb[:5])

    # Quotes
    quote_cards = []
    for q in deep.get("curated_quotes", [])[:6]:
        scol = col_a if q["agent"] == model_a else col_b
        quote_cards.append(
            f"<div class='quote-card'>"
            f"<div class='q-head'><span class='q-badge' style='color:{scol};border-color:{scol}66'>{html.escape(q['display'])} ({html.escape(q['seat'])})</span>"
            f"<span class='q-meta'>{html.escape(q['match'])} &middot; {html.escape(q['phase'])}</span></div>"
            f"<div class='q-intent'><strong>Intent:</strong> {html.escape(q['intent'])}</div>"
            f"<div class='q-note'><strong>Scratchpad Note:</strong> &ldquo;{html.escape(q['note'])}&rdquo;</div>"
            f"</div>"
        )

    # Per-seed rows
    seed_rows_html = []
    for r in deep.get("per_seed", []):
        ocol = col_a if disp_a in r["outcome"] else (col_b if disp_b in r["outcome"] else "#8fa6c2")
        seed_rows_html.append(
            f"<tr><td>{r['seed']}</td><td>{html.escape(r['biome'])}</td>"
            f"<td style='color:{ocol}'><strong>{html.escape(r['outcome'])}</strong></td>"
            f"<td>{html.escape(r['leg_a'])}</td><td>{html.escape(r['leg_b'])}</td>"
            f"<td>{r['metal_a']:.0f} / {r['metal_b']:.0f}</td>"
            f"<td>{r['destr_a']:,} / {r['destr_b']:,}</td>"
            f"<td>{r['uplinks_a']:.1f} / {r['uplinks_b']:.1f}</td></tr>"
        )

    return f"""
    <h2>Deep Gameplay &amp; LLM Behavioral Analysis <small>Mined from all 40 turn-by-turn console logs ({a['total_windows']:,} turns/model)</small></h2>
    <div class="grid-2">
      <div class="chart-card">
        <h3>Phase-by-Phase Economy Curve: Mean Metal Income (+M/s)</h3>
        {svg_metal}
      </div>
      <div class="chart-card">
        <h3>Phase-by-Phase Force Scaling: Mean Live Units Over Match Clock</h3>
        {svg_units}
      </div>
      <div class="chart-card">
        <h3>Army Production Domain &amp; Tech-Tier Composition</h3>
        {svg_dom}
        <div class="unit-block">
          <div class="unit-lbl" style="color:{col_a}">{html.escape(disp_a)} Top Trained Units:</div>
          <div class="pill-wrap">{top_unit_pills(a['composition'], col_a)}</div>
          <div class="unit-lbl" style="color:{col_b};margin-top:8px">{html.escape(disp_b)} Top Trained Units:</div>
          <div class="pill-wrap">{top_unit_pills(b['composition'], col_b)}</div>
        </div>
      </div>
      <div class="chart-card">
        <h3>LLM Strategic Cognition: Topic Frequency in Scratchpad Notes (% of Turns)</h3>
        {svg_top}
      </div>
    </div>

    <div class="grid-2">
      <div class="tbl-wrap">
        <table>
          <thead><tr><th>Economy &amp; Commander Survival Autopsy</th><th style="color:{col_a}">{html.escape(disp_a)}</th><th style="color:{col_b}">{html.escape(disp_b)}</th></tr></thead>
          <tbody>
            <tr><td>Metal-Starved Stall Turns</td><td>{a['economy']['metal_stall_pct']:.1f}%</td><td>{b['economy']['metal_stall_pct']:.1f}%</td></tr>
            <tr><td>Metal-Overflow / Floating Turns (&gt;=95% cap)</td><td>{a['economy']['metal_float_pct']:.1f}%</td><td>{b['economy']['metal_float_pct']:.1f}%</td></tr>
            <tr><td>Turn-1 T2 Factory Rush Rate</td><td>{a['opening']['turn1_t2_games']}/20 games</td><td>{b['opening']['turn1_t2_games']}/20 games</td></tr>
            <tr><td>Build-Phase Fabbers / Combat Trained</td><td>{a['opening']['mean_bp_fabbers']:.1f} / {a['opening']['mean_bp_combat']:.1f}</td><td>{b['opening']['mean_bp_fabbers']:.1f} / {b['opening']['mean_bp_combat']:.1f}</td></tr>
            <tr><td>Counter-Play (AA / Arty-Missile / Radar)</td><td>{a['composition']['counter_play'].get('aa_units_trained',0)} / {a['composition']['counter_play'].get('arty_units_trained',0)} / {a['composition']['counter_play'].get('radar_built',0)}</td><td>{b['composition']['counter_play'].get('aa_units_trained',0)} / {b['composition']['counter_play'].get('arty_units_trained',0)} / {b['composition']['counter_play'].get('radar_built',0)}</td></tr>
            <tr><td>Commander Mean Dist / Deepest Lon (Home=52)</td><td>{a['commander']['mean_dist_from_home']:.0f}u / {a['commander']['mean_deepest_lon']:.1f}</td><td>{b['commander']['mean_dist_from_home']:.0f}u / {b['commander']['mean_deepest_lon']:.1f}</td></tr>
            <tr><td>Commander Danger Reaction (&lt;85% / &lt;50% HP)</td><td>{a['commander']['danger_react_lt85_pct']:.1f}% / {a['commander']['danger_react_lt50_pct']:.1f}%</td><td>{b['commander']['danger_react_lt85_pct']:.1f}% / {b['commander']['danger_react_lt50_pct']:.1f}%</td></tr>
            <tr><td>Commander Deaths (Exposed &gt;120u / Note Aware)</td><td>{aa['commander_deaths']} ({aa['deaths_outside_home']} exp, {aa['aware_in_final_turn']} aware)</td><td>{ab['commander_deaths']} ({ab['deaths_outside_home']} exp, {ab['aware_in_final_turn']} aware)</td></tr>
          </tbody>
        </table>
      </div>
      <div class="stat-card">
        <div class="stat-label">LLM Tool-Use Hygiene &amp; Rejection Forensics (All 20 Games)</div>
        <p class="stat-note" style="margin:8px 0 10px">
          Scratchpad revision rate: <strong style="color:{col_a}">{a['cognition']['note_revision_pct']:.1f}%</strong> ({a['cognition']['mean_note_chars']:.0f} chars, {a['cognition']['mean_cmds_per_turn']:.1f} cmds/turn) vs
          <strong style="color:{col_b}">{b['cognition']['note_revision_pct']:.1f}%</strong> ({b['cognition']['mean_note_chars']:.0f} chars, {b['cognition']['mean_cmds_per_turn']:.1f} cmds/turn).
        </p>
        <div class="rej-cols">
          <div>
            <div class="unit-lbl" style="color:{col_a}">{html.escape(disp_a)} ({a['cognition']['total_rejections']} rejections)</div>
            <ul class="rej-ul">{rej_list(a['cognition'])}</ul>
          </div>
          <div>
            <div class="unit-lbl" style="color:{col_b}">{html.escape(disp_b)} ({b['cognition']['total_rejections']} rejections)</div>
            <ul class="rej-ul">{rej_list(b['cognition'])}</ul>
          </div>
        </div>
      </div>
    </div>

    <h3>Verbatim LLM Scratchpad Excerpts from Live Turning Points</h3>
    <div class="grid-2">{''.join(quote_cards)}</div>

    <h3>Per-Seed Mirrored Breakdown (Sweeps vs Splits Across Seeds 201 to 210)</h3>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Seed</th><th>Biome</th><th>Paired Outcome</th><th>Leg A</th><th>Leg B</th><th>Mean Peak Metal</th><th>Mean Destroyed</th><th>Mean Uplinks</th></tr></thead>
        <tbody>{''.join(seed_rows_html)}</tbody>
      </table>
    </div>
    """


def render_series_page(
    analysis_path: Path,
    deep_path: Path | None,
    out_html: Path,
    series_title: str,
    series_sub: str,
    active_nav: str,
    model_a: str,
    model_b: str,
    col_a: str,
    col_b: str,
    results_md_rel: str,
    replays_rel: str,
    gallery: list[tuple[str, str, str]],
    takeaways: list[tuple[str, str, str]],
    has_series2: bool,
    is_home: bool = False,
):
    data = json.loads(analysis_path.read_text())
    deep = json.loads(deep_path.read_text()) if (deep_path and deep_path.is_file()) else None
    matches = data["matches"]
    disp_a = data["models"][model_a]
    disp_b = data["models"][model_b]
    n_games = data["n_games"]
    wins = data["pooled"]["wins"]
    elo_a = data["elo"][model_a]["rating"]
    ci_a = data["elo"][model_a]["ci95"]
    elo_b = data["elo"][model_b]["rating"]
    ci_b = data["elo"][model_b]["ci95"]
    seat = data["seat_symmetry"]

    paired = data["paired"]
    sweeps_a = paired.get(f"{model_a}_sweeps", 0)
    sweeps_b = paired.get(f"{model_b}_sweeps", 0)
    splits = paired.get("splits", 0)
    p_sign = paired["sign_test_p"]

    if wins[model_a] >= wins[model_b]:
        lead_lbl = f"{model_a} vs {model_b}"
        lead_pair = f"{sweeps_a}-{splits}-{sweeps_b}"
        lead_rec = f"{wins[model_a]}W - {wins[model_b]}L - {wins['draw']}D"
        lead_pct = 100.0 * (wins[model_a] + 0.5 * wins["draw"]) / max(n_games, 1)
        lead_name = disp_a
    else:
        lead_lbl = f"{model_b} vs {model_a}"
        lead_pair = f"{sweeps_b}-{splits}-{sweeps_a}"
        lead_rec = f"{wins[model_b]}W - {wins[model_a]}L - {wins['draw']}D"
        lead_pct = 100.0 * (wins[model_b] + 0.5 * wins["draw"]) / max(n_games, 1)
        lead_name = disp_b

    tel = {model_a: defaultdict(list), model_b: defaultdict(list)}
    for m in matches:
        for s_idx, name in ((0, m["p0"]), (1, m["p1"])):
            if name not in tel:
                continue
            st = m["stats"][s_idx]
            tel[name]["peak_m"].append(m["peak_m"][s_idx])
            if m["first_fac"][s_idx] is not None:
                tel[name]["first_fac"].append(m["first_fac"][s_idx])
            if m["first_t2_s"][s_idx] is not None:
                tel[name]["first_t2"].append(m["first_t2_s"][s_idx])
            tel[name]["t2_facs"].append(m["t2_factories"][s_idx])
            tel[name]["built"].append(m["built"][s_idx])
            tel[name]["lost"].append(m["lost"][s_idx])
            tel[name]["destr"].append(m["destr"][s_idx])
            tel[name]["uplinks"].append(m["uplinks"][s_idx])
            if st:
                acc = 100.0 * (st["commands"] - st["rejected"]) / max(st["commands"], 1)
                tel[name]["acc_pct"].append(acc)
                tel[name]["apm"].append(st["commands"] / max(m["game_s"] / 60.0, 0.1))
                tel[name]["avg_ms"].append(st["avg_ms"])
                tel[name]["comp_tok"].append(st["comp_tokens"] / max(st["decisions"], 1))

    def ms(name, key):
        vals = tel[name][key]
        if not vals:
            return (0.0, 0.0)
        return (statistics.mean(vals), statistics.stdev(vals) if len(vals) > 1 else 0.0)

    kpis = [
        ("Peak Metal Income (M/s)", "peak_m", ".1f"),
        ("First Factory Online (s)", "first_fac", ".1f"),
        ("First T2 Factory Queued (s)", "first_t2", ".1f"),
        ("T2 Factories Queued / Game", "t2_facs", ".2f"),
        ("Units Built / Game", "built", ".1f"),
        ("Units Lost / Game", "lost", ".1f"),
        ("Metal Value Destroyed / Game", "destr", ".0f"),
        ("Uplinks Captured / Game", "uplinks", ".1f"),
        ("Effective Commands / Min (APM)", "apm", ".1f"),
        ("Command Acceptance (%)", "acc_pct", ".2f"),
        ("Avg Decision Latency (ms)", "avg_ms", ".0f"),
        ("Completion Tokens / Turn", "comp_tok", ".0f"),
    ]
    kpi_html = []
    for label, key, fmt in kpis:
        ma, sa = ms(model_a, key)
        mb, sb = ms(model_b, key)
        mx = max(ma, mb, 1e-4)
        wa = min(100.0, 100.0 * ma / mx)
        wb = min(100.0, 100.0 * mb / mx)
        kpi_html.append(
            f"<tr><td>{html.escape(label)}</td>"
            f"<td><div class='bar-wrap'><div class='bar' style='width:{wa:.1f}%;background:{col_a}'></div><span>{ma:{fmt}} +/- {sa:{fmt}}</span></div></td>"
            f"<td><div class='bar-wrap'><div class='bar' style='width:{wb:.1f}%;background:{col_b}'></div><span>{mb:{fmt}} +/- {sb:{fmt}}</span></div></td></tr>"
        )

    top4_tags = data.get("top4", [])
    by_tag = {m["tag"]: m for m in matches}
    top4_cards = []
    for i, tag in enumerate(top4_tags, 1):
        m = by_tag.get(tag)
        if not m:
            continue
        dur = f"{int(m['game_s']//60):02d}:{int(m['game_s']%60):02d}"
        vpr_url = f"{REPO_URL}/blob/main/{replays_rel}/{tag}.vpr"
        top4_cards.append(
            f"<div class='hl-card'><div class='hl-rank'>TOP #{i} &middot; EXCITEMENT {m['excitement']:.1f}</div>"
            f"<h3>Seed {m['seed']} ({html.escape(m['planet'])})</h3>"
            f"<p class='hl-match'><span class='cyan'>{html.escape(m['p0'])}</span> vs <span class='amber'>{html.escape(m['p1'])}</span></p>"
            f"<p class='hl-meta'>Winner: <strong>{html.escape(m['winner'])}</strong> ({html.escape(m['win_reason'])}) &middot; {dur}</p>"
            f"<p class='hl-meta'>Destroyed: {m['destr'][0]:,} vs {m['destr'][1]:,} &middot; Uplinks: {m['uplinks'][0]}-{m['uplinks'][1]}</p>"
            f"<p class='hl-link'><a href='{vpr_url}'>Download Replay (.vpr)</a></p></div>"
        )

    gal_html = []
    for img_rel, title, cap in gallery:
        gal_html.append(
            f"<figure class='gal-card'>"
            f"<a href='{html.escape(img_rel)}' target='_blank' rel='noopener'><img src='{html.escape(img_rel)}' alt='{html.escape(title)}' loading='lazy'/></a>"
            f"<figcaption><strong>{html.escape(title)}</strong><p>{html.escape(cap)}</p></figcaption>"
            f"</figure>"
        )

    tk_html = []
    for lbl, val, desc in takeaways:
        tk_html.append(
            f"<div class='stat-card'><div class='stat-label'>{html.escape(lbl)}</div>"
            f"<div class='stat-val' style='color:{col_a}'>{html.escape(val)}</div>"
            f"<div class='stat-note'>{html.escape(desc)}</div></div>"
        )

    ledger_rows = []
    for m in matches:
        dur = f"{int(m['game_s']//60):02d}:{int(m['game_s']%60):02d}"
        wcol = col_a if m["winner"] == model_a else col_b
        vpr_url = f"{REPO_URL}/blob/main/{replays_rel}/{m['tag']}.vpr"
        ledger_rows.append(
            f"<tr data-winner='{html.escape(m['winner'])}'><td>{m['seed']}</td><td>{html.escape(m['planet'])}</td>"
            f"<td class='cyan'>{html.escape(m['p0'])}</td><td class='amber'>{html.escape(m['p1'])}</td>"
            f"<td style='color:{wcol}'><strong>{html.escape(m['winner'])}</strong></td>"
            f"<td>{html.escape(m['win_reason'])}</td><td>{dur}</td>"
            f"<td>{m['destr'][0]:,} / {m['destr'][1]:,}</td><td>{m['uplinks'][0]}-{m['uplinks'][1]}</td>"
            f"<td>{m['excitement']:.1f}</td><td><a class='vpr-btn' href='{vpr_url}'>.vpr</a></td></tr>"
        )

    nav_series2 = (
        f'<a class="{"active" if active_nav == "s2" else ""}" href="glm-vs-deepseek.html">Reported Results #2: GLM-5.3 vs DeepSeek-V4.1 (20G)</a>'
        if has_series2
        else '<span class="nav-pill">Series #2: GLM-5.3 vs DeepSeek-V4.1</span>'
    )

    hero_block = (
        f"""<header class="hero">
      <div class="pill">100% Clean-Room Open-Source &middot; Rust + Bevy &middot; MIT / Apache-2.0</div>
      <h1>Vector Protocol</h1>
      <p class="sub">Deterministic 32.32 fixed-point real-time strategy engine and mirrored LLM benchmark with 3D curl-noise fluid smoke, eroded alpine terrain, weathered PBR hardware, exclusive faction Commander crests, and 48 kHz spatial stereo SFX.</p>
      <div class="cta-row">
        <a class="btn-primary" href="{REPO_URL}">View Source &amp; Replays on GitHub</a>
        <a class="btn-ghost" href="{REPO_URL}/blob/main/{results_md_rel}">Full Reported Results (Markdown)</a>
      </div>
      <img class="hero-img" src="assets/hero_battle.jpg" alt="Vector Protocol Live Combat Frame" />
    </header>"""
        if is_home
        else f"""<header class="hero" style="padding-bottom:18px">
      <div class="pill">Vector Protocol Bench v2 &middot; Reported Results</div>
      <h1>{html.escape(series_title)}</h1>
      <p class="sub">{html.escape(series_sub)}</p>
      <div class="cta-row">
        <a class="btn-primary" href="{REPO_URL}/tree/main/{replays_rel}">Browse All 20 Replays (.vpr)</a>
        <a class="btn-ghost" href="{REPO_URL}/blob/main/{results_md_rel}">Full Reported Results (Markdown)</a>
      </div>
    </header>"""
    )

    svg1 = svg_elo_forest(model_a, disp_a, elo_a, ci_a, model_b, disp_b, elo_b, ci_b, col_a, col_b)
    svg2 = svg_paired_timeline(matches, model_a, disp_a, model_b, disp_b, col_a, col_b)
    svg3 = svg_efficiency_scatter(matches, model_a, disp_a, model_b, disp_b, col_a, col_b)
    svg4 = svg_doctrine_butterfly(matches, model_a, disp_a, model_b, disp_b, col_a, col_b)
    deep_html = build_deep_section_html(deep, model_a, disp_a, model_b, disp_b, col_a, col_b)

    page = f"""<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>{html.escape(series_title)} | Vector Protocol</title>
  <style>
    :root {{
      --bg: #060a11; --card: #0d1421; --card2: #111b2d; --border: #1e2f49;
      --text: #e8f0fa; --muted: #8fa6c2; --cyan: #2ae0ff; --amber: #ffaa2b; --green: #38e59a;
    }}
    * {{ box-sizing: border-box; }}
    body {{ margin: 0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; background: radial-gradient(ellipse at 50% -10%, #122138 0%, var(--bg) 58%); color: var(--text); line-height: 1.55; }}
    .wrap {{ max-width: 1220px; margin: 0 auto; padding: 24px 22px 76px; }}
    .nav {{ display: flex; gap: 10px; align-items: center; flex-wrap: wrap; padding-bottom: 18px; border-bottom: 1px solid rgba(255,255,255,0.07); }}
    .nav a, .nav-pill {{ padding: 8px 14px; border-radius: 9px; border: 1px solid var(--border); color: var(--text); text-decoration: none; font-size: 0.88rem; background: rgba(255,255,255,0.03); transition: 0.15s; }}
    .nav a:hover {{ border-color: var(--cyan); }}
    .nav a.active {{ border-color: var(--cyan); color: var(--cyan); background: rgba(42,224,255,0.10); font-weight: 600; }}
    .nav-pill {{ color: var(--muted); border-style: dashed; }}
    .hero {{ text-align: center; padding: 28px 0 32px; }}
    .pill {{ display: inline-block; padding: 5px 14px; border: 1px solid var(--border); border-radius: 999px; font-size: 12px; letter-spacing: 0.08em; text-transform: uppercase; color: var(--cyan); background: rgba(42,224,255,0.08); }}
    h1 {{ font-size: clamp(2.0rem, 4.4vw, 3.2rem); margin: 14px 0 10px; letter-spacing: -0.02em; }}
    .sub {{ max-width: 820px; margin: 0 auto 20px; color: var(--muted); font-size: 1.05rem; }}
    .cta-row {{ display: flex; gap: 12px; justify-content: center; flex-wrap: wrap; margin-bottom: 22px; }}
    .btn-primary {{ padding: 10px 20px; border-radius: 10px; background: linear-gradient(90deg, #1fb8d9, #2ae0ff); color: #04101a; font-weight: 700; text-decoration: none; }}
    .btn-ghost {{ padding: 10px 20px; border-radius: 10px; border: 1px solid #2b4162; color: var(--text); font-weight: 600; text-decoration: none; background: rgba(255,255,255,0.04); }}
    .hero-img {{ width: 100%; border-radius: 14px; border: 1px solid var(--border); box-shadow: 0 24px 64px rgba(0,0,0,0.6); }}
    h2 {{ font-size: 1.48rem; margin: 44px 0 16px; border-bottom: 1px solid var(--border); padding-bottom: 8px; display: flex; justify-content: space-between; align-items: baseline; flex-wrap: wrap; gap: 10px; }}
    h2 small {{ font-size: 0.85rem; color: var(--muted); font-weight: 400; }}
    h3 {{ font-size: 1.08rem; margin: 24px 0 10px; color: #d5e6fa; }}
    .grid-4 {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(240px, 1fr)); gap: 16px; margin: 24px 0; }}
    .grid-2 {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(460px, 1fr)); gap: 18px; margin: 18px 0; }}
    .stat-card, .chart-card, .hl-card, .gal-card, .quote-card {{ background: linear-gradient(180deg, var(--card2), var(--card)); border: 1px solid var(--border); border-radius: 13px; padding: 18px 20px; }}
    .stat-label {{ font-size: 11.5px; text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted); }}
    .stat-val {{ font-size: 1.8rem; font-weight: 700; margin: 6px 0 4px; }}
    .stat-note {{ font-size: 0.86rem; color: var(--muted); }}
    .chart-card h3 {{ margin: 0 0 10px; font-size: 1.02rem; color: var(--text); }}
    .chart-svg {{ width: 100%; height: auto; display: block; }}
    .gal-grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(460px, 1fr)); gap: 18px; }}
    .gal-card {{ padding: 0; overflow: hidden; margin: 0; }}
    .gal-card img {{ width: 100%; display: block; border-bottom: 1px solid var(--border); transition: transform 0.25s; }}
    .gal-card a:hover img {{ transform: scale(1.015); }}
    .gal-card figcaption {{ padding: 14px 18px; }}
    .gal-card figcaption strong {{ display: block; font-size: 1.0rem; margin-bottom: 4px; }}
    .gal-card figcaption p {{ margin: 0; font-size: 0.88rem; color: var(--muted); }}
    .cyan {{ color: var(--cyan); }} .amber {{ color: var(--amber); }}
    .hl-rank {{ font-size: 11px; letter-spacing: 0.1em; color: var(--green); font-weight: 700; }}
    .hl-card h3 {{ margin: 6px 0; font-size: 1.12rem; }}
    .hl-match {{ font-weight: 600; margin: 4px 0; }}
    .hl-meta {{ font-size: 0.85rem; color: var(--muted); margin: 3px 0; }}
    .hl-link {{ margin: 10px 0 0; }}
    .hl-link a, .vpr-btn {{ color: var(--cyan); text-decoration: none; font-size: 0.84rem; font-weight: 600; }}
    .vpr-btn {{ padding: 3px 8px; border-radius: 6px; border: 1px solid rgba(42,224,255,0.35); background: rgba(42,224,255,0.08); }}
    .filter-row {{ display: flex; gap: 8px; margin-bottom: 12px; flex-wrap: wrap; }}
    .filter-btn {{ cursor: pointer; padding: 6px 12px; border-radius: 8px; border: 1px solid var(--border); background: var(--card); color: var(--text); font-size: 0.84rem; }}
    .filter-btn.active {{ border-color: var(--cyan); color: var(--cyan); background: rgba(42,224,255,0.12); }}
    .tbl-wrap {{ overflow-x: auto; }}
    table {{ width: 100%; border-collapse: collapse; background: var(--card); border: 1px solid var(--border); border-radius: 12px; overflow: hidden; font-size: 0.88rem; }}
    th, td {{ padding: 10px 12px; text-align: left; border-bottom: 1px solid rgba(255,255,255,0.06); white-space: nowrap; }}
    th {{ background: rgba(255,255,255,0.04); font-size: 11.5px; text-transform: uppercase; letter-spacing: 0.06em; color: var(--muted); }}
    .bar-wrap {{ position: relative; background: rgba(255,255,255,0.05); border-radius: 6px; padding: 3px 8px; overflow: hidden; min-width: 150px; }}
    .bar {{ position: absolute; left: 0; top: 0; bottom: 0; border-radius: 6px; opacity: 0.36; }}
    .bar-wrap span {{ position: relative; z-index: 1; font-weight: 600; font-size: 0.84rem; }}
    .unit-block {{ margin-top: 12px; padding-top: 10px; border-top: 1px solid rgba(255,255,255,0.07); }}
    .unit-lbl {{ font-size: 0.82rem; font-weight: 700; margin-bottom: 6px; }}
    .pill-wrap {{ display: flex; flex-wrap: wrap; gap: 6px; }}
    .unit-pill {{ font-size: 0.78rem; padding: 3px 8px; border-radius: 7px; border: 1px solid var(--border); background: rgba(255,255,255,0.03); color: #d5e6fa; }}
    .unit-pill code {{ color: var(--text); font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 0.77rem; }}
    .rej-cols {{ display: grid; grid-template-columns: 1fr 1fr; gap: 14px; margin-top: 10px; }}
    .rej-ul {{ margin: 4px 0 0; padding-left: 16px; font-size: 0.84rem; color: #c7ddf5; }}
    .rej-ul li {{ margin: 4px 0; }}
    .quote-card {{ padding: 15px 18px; }}
    .q-head {{ display: flex; justify-content: space-between; align-items: center; gap: 8px; flex-wrap: wrap; margin-bottom: 8px; }}
    .q-badge {{ font-size: 0.78rem; font-weight: 700; padding: 2px 9px; border-radius: 999px; border: 1px solid var(--border); background: rgba(255,255,255,0.04); }}
    .q-meta {{ font-size: 0.78rem; color: var(--muted); font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }}
    .q-intent {{ font-size: 0.87rem; color: var(--text); margin-bottom: 6px; }}
    .q-note {{ font-size: 0.85rem; color: #b5cbe4; font-style: italic; background: rgba(0,0,0,0.22); border-left: 3px solid var(--border); padding: 8px 10px; border-radius: 0 7px 7px 0; }}
    pre {{ background: #0a101b; border: 1px solid var(--border); border-radius: 10px; padding: 16px; overflow-x: auto; font-size: 0.86rem; color: #c7ddf5; }}
    footer {{ margin-top: 56px; padding-top: 20px; border-top: 1px solid var(--border); color: var(--muted); font-size: 0.86rem; text-align: center; }}
  </style>
</head>
<body>
  <div class="wrap">
    <nav class="nav">
      <a class="{"active" if active_nav == "s1" else ""}" href="index.html">Reported Results #1: Qwen38-27B vs Ornith-1.5-122B (20G)</a>
      {nav_series2}
      <a href="{REPO_URL}" style="margin-left:auto">GitHub Source</a>
    </nav>

    {hero_block}

    <section class="grid-4">
      <div class="stat-card">
        <div class="stat-label">Paired-Seed Score ({html.escape(lead_lbl)})</div>
        <div class="stat-val">{lead_pair}</div>
        <div class="stat-note">10 mirrored seeds &middot; exact sign test p = {p_sign:.4f}</div>
      </div>
      <div class="stat-card">
        <div class="stat-label">Bradley-Terry Elo (95% CI)</div>
        <div class="stat-val"><span style="color:{col_a}">{elo_a:.0f}</span> / <span style="color:{col_b}">{elo_b:.0f}</span></div>
        <div class="stat-note">{html.escape(model_a)} [{ci_a[0]:.0f}..{ci_a[1]:.0f}] vs {html.escape(model_b)} [{ci_b[0]:.0f}..{ci_b[1]:.0f}]</div>
      </div>
      <div class="stat-card">
        <div class="stat-label">Pooled 20-Game Record</div>
        <div class="stat-val">{lead_rec}</div>
        <div class="stat-note">{html.escape(lead_name)} {lead_pct:.1f}% win rate</div>
      </div>
      <div class="stat-card">
        <div class="stat-label">Seat-Symmetry Fairness</div>
        <div class="stat-val"><span class="cyan">{seat['seat0_cyan_wins']}</span> vs <span class="amber">{seat['seat1_amber_wins']}</span></div>
        <div class="stat-note">Cyan vs Amber wins &middot; binomial p = {seat['binomial_p']:.4f}</div>
      </div>
    </section>

    <h2>Visual Telemetry &amp; Statistical Charts <small>Generated directly from all 20 verified .vpr replays</small></h2>
    <div class="grid-2">
      <div class="chart-card">
        <h3>Bradley-Terry Elo Ratings &amp; 95% Bootstrap CIs</h3>
        {svg1}
      </div>
      <div class="chart-card">
        <h3>Paired-Seed Mirror Matrix &amp; Match Durations</h3>
        {svg2}
      </div>
      <div class="chart-card">
        <h3>Combat Trade Efficiency: Units Built vs Metal Value Destroyed</h3>
        {svg3}
      </div>
      <div class="chart-card">
        <h3>Emergent RTS Doctrine Profile (Total Commands across 20 Games)</h3>
        {svg4}
      </div>
    </div>

    {deep_html}

    <h2>Observed Gameplay Gallery <small>Choice frames captured directly from the Top 4 matches</small></h2>
    <div class="gal-grid">{''.join(gal_html)}</div>

    <h2>Key Takeaways</h2>
    <div class="grid-4">{''.join(tk_html)}</div>

    <h2>Top 4 Highlight Matches <small>Ranked by battle scale, closeness, Uplink swings, and Commander action</small></h2>
    <div class="grid-4">{''.join(top4_cards)}</div>

    <h2>Continuous Macro, Micro &amp; Protocol Telemetry <small>20-Game Mean +/- Std</small></h2>
    <div class="tbl-wrap">
      <table>
        <thead><tr><th>Metric</th><th style="color:{col_a}">{html.escape(disp_a)}</th><th style="color:{col_b}">{html.escape(disp_b)}</th></tr></thead>
        <tbody>{''.join(kpi_html)}</tbody>
      </table>
    </div>

    <h2>Full 20-Game Ledger &amp; Verified Replays <small>Every .vpr replay is committed in git for bit-exact reproduction</small></h2>
    <div class="filter-row">
      <button class="filter-btn active" onclick="filterLedger('all', this)">All 20 Games</button>
      <button class="filter-btn" onclick="filterLedger('{html.escape(model_a)}', this)">{html.escape(disp_a)} Wins ({wins[model_a]})</button>
      <button class="filter-btn" onclick="filterLedger('{html.escape(model_b)}', this)">{html.escape(disp_b)} Wins ({wins[model_b]})</button>
    </div>
    <div class="tbl-wrap">
      <table id="ledger">
        <thead><tr><th>Seed</th><th>Biome</th><th>Cyan (P0)</th><th>Amber (P1)</th><th>Winner</th><th>Reason</th><th>Time</th><th>Destroyed (P0/P1)</th><th>Uplinks</th><th>Excitement</th><th>Replay</th></tr></thead>
        <tbody>{''.join(ledger_rows)}</tbody>
      </table>
    </div>

    <h2>Clean-Room Open-Source Quick Start</h2>
    <div class="grid-2" style="align-items:center">
      <img class="hero-img" src="assets/hero_base.jpg" alt="Base Construction and Exclusive Commander Crest" />
      <div>
        <pre><code>git clone {REPO_URL}.git
cd vector-protocol-open
cargo run --release -p vp-forge -- --out assets/generated
cargo build --release --workspace
cargo test --release --workspace

# Replay &amp; watch any published match in 3D:
./target/release/vp-viewer {replays_rel}/{matches[0]['tag']}.vpr --director --planet earth</code></pre>
        <p class="stat-note">100% clean-room Rust + Bevy (MIT / Apache-2.0). Every 3D model, weathered PBR texture, strategic Commander crest, curl-noise smoke shader, and 48 kHz stereo SFX clip is synthesized in ~0.4 s with zero third-party game assets.</p>
      </div>
    </div>

    <footer>Vector Protocol &middot; Dual-licensed MIT / Apache-2.0 &middot; Bench v2 Rules v12 / Protocol v4 (Engine updated to Rules v13)</footer>
  </div>
  <script>
    function filterLedger(who, btn) {{
      document.querySelectorAll('.filter-btn').forEach(b => b.classList.remove('active'));
      btn.classList.add('active');
      document.querySelectorAll('#ledger tbody tr').forEach(tr => {{
        tr.style.display = (who === 'all' || tr.dataset.winner === who) ? '' : 'none';
      }});
    }}
  </script>
</body>
</html>
"""
    out_html.write_text(page)
    print(f"Wrote {out_html} ({len(page):,} bytes)")


def main():
    s1_json = ROOT / "results" / "qwen38-vs-ornith-20" / "analysis.json"
    s1_deep = ROOT / "results" / "qwen38-vs-ornith-20" / "deep_analysis.json"
    s2_json = ROOT / "results" / "glm-vs-deepseek-20" / "analysis.json"
    s2_deep = ROOT / "results" / "glm-vs-deepseek-20" / "deep_analysis.json"
    has_s2 = s2_json.is_file()

    if s1_json.is_file():
        render_series_page(
            analysis_path=s1_json,
            deep_path=s1_deep,
            out_html=DOCS / "index.html",
            series_title="Vector Protocol | Reported Results: Qwen38-27B vs Ornith-1.5-122B",
            series_sub="20 mirrored deterministic RTS games across canonical paired seeds 201 to 210.",
            active_nav="s1",
            model_a="qwen38",
            model_b="ornith",
            col_a="#2ae0ff",
            col_b="#ffaa2b",
            results_md_rel="docs/RESULTS_QWEN38_VS_ORNITH.md",
            replays_rel="results/qwen38-vs-ornith-20/replays",
            gallery=[
                (
                    "assets/shot_seed208_salvo.jpg",
                    "Top #1 (Seed 208, Leg B): Armored Salvos & Exclusive Cyan Vanguard Crest",
                    "Ornith's Cyan Commander anchors the western base beneath its exclusive Vanguard Aegis crest while heavy armor trades sunlit 3D curl-noise missile salvos across a crater-scarred alpine valley. Qwen38 takes the 13:01 slugfest (68,680 vs 24,400 metal destroyed).",
                ),
                (
                    "assets/shot_seed202_pip.jpg",
                    "Top #2 (Seed 202, Leg A): Tropical Massed Volley + Live CAM 2 PiP Flank",
                    "Live CAM 2 Picture-in-Picture catches Ornith's Amber bomber wing flanking south over a tropical lake while Qwen38's central ground column unleashes a multi-trail rocket barrage across Uplink #2.",
                ),
                (
                    "assets/shot_seed210_comeback.jpg",
                    "Top #3 (Seed 210, Leg B): 7-1 Uplink Comeback & Amber Solaris Commander",
                    "Down 5-0 in Uplinks with Ornith's Domination timer halfway to victory, Qwen38's Amber Commander (under its hexagonal Solaris crest) weathers incoming missile fire and counter-punches for a comeback Commander kill at 08:59.",
                ),
                (
                    "assets/shot_seed204_ornith.jpg",
                    "Top #4 (Seed 204, Leg B): Red Alert Dogfight & Ornith Victory",
                    "ALERT: CYAN COMMANDER UNDER HEAVY FIRE! Ornith rallies heavy T2 armor and air cover around Uplink #0 through dense volumetric smoke to secure a razor-close 47,975 vs 32,005 Commander-kill victory.",
                ),
            ],
            takeaways=[
                ("1. Turn-1 T2 Tech Discipline", "20/20 Build Phase", "Qwen38 queued T2 in 20/20 Build Phases (17/20 on Turn 1) with 6.25 build-phase fabbers vs Ornith's 2.55, building 11x more radar."),
                ("2. Heavy Armor Over Swarm", "48.1% Vehicles", "Qwen38 favored heavy armor (tank_heavy_armor #1 at 20.7%) and 91 T2 missile bots, destroying +65.5% more metal with 40.5% fewer units."),
                ("3. Battlefield Sustainment", "66.7% Repair Notes", "Qwen38 wrote about repair/reclaim on 66.7% of turns (172 repairs, 634 reclaims) and defended on 54.1% of turns (2x Ornith)."),
                ("4. Cleanest Tool Precision", "Only 6 Rejections", "Qwen38 committed just 6 rejected commands across 20 games vs Ornith's 48, using 33% fewer output tokens per turn (171 vs 254)."),
            ],
            has_series2=has_s2,
            is_home=True,
        )

    if has_s2:
        s2_gal = []
        for fname, title, cap in [
            (
                "assets/shot_gd_top1.jpg",
                "Top #1 (Earth, Seed 204 Leg B): 306 M/s DeepSeek Air Armada vs 38-Command GLM Focus Fire",
                "DeepSeek pushes a massive Cyan air wing over Uplink #0 while GLM executes 38 surgical focus-fire attack orders in a single window, swinging the alpine slugfest to a 74,820 vs 36,325 Commander-kill win.",
            ),
            (
                "assets/shot_gd_top2.jpg",
                "Top #2 (Desert, Seed 207 Leg B): Saharan Oasis Siege & Uplink Domination",
                "DeepSeek's Cyan armor fires curling 3D curl-noise missile salvos across a cobalt desert oasis straight into GLM's base under its Amber Solaris Commander crest, sealing a 12:55 Domination victory (122k combined metal destroyed).",
            ),
            (
                "assets/shot_gd_top3.jpg",
                "Top #3 (Ice Tundra, Seed 202 Leg B): Glacial Frontline Duel + Live CAM 2 PiP",
                "GLM's Amber Commander fights point-blank on snowfields beside frozen glacial basins while live CAM 2 Picture-in-Picture tracks the southern armor flank in a 12:40 thriller.",
            ),
            (
                "assets/shot_gd_top4.jpg",
                "Top #4 (Lava Caldera, Seed 201 Leg A): Obsidian Magma Lakes & Twin Volumetric Missiles",
                "GLM's massed Cyan heavy armor holds Uplink #0 between bubbling volcanic magma lakes and basalt spires, firing blazing curling missile trails across the caldera.",
            ),
        ]:
            if (DOCS / fname).is_file():
                s2_gal.append((fname, title, cap))

        render_series_page(
            analysis_path=s2_json,
            deep_path=s2_deep,
            out_html=DOCS / "glm-vs-deepseek.html",
            series_title="Reported Results: GLM-5.3-Flash-EXL3 vs DeepSeek-V4.1-Flash-1017",
            series_sub="20 mirrored deterministic RTS games across canonical paired seeds 201 to 210 (Rules v12 / Protocol v4).",
            active_nav="s2",
            model_a="glm",
            model_b="deepseek",
            col_a="#2ae0ff",
            col_b="#ffaa2b",
            results_md_rel="docs/RESULTS_GLM_VS_DEEPSEEK.md",
            replays_rel="results/glm-vs-deepseek-20/replays",
            gallery=s2_gal,
            takeaways=[
                ("1. Exact Deadlock", "10 - 10 (3-4-3)", "3 GLM sweeps, 4 splits, 3 DeepSeek sweeps across 10 mirrored seeds (Elo 1500.0 vs 1500.0, p = 1.0000)."),
                ("2. DeepSeek Hyper-Macro", "7,714 Units Queued", "DeepSeek rushed T2 on Turn 1 in 20/20 games, peaked at +217 M/s by min 7, fielded 23.5% Air (6.6x GLM), and issued 14.1 cmds/turn."),
                ("3. GLM T2 Specialist", "39.6% T2 & 58 Live", "GLM built 8.4 build-phase fabbers (3.2x DeepSeek), led min 1-3 eco, focused fire 16.3x more (114 vs 7), and dominated min 11-12 survival."),
                ("4. Commander Tunnel Vision", "12-15% Danger React", "Both LLMs revised notes 94-96% of turns, yet only retreated on 14.6% (GLM) / 12.5% (DeepSeek) of turns when Commander HP fell under 85%."),
            ],
            has_series2=True,
            is_home=False,
        )


if __name__ == "__main__":
    main()
