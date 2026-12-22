#!/usr/bin/env python3
"""Deterministic publisher for raptor-q BENCHMARKS.md and SVG charts.

Reads `benchmarks/sessions.json` and writes `BENCHMARKS.md` plus deterministic
zero-based linear SVG charts under `benchmarks/charts/`.

Usage:
    python3 benchmarks/publish.py           # regenerate BENCHMARKS.md & charts
    python3 benchmarks/publish.py --verify  # fail if any output is stale
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parent.parent
SESSIONS_PATH = ROOT / "benchmarks" / "sessions.json"
CHARTS_DIR = ROOT / "benchmarks" / "charts"
BENCHMARKS_MD = ROOT / "BENCHMARKS.md"

GIB = float(1 << 30)

# Thresholds for flagging an unstable cell in the Unstable Cells section.
UNSTABLE_CI_HALF_PCT = 1.5
UNSTABLE_SPREAD_PCT = 8.0

# Accessible colorblind-safe Okabe-Ito palette.
SERIES_STYLE = {
    "raptor_q": ("raptor-q", "#0072B2"),
    "raptor_q_buffered": ("raptor-q (buffered)", "#0072B2"),
    "raptor_q_scattered": ("raptor-q (scattered)", "#56B4E9"),
    "raptor_q_owned": ("raptor-q (owned)", "#56B4E9"),
    "cberner": ("cberner/raptorq", "#E69F00"),
    "cberner_owned": ("cberner/raptorq (owned)", "#E69F00"),
    "graptor_q": ("graptor-q", "#009E73"),
    "xssnick": ("xssnick/raptorq", "#CC79A7"),
}


def fmt_sig3(val: float) -> str:
    """Format a positive scalar cleanly with 3 significant figures and commas."""
    if val >= 1000.0:
        return f"{round(val):,}"
    if val >= 100.0:
        return f"{val:.0f}"
    if val >= 10.0:
        return f"{val:.1f}"
    if val >= 1.0:
        return f"{val:.2f}"
    return f"{val:.3f}"


def fmt_pair(a: float | None, b: float | None) -> str:
    sa = "-" if a is None else fmt_sig3(a)
    sb = "-" if b is None else fmt_sig3(b)
    return f"{sa} / {sb}"


def fmt_bytes(n: int) -> str:
    if n == 0:
        return "0 B"
    if n >= 1024 * 1024:
        return f"{n / (1024.0 * 1024.0):.2f} MiB"
    if n >= 1024:
        return f"{n / 1024.0:.1f} KiB"
    return f"{n:,} B"


def fmt_alloc(entry: dict | None) -> str:
    if entry is None:
        return "-"
    return f"{int(entry['allocs']):,} ({fmt_bytes(int(entry['bytes']))})"


def case_ns(session: dict, key: str) -> float | None:
    entry = session["cases"].get(key)
    return None if entry is None else float(entry["median_ns"])


def case_us(session: dict, key: str) -> float | None:
    ns = case_ns(session, key)
    return None if ns is None else ns / 1_000.0


def case_ms(session: dict, key: str) -> float | None:
    ns = case_ns(session, key)
    return None if ns is None else ns / 1_000_000.0


def case_gib_s(session: dict, key: str) -> float | None:
    entry = session["cases"].get(key)
    if entry is None or entry.get("bytes") is None:
        return None
    ns = float(entry["median_ns"])
    nbytes = float(entry["bytes"])
    return (nbytes / GIB) / (ns * 1e-9)


def nice_axis_max(max_val: float) -> tuple[float, list[float]]:
    """Return a clean zero-based linear upper bound and 4-5 tick marks."""
    if max_val <= 0:
        return 1.0, [0.0, 0.25, 0.5, 0.75, 1.0]
    raw_step = max_val / 4.0
    exp = math.floor(math.log10(raw_step))
    mag = 10.0**exp
    norm = raw_step / mag
    if norm <= 1.0:
        step = 1.0 * mag
    elif norm <= 2.0:
        step = 2.0 * mag
    elif norm <= 2.5:
        step = 2.5 * mag
    elif norm <= 5.0:
        step = 5.0 * mag
    else:
        step = 10.0 * mag
    top = math.ceil((max_val * 1.12) / step) * step
    ticks = []
    cur = 0.0
    while cur <= top + step * 1e-6:
        ticks.append(round(cur, 6))
        cur += step
    return top, ticks


def fmt_tick(val: float) -> str:
    if val == 0:
        return "0"
    if abs(val - round(val)) < 1e-6:
        return f"{int(round(val)):,}"
    if val < 1.0:
        return f"{val:.2f}".rstrip("0").rstrip(".")
    return f"{val:.1f}".rstrip("0").rstrip(".")


def render_two_panel_svg(
    *,
    title: str,
    subtitle: str,
    unit: str,
    series_keys: list[str],
    panels: list[dict],
) -> str:
    """Render a deterministic two-panel horizontal bar chart SVG.

    Each panel has:
        title: str
        groups: list of { "label": str, "values": { series_key: float | None } }
    All axes are strictly zero-based linear.
    """
    width = 960
    header_h = 74
    legend_h = 26
    panel_top = header_h + legend_h + 10
    n_series = len(series_keys)
    bar_h = 15 if n_series >= 5 else 16
    bar_gap = 4
    group_inner_h = n_series * bar_h + (n_series - 1) * bar_gap
    group_gap = 22
    max_groups = max(len(p["groups"]) for p in panels)
    plot_h = max_groups * group_inner_h + (max_groups - 1) * group_gap + 16
    panel_title_h = 24
    axis_h = 34
    footer_pad = 16
    height = panel_top + panel_title_h + plot_h + axis_h + footer_pad

    left_margin = 20
    right_margin = 20
    panel_gap = 36
    panel_w = (width - left_margin - right_margin - panel_gap) / 2.0
    label_col_w = 82
    value_pad_r = 56

    lines: list[str] = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" aria-label="{escape(title)}">',
        "  <style>",
        '    text { font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif; fill: #1f2937; }',
        "    .title { font-size: 16px; font-weight: 700; }",
        "    .subtitle { font-size: 12px; fill: #4b5563; }",
        "    .panel-title { font-size: 13px; font-weight: 600; fill: #111827; }",
        "    .group-label { font-size: 11.5px; font-weight: 600; fill: #374151; }",
        "    .tick-label { font-size: 10.5px; fill: #6b7280; }",
        "    .val-label { font-size: 10.5px; font-weight: 500; fill: #1f2937; }",
        "    .legend-label { font-size: 11.5px; fill: #1f2937; }",
        "    .axis-title { font-size: 11px; fill: #4b5563; }",
        "  </style>",
        f'  <rect x="0" y="0" width="{width}" height="{height}" fill="#ffffff" rx="6" />',
        f'  <rect x="0.5" y="0.5" width="{width - 1}" height="{height - 1}" fill="none" stroke="#e5e7eb" rx="6" />',
        f'  <text x="20" y="28" class="title">{escape(title)}</text>',
        f'  <text x="20" y="48" class="subtitle">{escape(subtitle)}</text>',
    ]

    # Legend row.
    lx = 20.0
    ly = header_h
    for sk in series_keys:
        sname, color = SERIES_STYLE[sk]
        lines.append(
            f'  <rect x="{lx:.1f}" y="{ly - 10:.1f}" width="12" height="12" rx="2" fill="{color}" />'
        )
        lines.append(
            f'  <text x="{lx + 17:.1f}" y="{ly:.1f}" class="legend-label">{escape(sname)}</text>'
        )
        lx += max(112.0, len(sname) * 6.8 + 38.0)

    for p_idx, panel in enumerate(panels):
        px = left_margin + p_idx * (panel_w + panel_gap)
        plot_x = px + label_col_w
        plot_w = panel_w - label_col_w - value_pad_r
        plot_y = panel_top + panel_title_h

        lines.append(
            f'  <text x="{px:.1f}" y="{panel_top + 14:.1f}" class="panel-title">{escape(panel["title"])}</text>'
        )

        vals = [
            v
            for g in panel["groups"]
            for v in g["values"].values()
            if v is not None
        ]
        axis_max, ticks = nice_axis_max(max(vals) if vals else 1.0)

        y_bottom = plot_y + plot_h
        for tick in ticks:
            tx = plot_x + (tick / axis_max) * plot_w
            stroke = "#9ca3af" if tick == 0 else "#e5e7eb"
            dash = "" if tick == 0 else ' stroke-dasharray="2,3"'
            lines.append(
                f'  <line x1="{tx:.2f}" y1="{plot_y:.1f}" x2="{tx:.2f}" y2="{y_bottom:.1f}" '
                f'stroke="{stroke}" stroke-width="1"{dash} />'
            )
            lines.append(
                f'  <text x="{tx:.2f}" y="{y_bottom + 14:.1f}" text-anchor="middle" class="tick-label">{escape(fmt_tick(tick))}</text>'
            )

        lines.append(
            f'  <text x="{plot_x + plot_w / 2.0:.2f}" y="{y_bottom + 30:.1f}" text-anchor="middle" class="axis-title">{escape(unit)}</text>'
        )

        for g_idx, grp in enumerate(panel["groups"]):
            gy = plot_y + 8 + g_idx * (group_inner_h + group_gap)
            mid_y = gy + group_inner_h / 2.0 + 4.0
            lines.append(
                f'  <text x="{plot_x - 8:.1f}" y="{mid_y:.1f}" text-anchor="end" class="group-label">{escape(grp["label"])}</text>'
            )
            for s_idx, sk in enumerate(series_keys):
                by = gy + s_idx * (bar_h + bar_gap)
                val = grp["values"].get(sk)
                _, color = SERIES_STYLE[sk]
                if val is None:
                    lines.append(
                        f'  <text x="{plot_x + 4:.1f}" y="{by + 11.5:.1f}" class="tick-label">-</text>'
                    )
                    continue
                bw = max(1.0, (val / axis_max) * plot_w)
                lines.append(
                    f'  <rect x="{plot_x:.2f}" y="{by:.1f}" width="{bw:.2f}" height="{bar_h}" rx="2" fill="{color}" />'
                )
                lines.append(
                    f'  <text x="{plot_x + bw + 5:.2f}" y="{by + 11.5:.1f}" class="val-label">{escape(fmt_sig3(val))}</text>'
                )

    lines.append("</svg>")
    return "\n".join(lines) + "\n"


def human_case_name(key: str) -> str:
    parts = key.split("/")
    if len(parts) != 3:
        return key
    group, mid, tail = parts
    labels = {
        "raptor_q": "`raptor-q`",
        "raptor_q_explicit_plan": "`raptor-q`, explicit plan",
        "raptor_q_buffered": "`raptor-q`, buffered",
        "raptor_q_streaming": "`raptor-q`, streaming",
        "raptor_q_owned": "`raptor-q`, owned",
        "raptor_q_scattered": "`raptor-q`, scattered",
        "cberner": "`cberner/raptorq`",
        "cberner_cold": "`cberner/raptorq`, cold",
        "cberner_explicit_plan": "`cberner/raptorq`, explicit plan",
        "cberner_cached": "`cberner/raptorq`, cached",
        "cberner_owned": "`cberner/raptorq`, owned",
        "cberner_cloned": "`cberner/raptorq`, cloned",
        "graptor_q": "`graptor-q`",
        "graptor_q_cold": "`graptor-q`, cold",
        "graptor_q_cached": "`graptor-q`, cached",
        "xssnick": "`xssnick/raptorq`",
    }
    if group == "object_8x100_t1024":
        op = "encode" if mid == "encode" else "5% decode"
        return f"Object 8x100x1,024 B {op} ({labels.get(tail, tail)})"
    imp = labels.get(mid, mid)
    if group == "plan_build":
        return f"Plan build K={int(tail):,} ({imp})"
    if group == "prepare_t64":
        return f"Prepare K={int(tail):,}, T=64 B ({imp})"
    if group == "prepare_t1024":
        return f"Prepare K={int(tail):,}, T=1,024 B ({imp})"
    if group == "repair_batch64":
        return f"Repair batch 64, K=1,000, T={int(tail):,} B ({imp})"
    if group == "decode_0pct_t1024":
        return f"0% decode K={int(tail):,}, T=1,024 B ({imp})"
    if group == "decode_5pct_t64":
        return f"5% decode K={int(tail):,}, T=64 B ({imp})"
    if group == "decode_5pct_t1024":
        return f"5% decode K={int(tail):,}, T=1,024 B ({imp})"
    if group == "t1280_encode":
        return f"T=1,280 B encode K={int(tail):,} ({imp})"
    if group == "t1280_decode_repair_only":
        return f"T=1,280 B repair-only decode K={int(tail):,} ({imp})"
    return key


def collect_unstable(sessions: list[dict]) -> list[tuple[str, str, str]]:
    rows: list[tuple[str, str, str]] = []
    for s in sessions:
        host_label = s["short_host"]
        if s["id"].endswith("matched"):
            host_label = f'{s["short_host"]} (`{s["tier"]}`)'
        for key, entry in sorted(s["cases"].items()):
            ci_pct = float(entry["ci_rel_half_pct"])
            sp_pct = float(entry["spread_pct"])
            if ci_pct >= UNSTABLE_CI_HALF_PCT or sp_pct >= UNSTABLE_SPREAD_PCT:
                med = float(entry["median_ns"])
                lo = float(entry["sample_min_ns"])
                hi = float(entry["sample_max_ns"])
                if med >= 1_000_000.0:
                    unit, scale = "ms", 1_000_000.0
                else:
                    unit, scale = "µs", 1_000.0
                note = (
                    f"95% CI ±{ci_pct:.2f}%, sample range "
                    f"{fmt_sig3(lo / scale)}–{fmt_sig3(hi / scale)} {unit} "
                    f"(spread {sp_pct:.1f}% over {entry['samples']} samples)."
                )
                rows.append((host_label, human_case_name(key), note))
    return rows


def fastest_competitor_ns(
    session: dict, comp_keys: list[tuple[str, str]]
) -> tuple[float, str]:
    best_ns = float("inf")
    best_name = "-"
    for name, key in comp_keys:
        v = case_ns(session, key)
        if v is not None and v < best_ns:
            best_ns = v
            best_name = name
    return best_ns, best_name


def generate_charts(s_alder: dict, s_tiger_v4x: dict) -> dict[Path, str]:
    charts: dict[Path, str] = {}
    hosts = [
        (s_alder["short_host"], s_alder),
        (s_tiger_v4x["short_host"], s_tiger_v4x),
    ]

    # 1. Single-block 5% erasure decode latency (owned handoff for cberner).
    charts[CHARTS_DIR / "decode_5pct.svg"] = render_two_panel_svg(
        title="Single-Block Lossy Decode — Uniform 5% Fixed-Weight Erasures (T = 1,024 B)",
        subtitle="Criterion median latency (µs) — lower is better — cberner/raptorq timed with owned handoff (cloning excluded)",
        unit="Median latency (µs, lower is better)",
        series_keys=["raptor_q", "cberner_owned", "graptor_q", "xssnick"],
        panels=[
            {
                "title": "K = 100, T = 1,024 B (100 KiB, 5 lost)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            "raptor_q": case_us(s, "decode_5pct_t1024/raptor_q/100"),
                            "cberner_owned": case_us(s, "decode_5pct_t1024/cberner_owned/100"),
                            "graptor_q": case_us(s, "decode_5pct_t1024/graptor_q/100"),
                            "xssnick": case_us(s, "decode_5pct_t1024/xssnick/100"),
                        },
                    }
                    for h, s in hosts
                ],
            },
            {
                "title": "K = 1,000, T = 1,024 B (1,000 KiB, 50 lost)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            "raptor_q": case_us(s, "decode_5pct_t1024/raptor_q/1000"),
                            "cberner_owned": case_us(s, "decode_5pct_t1024/cberner_owned/1000"),
                            "graptor_q": case_us(s, "decode_5pct_t1024/graptor_q/1000"),
                            "xssnick": case_us(s, "decode_5pct_t1024/xssnick/1000"),
                        },
                    }
                    for h, s in hosts
                ],
            },
        ],
    )

    # 2. Steady-state repair throughput (buffered matched to Go; owned matched to cberner).
    charts[CHARTS_DIR / "repair_throughput.svg"] = render_two_panel_svg(
        title="Steady-State Repair Generation Throughput (K = 1,000, 64-Symbol Batch)",
        subtitle="Criterion median throughput (GiB/s) — higher is better — buffered matches Go 64×T; owned matches cberner 64 packets",
        unit="Throughput (GiB/s, higher is better)",
        series_keys=["raptor_q_buffered", "raptor_q_owned", "cberner", "graptor_q", "xssnick"],
        panels=[
            {
                "title": "T = 64 B (4 KiB batch)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            sk: case_gib_s(s, f"repair_batch64/{sk}/64")
                            for sk in [
                                "raptor_q_buffered",
                                "raptor_q_owned",
                                "cberner",
                                "graptor_q",
                                "xssnick",
                            ]
                        },
                    }
                    for h, s in hosts
                ],
            },
            {
                "title": "T = 1,024 B (64 KiB batch)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            sk: case_gib_s(s, f"repair_batch64/{sk}/1024")
                            for sk in [
                                "raptor_q_buffered",
                                "raptor_q_owned",
                                "cberner",
                                "graptor_q",
                                "xssnick",
                            ]
                        },
                    }
                    for h, s in hosts
                ],
            },
        ],
    )

    # 3. Lossless systematic decode throughput (includes scattered layout & owned handoff).
    charts[CHARTS_DIR / "lossless_decode.svg"] = render_two_panel_svg(
        title="Single-Block Lossless Decode Throughput (0% Loss, T = 1,024 B)",
        subtitle="Criterion median throughput (GiB/s) — higher is better — scattered layout & cberner owned handoff (cloning excluded)",
        unit="Throughput (GiB/s, higher is better)",
        series_keys=["raptor_q", "raptor_q_scattered", "cberner_owned", "graptor_q", "xssnick"],
        panels=[
            {
                "title": "K = 100, T = 1,024 B (100 KiB)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            sk: case_gib_s(s, f"decode_0pct_t1024/{sk}/100")
                            for sk in [
                                "raptor_q",
                                "raptor_q_scattered",
                                "cberner_owned",
                                "graptor_q",
                                "xssnick",
                            ]
                        },
                    }
                    for h, s in hosts
                ],
            },
            {
                "title": "K = 1,000, T = 1,024 B (1,000 KiB)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            sk: case_gib_s(s, f"decode_0pct_t1024/{sk}/1000")
                            for sk in [
                                "raptor_q",
                                "raptor_q_scattered",
                                "cberner_owned",
                                "graptor_q",
                                "xssnick",
                            ]
                        },
                    }
                    for h, s in hosts
                ],
            },
        ],
    )

    # 4. Multi-block object encode & 5%-loss decode (owned handoff for cberner decode).
    charts[CHARTS_DIR / "object_codec.svg"] = render_two_panel_svg(
        title="Multi-Block Object Codec Latency (Z = 8, K = 100, T = 1,024 B, F = 800 KiB)",
        subtitle="Criterion median latency (µs) — lower is better — cberner decode timed with owned handoff (xssnick single-block only)",
        unit="Median latency (µs, lower is better)",
        series_keys=["raptor_q", "cberner_owned", "graptor_q"],
        panels=[
            {
                "title": "Encode (8 blocks + 1 repair/block)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            "raptor_q": case_us(s, "object_8x100_t1024/encode/raptor_q"),
                            "cberner_owned": case_us(s, "object_8x100_t1024/encode/cberner"),
                            "graptor_q": case_us(s, "object_8x100_t1024/encode/graptor_q"),
                        },
                    }
                    for h, s in hosts
                ],
            },
            {
                "title": "Decode (5% erasure per block)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            "raptor_q": case_us(s, "object_8x100_t1024/decode_5pct/raptor_q"),
                            "cberner_owned": case_us(s, "object_8x100_t1024/decode_5pct/cberner_owned"),
                            "graptor_q": case_us(s, "object_8x100_t1024/decode_5pct/graptor_q"),
                        },
                    }
                    for h, s in hosts
                ],
            },
        ],
    )

    return charts


def render_markdown(data: dict) -> str:
    by_id = {s["id"]: s for s in data["sessions"]}
    s_alder = by_id["alder-lake-v3-gfni-crypto"]
    s_tiger = by_id["tiger-lake-v4x"]
    s_tiger_v3 = by_id["tiger-lake-v3-matched"]

    rev = data["library_commit"][:7]
    deps = data["dependencies"]

    out: list[str] = []
    out.append("# Benchmarks")
    out.append("")
    out.append("## How to Read These Results")
    out.append("")
    out.append(
        f"- Host order in every paired cell: `{s_alder['short_host']} / {s_tiger['short_host']}` (`-` means not measured)."
    )
    out.append(
        "- Main tables report each host's native best tier: `v3_gfni_crypto` (default features) on the "
        f"{s_alder['short_host']} and `v4x` (`--features simd512`) on the {s_tiger['short_host']}. "
        f"The matched-tier table isolates `simd512` on the {s_tiger['short_host']} within one session."
    )
    out.append(
        "- Direction: lower latency (`µs`, `ms`, `ns/symbol`) is better; higher throughput (`GiB/s`) is better. "
        "Units appear in column headers only."
    )
    out.append(
        "- Criterion tables report medians (`median.point_estimate`); 95% confidence intervals, sample spreads, "
        "per-pattern distributions, and raw metadata live in [benchmarks/sessions.json](benchmarks/sessions.json)."
    )
    out.append(
        "- Control axes separated explicitly below: "
        "(1) **plan handling** — cold solve vs explicit pre-built plan (`EncodingPlan::new` / `SourceBlockEncodingPlan::generate`) vs process-global LRU cache; "
        "(2) **repair output footprint** — buffered (`64 × T`, matching Go baselines), streaming (reused `1 × T` buffer), and owned (64 fresh `Vec<u8>` packets, matching `cberner/raptorq`); "
        "(3) **decode input ownership & layout** — borrowed contiguous, borrowed scattered (`Vec<(u32, Vec<u8>)>`), owned packet handoff (input cloning excluded via Criterion `BatchSize::PerIteration`), and cloned-in-timer."
    )
    out.append(
        "- Geometry & byte accounting: single-block cases cover `K` source symbols of `T` bytes (`K × T` payload bytes); "
        "steady-state repair emits 64 consecutive repair symbols at `K = 1,000` (`64 × T` bytes); "
        "multi-block object cases encode/decode `Z = 8` blocks of `K = 100`, `T = 1,024 B` (`F = 819,200` bytes). "
        "`GiB/s` uses binary gigabytes (`1,073,741,824 B`)."
    )
    out.append("")

    # Hosts & Provenance
    out.append("## Hosts & Provenance")
    out.append("")
    out.append(
        "| Host | Microarchitecture | Native Tier | Build | OS | Rust | Revision |"
    )
    out.append("| --- | --- | --- | --- | --- | --- | --- |")
    for s in (s_alder, s_tiger):
        rust_short = s["rustc"].split()[1]
        build_fmt = f"`{s['build']}`" if s["build"].startswith("--") else s["build"]
        out.append(
            f"| {s['host']} | {s['microarchitecture']} | `{s['tier']}` | {build_fmt} | {s['os']} | `{rust_short}` | `{rev}` |"
        )
    out.append("")
    go_short = s_alder["go"].split()[2].removeprefix("go").split("-")[0]
    out.append("| Setting | Value |")
    out.append("| --- | --- |")
    out.append(
        f"| Execution | One pinned isolated core (`ETALE_CORE={s_alder['pinned_core']}` / `{s_tiger['pinned_core']}`), "
        "exclusive target CPU lock, ASLR disabled (`setarch x86_64 -R`) |"
    )
    out.append("| Profile | `[profile.bench]` / `[profile.release]`: thin LTO, `codegen-units = 1` |")
    out.append(
        "| Tier evidence | `tests/backend.rs` with `RAPTOR_Q_REQUIRE_TIER` passed for `v3_gfni_crypto` on both hosts and `v4x` (`--all-features`) on the i5-1135G7 |"
    )
    out.append(
        "| Aggregation | Criterion `median.point_estimate` per case (30 samples for `K <= 1,000`, 10 for `K = 56,403`, 40 for repair batches, 25 for objects); each host from one session |"
    )
    out.append(
        f"| Core dependencies | `fgf` {deps['fgf']}, `gfm` {deps['gfm']}, `wchannel` {deps['wchannel']}, `criterion` {deps['criterion']} |"
    )
    out.append(
        f"| Benchmarked codecs | `raptor-q` (Rust, MIT, `{rev}`); `cberner/raptorq` (`raptorq 2.0.2`, Rust, Apache-2.0); "
        f"`mstephenholl/graptor-q` (`v0.2.2`, Go `{go_short}`, MIT, static c-archive); "
        f"`xssnick/raptorq` (`v1.6.0`, Go `{go_short}`, MIT, static c-archive) |"
    )
    out.append("")

    # Table 1: Standalone Encoding-Plan Construction
    out.append("## Standalone Encoding-Plan Construction")
    out.append("")
    out.append(
        "Direct construction of the symbol-size-independent encoding schedule (`EncodingPlan::new(K)` vs "
        "`raptorq::SourceBlockEncodingPlan::generate(K)`). `graptor-q` and `xssnick/raptorq` do not export a standalone plan constructor (`-`)."
    )
    out.append("")
    out.append(
        "| `K` | Unit | `raptor-q` | `cberner/raptorq` | `graptor-q` | `xssnick/raptorq` |"
    )
    out.append("| ---: | --- | ---: | ---: | ---: | ---: |")
    for k, unit, scale in (
        (10, "µs", 1_000.0),
        (100, "µs", 1_000.0),
        (1000, "µs", 1_000.0),
        (56403, "ms", 1_000_000.0),
    ):
        rq = fmt_pair(
            None if case_ns(s_alder, f"plan_build/raptor_q/{k}") is None else case_ns(s_alder, f"plan_build/raptor_q/{k}") / scale,
            None if case_ns(s_tiger, f"plan_build/raptor_q/{k}") is None else case_ns(s_tiger, f"plan_build/raptor_q/{k}") / scale,
        )
        cb = fmt_pair(
            None if case_ns(s_alder, f"plan_build/cberner/{k}") is None else case_ns(s_alder, f"plan_build/cberner/{k}") / scale,
            None if case_ns(s_tiger, f"plan_build/cberner/{k}") is None else case_ns(s_tiger, f"plan_build/cberner/{k}") / scale,
        )
        out.append(f"| {k:,} | `{unit}` | {rq} | {cb} | - / - | - / - |")
    out.append("")

    # Table 2: Single-Block Encode (K <= 1000)
    out.append("## Single-Block Encode: Prepare + First Repair (`K = 10..1,000`)")
    out.append("")
    out.append(
        "Construct a single-block encoder over `K × T` bytes and emit repair symbol `ESI = K`. "
        "`explicit plan` passes a pre-built plan directly (`SourceBlockEncoder::with_plan` vs `SourceBlockEncoder::with_encoding_plan`), "
        "removing global cache lookup overhead; `cached` exercises `cberner/raptorq` and `graptor-q`'s process-global LRU plan caches."
    )
    out.append("")
    out.append(
        "| Symbol Size (`B`) | `K` | `raptor-q` cold (`µs`) | `raptor-q` explicit plan (`µs`) | `cberner/raptorq` cold (`µs`) | `cberner/raptorq` explicit plan (`µs`) | `cberner/raptorq` cached (`µs`) | `graptor-q` cold (`µs`) | `graptor-q` cached (`µs`) | `xssnick/raptorq` (`µs`) |"
    )
    out.append("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for grp, t in (("prepare_t64", 64), ("prepare_t1024", 1024)):
        for k in (10, 100, 1000):
            cols = [
                fmt_pair(case_us(s_alder, f"{grp}/{imp}/{k}"), case_us(s_tiger, f"{grp}/{imp}/{k}"))
                for imp in (
                    "raptor_q",
                    "raptor_q_explicit_plan",
                    "cberner_cold",
                    "cberner_explicit_plan",
                    "cberner_cached",
                    "graptor_q_cold",
                    "graptor_q_cached",
                    "xssnick",
                )
            ]
            out.append(f"| {t:,} | {k:,} | " + " | ".join(cols) + " |")
    out.append("")

    # Table 3: Steady-State Repair Generation
    out.append("## Steady-State Repair Generation (`K = 1,000`, 64-Symbol Batch)")
    out.append("")
    out.append(
        "Emit 64 consecutive repair symbols from an already-prepared encoder at `K = 1,000`. "
        "`raptor-q` **buffered** writes all 64 symbols into a preallocated `64 × T` buffer (matching `graptor-q` and `xssnick/raptorq`); "
        "**streaming** reuses a single `T`-byte scratch buffer; "
        "**owned** allocates 64 independent `Vec<u8>` buffers per batch (matching `cberner/raptorq`'s `repair_packets`)."
    )
    out.append("")
    out.append(
        "| Symbol Size (`B`) | Metric | `raptor-q` buffered | `raptor-q` streaming | `raptor-q` owned | `cberner/raptorq` | `graptor-q` | `xssnick/raptorq` |"
    )
    out.append("| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for t in (64, 1024):
        imps = (
            "raptor_q_buffered",
            "raptor_q_streaming",
            "raptor_q_owned",
            "cberner",
            "graptor_q",
            "xssnick",
        )
        lat_cols = [
            fmt_pair(
                None if case_ns(s_alder, f"repair_batch64/{imp}/{t}") is None else case_ns(s_alder, f"repair_batch64/{imp}/{t}") / 64.0,
                None if case_ns(s_tiger, f"repair_batch64/{imp}/{t}") is None else case_ns(s_tiger, f"repair_batch64/{imp}/{t}") / 64.0,
            )
            for imp in imps
        ]
        tp_cols = [
            fmt_pair(
                case_gib_s(s_alder, f"repair_batch64/{imp}/{t}"),
                case_gib_s(s_tiger, f"repair_batch64/{imp}/{t}"),
            )
            for imp in imps
        ]
        out.append(f"| {t:,} | Latency (`ns/symbol`) | " + " | ".join(lat_cols) + " |")
        out.append(f"| {t:,} | Throughput (`GiB/s`) | " + " | ".join(tp_cols) + " |")
    out.append("")
    out.append("![Steady-state repair throughput](benchmarks/charts/repair_throughput.svg)")
    out.append("")

    # Table 4: Lossless Systematic Decode (0% Loss)
    out.append("## Single-Block Lossless Decode (0% Loss, `T = 1,024 B`)")
    out.append("")
    out.append(
        "Ingest all `K` source symbols (`ESI = 0..K`) and recover the complete source block with zero erasures. "
        "`raptor-q` **scattered** reads from `K` separately heap-allocated `Vec<u8>` buffers matching `cberner/raptorq`'s packet layout; "
        "`cberner/raptorq` **owned** excludes packet cloning from timing via Criterion `BatchSize::PerIteration`, whereas **cloned** includes `.cloned()` inside the timer."
    )
    out.append("")
    out.append(
        "| `K` | Metric | `raptor-q` contiguous | `raptor-q` scattered | `cberner/raptorq` owned | `cberner/raptorq` cloned | `graptor-q` | `xssnick/raptorq` |"
    )
    out.append("| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for k in (100, 1000):
        imps = (
            "raptor_q",
            "raptor_q_scattered",
            "cberner_owned",
            "cberner_cloned",
            "graptor_q",
            "xssnick",
        )
        lat_cols = [
            fmt_pair(
                case_us(s_alder, f"decode_0pct_t1024/{imp}/{k}"),
                case_us(s_tiger, f"decode_0pct_t1024/{imp}/{k}"),
            )
            for imp in imps
        ]
        tp_cols = [
            fmt_pair(
                case_gib_s(s_alder, f"decode_0pct_t1024/{imp}/{k}"),
                case_gib_s(s_tiger, f"decode_0pct_t1024/{imp}/{k}"),
            )
            for imp in imps
        ]
        out.append(f"| {k:,} | Latency (`µs`) | " + " | ".join(lat_cols) + " |")
        out.append(f"| {k:,} | Throughput (`GiB/s`) | " + " | ".join(tp_cols) + " |")
    out.append("")
    out.append("![Lossless decode throughput](benchmarks/charts/lossless_decode.svg)")
    out.append("")

    # Table 5: Lossy Decode — Uniform Fixed-Weight Erasures (5% nominal)
    out.append("## Single-Block Lossy Decode — Uniform Fixed-Weight Erasures (5% nominal, `K = 10..1,000`)")
    out.append("")
    out.append(
        "Drop `max(1, floor(K / 20))` source symbols via uniform fixed-weight sampling without replacement (`wchannel` deterministic CRN RNG), "
        "feed the surviving source symbols plus repair symbols (`lost + 2` available), and recover the full source block. "
        "`cberner/raptorq` **owned** transfers pre-cloned packets via `BatchSize::PerIteration`; **cloned** clones packets inside the timer."
    )
    out.append("")
    out.append(
        "| Symbol Size (`B`) | `K` | `raptor-q` (`µs`) | `cberner/raptorq` owned (`µs`) | `cberner/raptorq` cloned (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |"
    )
    out.append("| ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for grp, t, ks in (
        ("decode_5pct_t64", 64, (10, 100, 1000)),
        ("decode_5pct_t1024", 1024, (100, 1000)),
    ):
        for k in ks:
            cols = [
                fmt_pair(
                    case_us(s_alder, f"{grp}/{imp}/{k}"),
                    case_us(s_tiger, f"{grp}/{imp}/{k}"),
                )
                for imp in ("raptor_q", "cberner_owned", "cberner_cloned", "graptor_q", "xssnick")
            ]
            out.append(f"| {t:,} | {k:,} | " + " | ".join(cols) + " |")
    out.append("")
    out.append("![5% erasure decode latency](benchmarks/charts/decode_5pct.svg)")
    out.append("")

    # Table 6: Multi-Pattern Decode Distribution
    out.append("## Multi-Pattern Decode Distribution (Uniform Fixed-Weight Erasures, 5% nominal)")
    out.append("")
    out.append(
        "Across-pattern latency distribution (`p50`, `p95`, worst-case `max`) over independent deterministic `wchannel` fixed-weight erasure patterns "
        "(`K = 10` covers all 10 single-symbol erasures; `K = 100` uses 128 patterns; `K = 1,000` uses 64; `K = 56,403` uses 16; "
        "`8 × 100 × 1,024 B` uses 32 independent multi-block objects). "
        "Every implementation received the exact same pattern sequence (`lost + 2` repairs per block), with `cberner/raptorq` packet cloning excluded from timing. "
        "All measured implementations achieved **100% decoding success** across every pattern (`442/442` total across single- and multi-block sweeps; `394/394` for `xssnick/raptorq`)."
    )
    out.append("")
    out.append(
        "| Workload | Patterns | Stat | Unit | `raptor-q` | `cberner/raptorq` owned | `graptor-q` | `xssnick/raptorq` |"
    )
    out.append("| --- | ---: | --- | --- | ---: | ---: | ---: | ---: |")
    sweep_specs = [
        ("k10_t64", "`K = 10, T = 64 B` (exhaustive 1 lost)", "µs", 1_000.0),
        ("k100_t64", "`K = 100, T = 64 B` (5 lost)", "µs", 1_000.0),
        ("k100_t1024", "`K = 100, T = 1,024 B` (5 lost)", "µs", 1_000.0),
        ("k1000_t64", "`K = 1,000, T = 64 B` (50 lost)", "µs", 1_000.0),
        ("k1000_t1024", "`K = 1,000, T = 1,024 B` (50 lost)", "µs", 1_000.0),
        ("k56403_t64", "`K = 56,403, T = 64 B` (2,820 lost)", "ms", 1_000_000.0),
        ("object_8x100_t1024", "Object `8 × 100 × 1,024 B` (5 lost/blk)", "µs", 1_000.0),
    ]
    sw_a = s_alder["pattern_sweep"]
    sw_t = s_tiger["pattern_sweep"]
    for skey, slabel, unit, scale in sweep_specs:
        n_pat = sw_a[skey]["patterns"]
        for stat_key, stat_label in (("p50_ns", "p50"), ("p95_ns", "p95"), ("max_ns", "max")):
            cols = []
            for imp in ("raptor_q", "cberner_owned", "graptor_q", "xssnick"):
                ea = sw_a[skey]["results"].get(imp)
                et = sw_t[skey]["results"].get(imp)
                va = None if ea is None else float(ea[stat_key]) / scale
                vt = None if et is None else float(et[stat_key]) / scale
                cols.append(fmt_pair(va, vt))
            out.append(
                f"| {slabel} | {n_pat} | {stat_label} | `{unit}` | " + " | ".join(cols) + " |"
            )
    out.append("")

    # Table 7: Maximum RFC Block Size (K = 56,403)
    out.append("## Maximum RFC Block Size (`K = 56,403`, `T = 64 B`, 3.44 MiB)")
    out.append("")
    out.append("`xssnick/raptorq` is omitted (`-`) at `K = 56,403`.")
    out.append("")
    out.append(
        "| Operation | `raptor-q` cold (`ms`) | `raptor-q` explicit plan (`ms`) | `cberner/raptorq` cold / owned (`ms`) | `cberner/raptorq` explicit / cloned (`ms`) | `cberner/raptorq` cached (`ms`) | `graptor-q` cold (`ms`) | `graptor-q` cached (`ms`) |"
    )
    out.append("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    prep_cols = [
        fmt_pair(
            case_ms(s_alder, f"prepare_t64/{imp}/56403"),
            case_ms(s_tiger, f"prepare_t64/{imp}/56403"),
        )
        for imp in (
            "raptor_q",
            "raptor_q_explicit_plan",
            "cberner_cold",
            "cberner_explicit_plan",
            "cberner_cached",
            "graptor_q_cold",
            "graptor_q_cached",
        )
    ]
    out.append("| Prepare + first repair | " + " | ".join(prep_cols) + " |")
    dec_cols = [
        fmt_pair(
            case_ms(s_alder, "decode_5pct_t64/raptor_q/56403"),
            case_ms(s_tiger, "decode_5pct_t64/raptor_q/56403"),
        ),
        "- / -",
        fmt_pair(
            case_ms(s_alder, "decode_5pct_t64/cberner_owned/56403"),
            case_ms(s_tiger, "decode_5pct_t64/cberner_owned/56403"),
        ),
        fmt_pair(
            case_ms(s_alder, "decode_5pct_t64/cberner_cloned/56403"),
            case_ms(s_tiger, "decode_5pct_t64/cberner_cloned/56403"),
        ),
        "- / -",
        fmt_pair(
            case_ms(s_alder, "decode_5pct_t64/graptor_q/56403"),
            case_ms(s_tiger, "decode_5pct_t64/graptor_q/56403"),
        ),
        "- / -",
    ]
    out.append("| Decode (5% fixed-weight, 2,820 lost) | " + " | ".join(dec_cols) + " |")
    out.append("")

    # Table 8: Multi-Block Object Codec
    out.append("## Multi-Block Object Codec (`Z = 8`, `K = 100`, `T = 1,024 B`, `F = 800 KiB`)")
    out.append("")
    out.append(
        "All three object encoders amortize one freshly constructed plan across the eight equal-sized blocks within that object: "
        "`raptor-q` (`ObjectEncoder`) compiles one `EncodingPlan` per distinct `K'`; "
        "`cberner/raptorq` (`Encoder::new`) generates one local `SourceBlockEncodingPlan` and reuses it across consecutive equal-`K` blocks (not a process-global cache); "
        "`graptor-q` uses a fresh per-object `PlanCache`. "
        "`raptor-q` writes all 8 repair symbols into a preallocated `8 × 1,024 B` buffer matching `graptor-q`. "
        "`xssnick/raptorq` exposes a single-block API only (`-`)."
    )
    out.append("")
    out.append(
        "| Operation | `raptor-q` (`µs`) | `cberner/raptorq` owned (`µs`) | `cberner/raptorq` cloned (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |"
    )
    out.append("| --- | ---: | ---: | ---: | ---: | ---: |")
    out.append(
        "| Encode (8 blocks + 1 repair/block) | "
        + " | ".join([
            fmt_pair(case_us(s_alder, "object_8x100_t1024/encode/raptor_q"), case_us(s_tiger, "object_8x100_t1024/encode/raptor_q")),
            fmt_pair(case_us(s_alder, "object_8x100_t1024/encode/cberner"), case_us(s_tiger, "object_8x100_t1024/encode/cberner")),
            "- / -",
            fmt_pair(case_us(s_alder, "object_8x100_t1024/encode/graptor_q"), case_us(s_tiger, "object_8x100_t1024/encode/graptor_q")),
            "- / -",
        ])
        + " |"
    )
    out.append(
        "| Decode (5% erasure per block) | "
        + " | ".join([
            fmt_pair(case_us(s_alder, "object_8x100_t1024/decode_5pct/raptor_q"), case_us(s_tiger, "object_8x100_t1024/decode_5pct/raptor_q")),
            fmt_pair(case_us(s_alder, "object_8x100_t1024/decode_5pct/cberner_owned"), case_us(s_tiger, "object_8x100_t1024/decode_5pct/cberner_owned")),
            fmt_pair(case_us(s_alder, "object_8x100_t1024/decode_5pct/cberner_cloned"), case_us(s_tiger, "object_8x100_t1024/decode_5pct/cberner_cloned")),
            fmt_pair(case_us(s_alder, "object_8x100_t1024/decode_5pct/graptor_q"), case_us(s_tiger, "object_8x100_t1024/decode_5pct/graptor_q")),
            "- / -",
        ])
        + " |"
    )
    out.append("")
    out.append("![Multi-block object codec latency](benchmarks/charts/object_codec.svg)")
    out.append("")

    # Table 9: Reference MTU Geometry (T = 1,280 B) & Upstream Cross-Check
    out.append("## Reference MTU Geometry (`T = 1,280 B`) & Unmodified Upstream Cross-Check")
    out.append("")
    out.append(
        "Matches upstream `cberner/raptorq 2.0.2`'s `T = 1,280 B` `roundtrip_benchmark` geometry: single-block encode (cold, explicit plan, cached) "
        "and 100% repair-only decode (`K + 4` repair symbols starting at `ESI = K`)."
    )
    out.append("")
    out.append(
        "| `K` | `raptor-q` cold (`µs`) | `raptor-q` explicit plan (`µs`) | `cberner/raptorq` cold (`µs`) | `cberner/raptorq` explicit plan (`µs`) | `cberner/raptorq` cached (`µs`) | `graptor-q` cold (`µs`) | `graptor-q` cached (`µs`) | `xssnick/raptorq` (`µs`) |"
    )
    out.append("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for k in (10, 100, 1000):
        cols = [
            fmt_pair(
                case_us(s_alder, f"t1280_encode/{imp}/{k}"),
                case_us(s_tiger, f"t1280_encode/{imp}/{k}"),
            )
            for imp in (
                "raptor_q",
                "raptor_q_explicit_plan",
                "cberner_cold",
                "cberner_explicit_plan",
                "cberner_cached",
                "graptor_q_cold",
                "graptor_q_cached",
                "xssnick",
            )
        ]
        out.append(f"| {k:,} | " + " | ".join(cols) + " |")
    out.append("")
    out.append(
        "| Repair-only decode (`K + 4` repairs) | `raptor-q` (`µs`) | `cberner/raptorq` owned (`µs`) | `cberner/raptorq` cloned (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |"
    )
    out.append("| ---: | ---: | ---: | ---: | ---: | ---: |")
    for k in (10, 100, 1000):
        cols = [
            fmt_pair(
                case_us(s_alder, f"t1280_decode_repair_only/{imp}/{k}"),
                case_us(s_tiger, f"t1280_decode_repair_only/{imp}/{k}"),
            )
            for imp in ("raptor_q", "cberner_owned", "cberner_cloned", "graptor_q", "xssnick")
        ]
        out.append(f"| `K = {k:,}` | " + " | ".join(cols) + " |")
    out.append("")
    out.append(
        "Unmodified upstream `raptorq 2.0.2` (`cargo bench --features benchmarking --bench roundtrip_benchmark`, upstream default Cargo profile without thin LTO / `codegen-units = 1`), "
        "run on the same pinned cores in the same sessions:"
    )
    out.append("")
    out.append(
        "| Upstream `roundtrip_benchmark` case (`T = 1,280 B`) | Upstream `raptorq 2.0.2` (`µs`) | This harness `cberner/raptorq` (`µs`) |"
    )
    out.append("| --- | ---: | ---: |")
    up_a = s_alder["upstream_raptorq_t1280"]
    up_t = s_tiger["upstream_raptorq_t1280"]
    for up_key, label, h_key in (
        ("encode/with_plan/10", "`encode/with_plan`, `K = 10`", "t1280_encode/cberner_explicit_plan/10"),
        ("encode/with_plan/100", "`encode/with_plan`, `K = 100`", "t1280_encode/cberner_explicit_plan/100"),
        ("encode/with_plan/1000", "`encode/with_plan`, `K = 1,000`", "t1280_encode/cberner_explicit_plan/1000"),
        ("encode/cached_plan/10", "`encode/cached_plan`, `K = 10`", "t1280_encode/cberner_cached/10"),
        ("encode/cached_plan/100", "`encode/cached_plan`, `K = 100`", "t1280_encode/cberner_cached/100"),
        ("encode/cached_plan/1000", "`encode/cached_plan`, `K = 1,000`", "t1280_encode/cberner_cached/1000"),
        ("decode/repair_only/10", "`decode/repair_only`, `K = 10`", "t1280_decode_repair_only/cberner_cloned/10"),
        ("decode/repair_only/100", "`decode/repair_only`, `K = 100`", "t1280_decode_repair_only/cberner_cloned/100"),
        ("decode/repair_only/1000", "`decode/repair_only`, `K = 1,000`", "t1280_decode_repair_only/cberner_cloned/1000"),
    ):
        u_pair = fmt_pair(
            None if up_key not in up_a else up_a[up_key]["median_ns"] / 1_000.0,
            None if up_key not in up_t else up_t[up_key]["median_ns"] / 1_000.0,
        )
        h_pair = fmt_pair(case_us(s_alder, h_key), case_us(s_tiger, h_key))
        out.append(f"| {label} | {u_pair} | {h_pair} |")
    out.append("")

    # Table 10: Per-Operation Heap Allocations
    out.append("## Per-Operation Heap Allocations")
    out.append("")
    out.append(
        "Exact per-operation heap allocation counts and total allocated bytes measured by `benchmarks/native/src/bin/alloc_profile.rs` "
        "after one warm-up call. Rust implementations (`raptor-q`, `cberner/raptorq`) are counted via a thread-local `#[global_allocator]` "
        "wrapping `std::alloc::System` (`alloc` + `alloc_zeroed` + `realloc`); Go implementations (`graptor-q`, `xssnick/raptorq`) are sampled via "
        "`runtime.ReadMemStats` (`Mallocs` and `TotalAlloc`). Values shown from the `i7-12700K` run (identical Rust counts on `i5-1135G7`; both hosts recorded in [benchmarks/sessions.json](benchmarks/sessions.json))."
    )
    out.append("")
    ap = s_alder["alloc_profile"]
    out.append(
        "| Operation | `raptor-q` | `cberner/raptorq` | `graptor-q` (Go) | `xssnick/raptorq` (Go) |"
    )
    out.append("| --- | ---: | ---: | ---: | ---: |")
    alloc_rows = [
        ("Plan build `K = 100`", ap["plan_build/100"].get("raptor_q"), ap["plan_build/100"].get("cberner"), None, None),
        ("Plan build `K = 1,000`", ap["plan_build/1000"].get("raptor_q"), ap["plan_build/1000"].get("cberner"), None, None),
        ("Plan build `K = 56,403`", ap["plan_build/56403"].get("raptor_q"), ap["plan_build/56403"].get("cberner"), None, None),
        ("Prepare cold `K = 100, T = 64 B`", ap["prepare_cold/k100_t64"].get("raptor_q"), ap["prepare_cold/k100_t64"].get("cberner_cold"), ap["prepare_cold/k100_t64"].get("graptor_q_cold"), ap["prepare_cold/k100_t64"].get("xssnick")),
        ("Prepare cold `K = 1,000, T = 1,024 B`", ap["prepare_cold/k1000_t1024"].get("raptor_q"), ap["prepare_cold/k1000_t1024"].get("cberner_cold"), ap["prepare_cold/k1000_t1024"].get("graptor_q_cold"), ap["prepare_cold/k1000_t1024"].get("xssnick")),
        ("Prepare cold `K = 56,403, T = 64 B`", ap["prepare_cold/k56403_t64"].get("raptor_q"), ap["prepare_cold/k56403_t64"].get("cberner_cold"), ap["prepare_cold/k56403_t64"].get("graptor_q_cold"), None),
        ("Prepare explicit plan / cached `K = 100, T = 64 B`", ap["prepare_plan/k100_t64"].get("raptor_q_explicit_plan"), ap["prepare_plan/k100_t64"].get("cberner_explicit_plan"), ap["prepare_plan/k100_t64"].get("graptor_q_cached"), None),
        ("Prepare explicit plan / cached `K = 1,000, T = 1,024 B`", ap["prepare_plan/k1000_t1024"].get("raptor_q_explicit_plan"), ap["prepare_plan/k1000_t1024"].get("cberner_explicit_plan"), ap["prepare_plan/k1000_t1024"].get("graptor_q_cached"), None),
        ("Prepare explicit plan / cached `K = 56,403, T = 64 B`", ap["prepare_plan/k56403_t64"].get("raptor_q_explicit_plan"), ap["prepare_plan/k56403_t64"].get("cberner_explicit_plan"), ap["prepare_plan/k56403_t64"].get("graptor_q_cached"), None),
        ("Repair 64× `T = 64 B` (buffered / streaming / Go)", ap["repair_batch64/64"].get("raptor_q_buffered"), None, ap["repair_batch64/64"].get("graptor_q"), ap["repair_batch64/64"].get("xssnick")),
        ("Repair 64× `T = 64 B` (owned packets)", ap["repair_batch64/64"].get("raptor_q_owned"), ap["repair_batch64/64"].get("cberner"), None, None),
        ("Repair 64× `T = 1,024 B` (buffered / streaming / Go)", ap["repair_batch64/1024"].get("raptor_q_buffered"), None, ap["repair_batch64/1024"].get("graptor_q"), ap["repair_batch64/1024"].get("xssnick")),
        ("Repair 64× `T = 1,024 B` (owned packets)", ap["repair_batch64/1024"].get("raptor_q_owned"), ap["repair_batch64/1024"].get("cberner"), None, None),
        ("0% decode `K = 100, T = 1,024 B` (owned handoff)", ap["decode_0pct/k100_t1024"].get("raptor_q"), ap["decode_0pct/k100_t1024"].get("cberner_owned"), ap["decode_0pct/k100_t1024"].get("graptor_q"), ap["decode_0pct/k100_t1024"].get("xssnick")),
        ("0% decode `K = 1,000, T = 1,024 B` (owned handoff)", ap["decode_0pct/k1000_t1024"].get("raptor_q"), ap["decode_0pct/k1000_t1024"].get("cberner_owned"), ap["decode_0pct/k1000_t1024"].get("graptor_q"), ap["decode_0pct/k1000_t1024"].get("xssnick")),
        ("0% decode `K = 1,000, T = 1,024 B` (`cberner` cloned)", None, ap["decode_0pct/k1000_t1024"].get("cberner_cloned"), None, None),
        ("5% decode `K = 100, T = 64 B` (owned handoff)", ap["decode_5pct/k100_t64"].get("raptor_q"), ap["decode_5pct/k100_t64"].get("cberner_owned"), ap["decode_5pct/k100_t64"].get("graptor_q"), ap["decode_5pct/k100_t64"].get("xssnick")),
        ("5% decode `K = 1,000, T = 1,024 B` (owned handoff)", ap["decode_5pct/k1000_t1024"].get("raptor_q"), ap["decode_5pct/k1000_t1024"].get("cberner_owned"), ap["decode_5pct/k1000_t1024"].get("graptor_q"), ap["decode_5pct/k1000_t1024"].get("xssnick")),
        ("5% decode `K = 56,403, T = 64 B` (owned handoff)", ap["decode_5pct/k56403_t64"].get("raptor_q"), ap["decode_5pct/k56403_t64"].get("cberner_owned"), ap["decode_5pct/k56403_t64"].get("graptor_q"), None),
        ("Object encode `8 × 100 × 1,024 B`", ap["object_8x100_t1024/encode"].get("raptor_q"), ap["object_8x100_t1024/encode"].get("cberner"), ap["object_8x100_t1024/encode"].get("graptor_q"), None),
        ("Object 5% decode `8 × 100 × 1,024 B` (owned handoff)", ap["object_8x100_t1024/decode_5pct"].get("raptor_q"), ap["object_8x100_t1024/decode_5pct"].get("cberner_owned"), ap["object_8x100_t1024/decode_5pct"].get("graptor_q"), None),
    ]
    for label, rq_e, cb_e, gq_e, xs_e in alloc_rows:
        out.append(
            f"| {label} | {fmt_alloc(rq_e)} | {fmt_alloc(cb_e)} | {fmt_alloc(gq_e)} | {fmt_alloc(xs_e)} |"
        )
    out.append("")

    # Table 11: Matched tiers on i5-1135G7: simd512
    out.append("## Matched Tiers on the i5-1135G7: `simd512`")
    out.append("")
    out.append(
        "Same session, same host (`Intel Core i5-1135G7`, `ETALE_CORE=3`). "
        "`v3_gfni_crypto` is the default feature build; `v4x` enables `--features simd512`. "
        "Competitor comparisons use matched control arms (`cberner_explicit_plan` for explicit-plan prepare, `cberner_owned` for decode, buffered repair against Go and owned repair against `cberner/raptorq`)."
    )
    out.append("")
    out.append(
        "| Workload | Unit | `raptor-q`, `v3_gfni_crypto` | `raptor-q`, `v4x` | Fastest competitor |"
    )
    out.append("| --- | --- | ---: | ---: | ---: |")

    matched_specs = [
        (
            "Plan build `K = 1,000`",
            "µs",
            1_000.0,
            "plan_build/raptor_q/1000",
            [("`cberner/raptorq`", "plan_build/cberner/1000")],
        ),
        (
            "Prepare (cold) `K = 100, T = 64 B`",
            "µs",
            1_000.0,
            "prepare_t64/raptor_q/100",
            [
                ("`cberner/raptorq` cold", "prepare_t64/cberner_cold/100"),
                ("`graptor-q` cold", "prepare_t64/graptor_q_cold/100"),
                ("`xssnick/raptorq`", "prepare_t64/xssnick/100"),
            ],
        ),
        (
            "Prepare (explicit plan) `K = 100, T = 64 B`",
            "µs",
            1_000.0,
            "prepare_t64/raptor_q_explicit_plan/100",
            [
                ("`cberner/raptorq` explicit", "prepare_t64/cberner_explicit_plan/100"),
                ("`graptor-q` cached", "prepare_t64/graptor_q_cached/100"),
            ],
        ),
        (
            "Prepare (cold) `K = 1,000, T = 64 B`",
            "µs",
            1_000.0,
            "prepare_t64/raptor_q/1000",
            [
                ("`cberner/raptorq` cold", "prepare_t64/cberner_cold/1000"),
                ("`graptor-q` cold", "prepare_t64/graptor_q_cold/1000"),
                ("`xssnick/raptorq`", "prepare_t64/xssnick/1000"),
            ],
        ),
        (
            "Prepare (explicit plan) `K = 1,000, T = 64 B`",
            "µs",
            1_000.0,
            "prepare_t64/raptor_q_explicit_plan/1000",
            [
                ("`cberner/raptorq` explicit", "prepare_t64/cberner_explicit_plan/1000"),
                ("`graptor-q` cached", "prepare_t64/graptor_q_cached/1000"),
            ],
        ),
        (
            "Prepare (cold) `K = 56,403, T = 64 B`",
            "ms",
            1_000_000.0,
            "prepare_t64/raptor_q/56403",
            [
                ("`cberner/raptorq` cold", "prepare_t64/cberner_cold/56403"),
                ("`graptor-q` cold", "prepare_t64/graptor_q_cold/56403"),
            ],
        ),
        (
            "Prepare (explicit plan) `K = 56,403, T = 64 B`",
            "ms",
            1_000_000.0,
            "prepare_t64/raptor_q_explicit_plan/56403",
            [
                ("`cberner/raptorq` explicit", "prepare_t64/cberner_explicit_plan/56403"),
                ("`graptor-q` cached", "prepare_t64/graptor_q_cached/56403"),
            ],
        ),
        (
            "Prepare (cold) `K = 1,000, T = 1,024 B`",
            "µs",
            1_000.0,
            "prepare_t1024/raptor_q/1000",
            [
                ("`cberner/raptorq` cold", "prepare_t1024/cberner_cold/1000"),
                ("`graptor-q` cold", "prepare_t1024/graptor_q_cold/1000"),
                ("`xssnick/raptorq`", "prepare_t1024/xssnick/1000"),
            ],
        ),
        (
            "Prepare (explicit plan) `K = 1,000, T = 1,024 B`",
            "µs",
            1_000.0,
            "prepare_t1024/raptor_q_explicit_plan/1000",
            [
                ("`cberner/raptorq` explicit", "prepare_t1024/cberner_explicit_plan/1000"),
                ("`graptor-q` cached", "prepare_t1024/graptor_q_cached/1000"),
            ],
        ),
        (
            "Repair buffered `K = 1,000, T = 64 B`",
            "ns/symbol",
            64.0,
            "repair_batch64/raptor_q_buffered/64",
            [
                ("`graptor-q`", "repair_batch64/graptor_q/64"),
                ("`xssnick/raptorq`", "repair_batch64/xssnick/64"),
            ],
        ),
        (
            "Repair owned `K = 1,000, T = 64 B`",
            "ns/symbol",
            64.0,
            "repair_batch64/raptor_q_owned/64",
            [("`cberner/raptorq`", "repair_batch64/cberner/64")],
        ),
        (
            "Repair buffered `K = 1,000, T = 1,024 B`",
            "ns/symbol",
            64.0,
            "repair_batch64/raptor_q_buffered/1024",
            [
                ("`graptor-q`", "repair_batch64/graptor_q/1024"),
                ("`xssnick/raptorq`", "repair_batch64/xssnick/1024"),
            ],
        ),
        (
            "Repair owned `K = 1,000, T = 1,024 B`",
            "ns/symbol",
            64.0,
            "repair_batch64/raptor_q_owned/1024",
            [("`cberner/raptorq`", "repair_batch64/cberner/1024")],
        ),
        (
            "0% decode scattered `K = 1,000, T = 1,024 B`",
            "µs",
            1_000.0,
            "decode_0pct_t1024/raptor_q_scattered/1000",
            [
                ("`cberner/raptorq` owned", "decode_0pct_t1024/cberner_owned/1000"),
                ("`graptor-q`", "decode_0pct_t1024/graptor_q/1000"),
                ("`xssnick/raptorq`", "decode_0pct_t1024/xssnick/1000"),
            ],
        ),
        (
            "5% decode `K = 1,000, T = 1,024 B`",
            "µs",
            1_000.0,
            "decode_5pct_t1024/raptor_q/1000",
            [
                ("`cberner/raptorq` owned", "decode_5pct_t1024/cberner_owned/1000"),
                ("`graptor-q`", "decode_5pct_t1024/graptor_q/1000"),
                ("`xssnick/raptorq`", "decode_5pct_t1024/xssnick/1000"),
            ],
        ),
        (
            "5% decode `K = 56,403, T = 64 B`",
            "ms",
            1_000_000.0,
            "decode_5pct_t64/raptor_q/56403",
            [
                ("`cberner/raptorq` owned", "decode_5pct_t64/cberner_owned/56403"),
                ("`graptor-q`", "decode_5pct_t64/graptor_q/56403"),
            ],
        ),
        (
            "`T = 1,280 B` encode explicit `K = 1,000`",
            "µs",
            1_000.0,
            "t1280_encode/raptor_q_explicit_plan/1000",
            [
                ("`cberner/raptorq` explicit", "t1280_encode/cberner_explicit_plan/1000"),
                ("`graptor-q` cached", "t1280_encode/graptor_q_cached/1000"),
            ],
        ),
        (
            "`T = 1,280 B` repair-only decode `K = 1,000`",
            "µs",
            1_000.0,
            "t1280_decode_repair_only/raptor_q/1000",
            [
                ("`cberner/raptorq` owned", "t1280_decode_repair_only/cberner_owned/1000"),
                ("`graptor-q`", "t1280_decode_repair_only/graptor_q/1000"),
                ("`xssnick/raptorq`", "t1280_decode_repair_only/xssnick/1000"),
            ],
        ),
        (
            "Object encode `8 × 100 × 1,024 B`",
            "µs",
            1_000.0,
            "object_8x100_t1024/encode/raptor_q",
            [
                ("`cberner/raptorq`", "object_8x100_t1024/encode/cberner"),
                ("`graptor-q`", "object_8x100_t1024/encode/graptor_q"),
            ],
        ),
        (
            "Object 5% decode `8 × 100 × 1,024 B`",
            "µs",
            1_000.0,
            "object_8x100_t1024/decode_5pct/raptor_q",
            [
                ("`cberner/raptorq` owned", "object_8x100_t1024/decode_5pct/cberner_owned"),
                ("`graptor-q`", "object_8x100_t1024/decode_5pct/graptor_q"),
            ],
        ),
    ]
    for label, unit, div, rq_key, comp_keys in matched_specs:
        v3 = case_ns(s_tiger_v3, rq_key)
        v4 = case_ns(s_tiger, rq_key)
        best_ns, best_name = fastest_competitor_ns(s_tiger, comp_keys)
        s_v3 = "-" if v3 is None else fmt_sig3(v3 / div)
        s_v4 = "-" if v4 is None else fmt_sig3(v4 / div)
        s_best = f"{fmt_sig3(best_ns / div)} ({best_name})"
        out.append(f"| {label} | `{unit}` | {s_v3} | {s_v4} | {s_best} |")
    out.append("")

    # Unstable Cells
    out.append("## Unstable Cells")
    out.append("")
    unstable = collect_unstable([s_alder, s_tiger, s_tiger_v3])
    if not unstable:
        out.append(
            f"None (all cells stayed below ±{UNSTABLE_CI_HALF_PCT:.1f}% median CI half-width and "
            f"{UNSTABLE_SPREAD_PCT:.0f}% sample spread)."
        )
    else:
        out.append(
            f"Cells exceeding ±{UNSTABLE_CI_HALF_PCT:.1f}% Criterion 95% median CI half-width or "
            f"{UNSTABLE_SPREAD_PCT:.0f}% sample min–max spread:"
        )
        out.append("")
        out.append("| Host | Cell | Note |")
        out.append("| --- | --- | --- |")
        for host_label, cell_name, note in unstable:
            out.append(f"| {host_label} | {cell_name} | {note} |")
    out.append("")

    # Caveats & Measurement Details (factual, non-editorializing)
    out.append("## Caveats & Measurement Details")
    out.append("")
    out.append(
        "- Competitor leads (native best tier; see tables above for exact cells): "
        "`graptor-q` has lower latency on cold single-block prepare (`K = 10..56,403`), cached prepare (`K = 100, 1,000` at `T = 64 B` on both hosts, `K = 56,403` on the `i7-12700K`, `K = 100` at `T = 1,024 B` on both hosts, `K = 1,000` at `T = 1,024 B` on the `i7-12700K`, `K = 1,000` at `T = 1,280 B` on both hosts, and `K = 100` at `T = 1,280 B` on the `i7-12700K`), single-block 5% erasure decode (`T = 64 B` on both hosts, `T = 1,024 B` at `K = 100` on both hosts and `K = 1,000` on the `i7-12700K`), and multi-block object encode/decode; "
        "`xssnick/raptorq` has lower latency on `K <= 1,000` cold prepare (`T = 64 B` on both hosts, `K = 100, 1,000` at `T = 1,024 B`, and `T = 1,280 B` at `K = 1,000` on both hosts plus `K = 100` on the `i7-12700K`), `K <= 1,000` 5% erasure decode on both hosts, and `T = 1,280 B` repair-only decode at `K = 10` on the `i7-12700K`; "
        "`cberner/raptorq` has lower latency at `K = 10` on the `i5-1135G7` for plan build, explicit-plan/cached prepare (`T = 64 B` and `T = 1,280 B`), cold `T = 1,280 B` prepare, and `T = 1,280 B` repair-only decode, at `K = 10, T = 64 B` explicit-plan prepare on the `i7-12700K`, and on 5% erasure decode at `K = 10, T = 64 B` on both hosts."
    )
    out.append(
        "- Multi-pattern tail latency (`max`): `raptor-q` and `xssnick/raptorq` expose streaming per-symbol decode interfaces that attempt to solve once `K` symbols arrive and resolve again when an erasure pattern is rank-deficient at `K` and needs `K + 1` symbols (seen in the `K = 1,000, T = 64 B` worst-case cell). "
        "`raptor-q` incrementally reduces the arriving `K + 1` row against its cached sparse pivots and updates the dense LU factors in place (`gfm::Hybrid::resolve_into`) rather than rebuilding the sparse schedule from scratch; "
        "`cberner/raptorq` (`SourceBlockDecoder::decode(iter)`) and `graptor-q` (`AddSymbol` followed by one `Decode()`) ingest all `K + 2` supplied symbols before running a single solve."
    )
    out.append(
        "- Owned vs cloned decode inputs: `cberner/raptorq` consumes owned `EncodingPacket` (`Vec<u8>`) instances. "
        "The `owned` columns exclude `.clone()` via Criterion `BatchSize::PerIteration` (while keeping decoder construction and teardown inside the timer, matching `raptor-q`), "
        "whereas `cloned` retains `.cloned()` inside the timer to reflect callers that keep packet copies. "
        "The `raptor-q` scattered column reads borrowed slices from separately allocated `Vec<u8>` buffers to match `cberner/raptorq`'s heap memory layout."
    )
    out.append(
        "- Encoding-plan handling: `cberner/raptorq` (`SourceBlockEncoder::new`) and `graptor-q` (default `NewBlockEncoder`) use process-global LRU plan caches keyed by `K`, "
        "while `cberner/raptorq`'s `Encoder::new` builds one local `SourceBlockEncodingPlan` reused across consecutive equal-`K` blocks within that object. "
        "`raptor-q` has no process-global cache; callers opt in explicitly via `EncodingPlan::new(K)` + `SourceBlockEncoder::with_plan`, and `ObjectEncoder` compiles one `EncodingPlan` per distinct `K'` per object."
    )
    out.append(
        "- Upstream `raptorq 2.0.2` cross-check: unmodified `roundtrip_benchmark` runs with upstream `Cargo.toml`'s default bench profile (no thin LTO or `codegen-units = 1`), "
        "whereas `benchmarks/native/Cargo.toml` sets `lto = \"thin\", codegen-units = 1` uniformly for all Rust code in the harness."
    )
    out.append(
        "- Allocation accounting: Rust allocation counts come from a `#[global_allocator]` wrapping `std::alloc::System` (`alloc` + `alloc_zeroed` + `realloc`, excluding one-time warmup); "
        "Go counts come from `runtime.ReadMemStats` (`Mallocs` and `TotalAlloc` deltas averaged over synchronous single-threaded calls under `GOMAXPROCS=1`). "
        "The two runtime allocators are not directly equivalent in allocator metadata or pooling behavior."
    )
    out.append(
        "- Go baselines (`graptor-q v0.2.2`, `xssnick/raptorq v1.6.0`) are linked as one static `c-archive` built with Go `-mod=readonly -trimpath`, "
        "constrained to single-threaded execution (`runtime.GOMAXPROCS(1)`, `graptorq.WithConcurrency(1)`). "
        "Each Criterion iteration makes one cgo call covering a full encode, decode, or 64-symbol repair batch so FFI transition overhead is amortized."
    )
    out.append(
        "- Parity verification: every Criterion case (`all_competitors --test`, including both initial and high-ESI repair batches and all cold/explicit/cached/object paths) "
        "and every pattern in `pattern_sweep` asserts byte-identical repair symbols and exact decoded source bytes across all measured implementations before timing."
    )
    out.append(
        f"- Erasure generation: uniform fixed-weight erasures without replacement use `wchannel` `v{deps['wchannel']}` (`Seed` / `Domain::PatternSupport`) deterministic common random numbers shared across all implementations; "
        "no Markov bursts, AWGN, or fading models are invoked in these controlled microbenchmarks."
    )
    out.append(
        "- Harness targets: `benches/codec.rs` (this crate), `benches/competitors.rs` (`raptor-q` vs `cberner/raptorq`), "
        "and the dev-only, unpublished `benchmarks/native/` workspace (`all_competitors`, `pattern_sweep`, `alloc_profile`; requires a Go toolchain and C compiler)."
    )
    out.append(
        "- Audit artifacts: [benchmarks/sessions.json](benchmarks/sessions.json), "
        "[benchmarks/publish.py](benchmarks/publish.py), and SVG charts under `benchmarks/charts/`."
    )
    out.append(
        "- Reproduce under the exclusive target CPU lock, pinned to `ETALE_CORE` with ASLR disabled:"
    )
    out.append("  ```sh")
    out.append("  # Build outside the lock (add --features simd512 on AVX-512 hosts)")
    out.append("  cargo bench --manifest-path benchmarks/native/Cargo.toml --bench all_competitors --no-run")
    out.append("  cargo build --manifest-path benchmarks/native/Cargo.toml --release --bins")
    out.append("  # Run under etale-bench with setarch x86_64 -R:")
    out.append("  just bench native --noplot --save-baseline pub")
    out.append("  benchmarks/native/target/release/pattern_sweep")
    out.append("  benchmarks/native/target/release/alloc_profile")
    out.append("  # Verify BENCHMARKS.md and charts match benchmarks/sessions.json:")
    out.append("  python3 benchmarks/publish.py --verify")
    out.append("  ```")
    out.append("")
    return "\n".join(out)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--verify",
        action="store_true",
        help="Verify BENCHMARKS.md and benchmarks/charts/*.svg match benchmarks/sessions.json",
    )
    args = parser.parse_args()

    with SESSIONS_PATH.open("r", encoding="utf-8") as f:
        data = json.load(f)

    by_id = {s["id"]: s for s in data["sessions"]}
    s_alder = by_id["alder-lake-v3-gfni-crypto"]
    s_tiger = by_id["tiger-lake-v4x"]

    outputs: dict[Path, str] = {
        BENCHMARKS_MD: render_markdown(data),
    }
    outputs.update(generate_charts(s_alder, s_tiger))

    if args.verify:
        stale: list[Path] = []
        for path, expected in sorted(outputs.items()):
            if not path.exists() or path.read_text(encoding="utf-8") != expected:
                stale.append(path)
        if stale:
            for p in stale:
                print(f"STALE: {p.relative_to(ROOT)}", file=sys.stderr)
            return 1
        print(f"OK: {len(outputs)} files match benchmarks/sessions.json")
        return 0

    CHARTS_DIR.mkdir(parents=True, exist_ok=True)
    for path, content in sorted(outputs.items()):
        path.write_text(content, encoding="utf-8")
        print(f"Wrote {path.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
