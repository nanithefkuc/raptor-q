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
    "cberner": ("cberner/raptorq", "#E69F00"),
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
    bar_h = 16
    bar_gap = 4
    group_inner_h = n_series * bar_h + (n_series - 1) * bar_gap
    group_gap = 24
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
        lx += max(120.0, len(sname) * 7.2 + 42.0)

    for p_idx, panel in enumerate(panels):
        px = left_margin + p_idx * (panel_w + panel_gap)
        plot_x = px + label_col_w
        plot_w = panel_w - label_col_w - value_pad_r
        plot_y = panel_top + panel_title_h

        lines.append(
            f'  <text x="{px:.1f}" y="{panel_top + 14:.1f}" class="panel-title">{escape(panel["title"])}</text>'
        )

        # Compute panel max over all non-None values.
        vals = [
            v
            for g in panel["groups"]
            for v in g["values"].values()
            if v is not None
        ]
        axis_max, ticks = nice_axis_max(max(vals) if vals else 1.0)

        # Gridlines and x-axis ticks.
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

        # Bars per host group.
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
                        f'  <text x="{plot_x + 4:.1f}" y="{by + 12:.1f}" class="tick-label">-</text>'
                    )
                    continue
                bw = max(1.0, (val / axis_max) * plot_w)
                lines.append(
                    f'  <rect x="{plot_x:.2f}" y="{by:.1f}" width="{bw:.2f}" height="{bar_h}" rx="2" fill="{color}" />'
                )
                lines.append(
                    f'  <text x="{plot_x + bw + 5:.2f}" y="{by + 12:.1f}" class="val-label">{escape(fmt_sig3(val))}</text>'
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
        "cberner": "`cberner/raptorq`",
        "cberner_cold": "`cberner/raptorq`, cold",
        "cberner_cached": "`cberner/raptorq`, cached",
        "graptor_q": "`graptor-q`",
        "graptor_q_cold": "`graptor-q`, cold",
        "graptor_q_cached": "`graptor-q`, cached",
        "xssnick": "`xssnick/raptorq`",
    }
    if group == "object_8x100_t1024":
        op = "encode" if mid == "encode" else "5% decode"
        return f"Object 8x100x1024 B {op} ({labels.get(tail, tail)})"
    imp = labels.get(mid, mid)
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

    # 1. Single-block 5% erasure decode latency (T=1024 B, K=100 & K=1000).
    charts[CHARTS_DIR / "decode_5pct.svg"] = render_two_panel_svg(
        title="Single-Block 5% Erasure Decode Latency (T = 1,024 B)",
        subtitle="Criterion median latency (µs) — lower is better — native best tier (i7-12700K: v3_gfni_crypto, i5-1135G7: v4x)",
        unit="Median latency (µs, lower is better)",
        series_keys=["raptor_q", "cberner", "graptor_q", "xssnick"],
        panels=[
            {
                "title": "K = 100, T = 1,024 B (100 KiB, 5 lost)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            sk: case_us(s, f"decode_5pct_t1024/{sk}/100")
                            for sk in ["raptor_q", "cberner", "graptor_q", "xssnick"]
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
                            sk: case_us(s, f"decode_5pct_t1024/{sk}/1000")
                            for sk in ["raptor_q", "cberner", "graptor_q", "xssnick"]
                        },
                    }
                    for h, s in hosts
                ],
            },
        ],
    )

    # 2. Steady-state repair throughput (K=1000, 64-symbol batch, T=64 B & T=1024 B).
    charts[CHARTS_DIR / "repair_throughput.svg"] = render_two_panel_svg(
        title="Steady-State Repair Generation Throughput (K = 1,000, 64-Symbol Batch)",
        subtitle="Criterion median throughput (GiB/s) — higher is better — native best tier (i7-12700K: v3_gfni_crypto, i5-1135G7: v4x)",
        unit="Throughput (GiB/s, higher is better)",
        series_keys=["raptor_q", "cberner", "graptor_q", "xssnick"],
        panels=[
            {
                "title": "T = 64 B (4 KiB batch)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            sk: case_gib_s(s, f"repair_batch64/{sk}/64")
                            for sk in ["raptor_q", "cberner", "graptor_q", "xssnick"]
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
                            for sk in ["raptor_q", "cberner", "graptor_q", "xssnick"]
                        },
                    }
                    for h, s in hosts
                ],
            },
        ],
    )

    # 3. Lossless systematic decode throughput (0% loss, T=1024 B, K=100 & K=1000).
    charts[CHARTS_DIR / "lossless_decode.svg"] = render_two_panel_svg(
        title="Single-Block Lossless Decode Throughput (0% Loss, T = 1,024 B)",
        subtitle="Criterion median throughput (GiB/s) — higher is better — native best tier (i7-12700K: v3_gfni_crypto, i5-1135G7: v4x)",
        unit="Throughput (GiB/s, higher is better)",
        series_keys=["raptor_q", "cberner", "graptor_q", "xssnick"],
        panels=[
            {
                "title": "K = 100, T = 1,024 B (100 KiB)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            sk: case_gib_s(s, f"decode_0pct_t1024/{sk}/100")
                            for sk in ["raptor_q", "cberner", "graptor_q", "xssnick"]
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
                            for sk in ["raptor_q", "cberner", "graptor_q", "xssnick"]
                        },
                    }
                    for h, s in hosts
                ],
            },
        ],
    )

    # 4. Multi-block object encode & 5%-loss decode (Z=8, K=100, T=1024 B, F=800 KiB).
    charts[CHARTS_DIR / "object_codec.svg"] = render_two_panel_svg(
        title="Multi-Block Object Codec Latency (Z = 8, K = 100, T = 1,024 B, F = 800 KiB)",
        subtitle="Criterion median latency (µs) — lower is better — xssnick/raptorq is single-block only (omitted)",
        unit="Median latency (µs, lower is better)",
        series_keys=["raptor_q", "cberner", "graptor_q"],
        panels=[
            {
                "title": "Encode (8 blocks + 1 repair/block)",
                "groups": [
                    {
                        "label": h,
                        "values": {
                            sk: case_us(s, f"object_8x100_t1024/encode/{sk}")
                            for sk in ["raptor_q", "cberner", "graptor_q"]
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
                            sk: case_us(s, f"object_8x100_t1024/decode_5pct/{sk}")
                            for sk in ["raptor_q", "cberner", "graptor_q"]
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
        "- Cells report Criterion medians (`median.point_estimate`); 95% confidence intervals, sample spreads, "
        "and raw metadata live in [benchmarks/sessions.json](benchmarks/sessions.json)."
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
    out.append("| Profile | `[profile.bench]`: thin LTO, `codegen-units = 1` |")
    out.append(
        "| Tier evidence | `tests/backend.rs` with `RAPTOR_Q_REQUIRE_TIER` passed for `v3_gfni_crypto` on both hosts and `v4x` (`--all-features`) on the i5-1135G7 |"
    )
    out.append(
        "| Aggregation | Criterion `median.point_estimate` per case (30 samples for `K <= 1,000`, 10 for `K = 56,403`, 40 for repair batches, 25 for objects); each host from one session |"
    )
    out.append(
        f"| Core dependencies | `fgf` {deps['fgf']}, `gfm` {deps['gfm']} (locked in `benchmarks/native/Cargo.lock`; crate caret floor `2.2.3`), `wchannel` {deps['wchannel']}, `criterion` {deps['criterion']} |"
    )
    out.append(
        f"| Benchmarked codecs | `raptor-q` (Rust, MIT, `{rev}`); `cberner/raptorq` (`raptorq 2.0.2`, Rust, Apache-2.0); "
        f"`mstephenholl/graptor-q` (`v0.2.2`, Go `{go_short}`, MIT, static c-archive); "
        f"`xssnick/raptorq` (`v1.6.0`, Go `{go_short}`, MIT, static c-archive) |"
    )
    out.append("")

    # Table 1: Single-Block Encode (K <= 1000)
    out.append("## Single-Block Encode: Prepare + First Repair (`K = 10..1,000`)")
    out.append("")
    out.append(
        "Construct a single-block encoder over `K × T` bytes and emit repair symbol `ESI = K`. "
        "`cberner/raptorq` and `graptor-q` provide both cold solves (no encoding-plan cache) and cached-plan calls; "
        "`raptor-q` does not maintain a process-global plan cache."
    )
    out.append("")
    out.append(
        "| Symbol Size (`B`) | `K` | `raptor-q` (`µs`) | `cberner/raptorq` cold (`µs`) | `cberner/raptorq` cached (`µs`) | `graptor-q` cold (`µs`) | `graptor-q` cached (`µs`) | `xssnick/raptorq` (`µs`) |"
    )
    out.append("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for grp, t in (("prepare_t64", 64), ("prepare_t1024", 1024)):
        for k in (10, 100, 1000):
            cols = [
                fmt_pair(case_us(s_alder, f"{grp}/{imp}/{k}"), case_us(s_tiger, f"{grp}/{imp}/{k}"))
                for imp in (
                    "raptor_q",
                    "cberner_cold",
                    "cberner_cached",
                    "graptor_q_cold",
                    "graptor_q_cached",
                    "xssnick",
                )
            ]
            out.append(f"| {t:,} | {k:,} | " + " | ".join(cols) + " |")
    out.append("")

    # Table 2: Steady-State Repair Generation
    out.append("## Steady-State Repair Generation (`K = 1,000`, 64-Symbol Batch)")
    out.append("")
    out.append(
        "Emit 64 consecutive repair symbols from an already-prepared encoder at `K = 1,000`. "
        "Reported as per-symbol latency (`batch_ns / 64`) and aggregate batch throughput."
    )
    out.append("")
    out.append(
        "| Symbol Size (`B`) | Metric | `raptor-q` | `cberner/raptorq` | `graptor-q` | `xssnick/raptorq` |"
    )
    out.append("| ---: | --- | ---: | ---: | ---: | ---: |")
    for t in (64, 1024):
        lat_cols = [
            fmt_pair(
                None if case_ns(s_alder, f"repair_batch64/{imp}/{t}") is None else case_ns(s_alder, f"repair_batch64/{imp}/{t}") / 64.0,
                None if case_ns(s_tiger, f"repair_batch64/{imp}/{t}") is None else case_ns(s_tiger, f"repair_batch64/{imp}/{t}") / 64.0,
            )
            for imp in ("raptor_q", "cberner", "graptor_q", "xssnick")
        ]
        tp_cols = [
            fmt_pair(
                case_gib_s(s_alder, f"repair_batch64/{imp}/{t}"),
                case_gib_s(s_tiger, f"repair_batch64/{imp}/{t}"),
            )
            for imp in ("raptor_q", "cberner", "graptor_q", "xssnick")
        ]
        out.append(f"| {t:,} | Latency (`ns/symbol`) | " + " | ".join(lat_cols) + " |")
        out.append(f"| {t:,} | Throughput (`GiB/s`) | " + " | ".join(tp_cols) + " |")
    out.append("")
    out.append("![Steady-state repair throughput](benchmarks/charts/repair_throughput.svg)")
    out.append("")

    # Table 3: Lossless Systematic Decode (0% Loss)
    out.append("## Single-Block Lossless Decode (0% Loss, `T = 1,024 B`)")
    out.append("")
    out.append(
        "Ingest all `K` source symbols (`ESI = 0..K`) and recover the complete source block with zero packet loss."
    )
    out.append("")
    out.append(
        "| `K` | Metric | `raptor-q` | `cberner/raptorq` | `graptor-q` | `xssnick/raptorq` |"
    )
    out.append("| ---: | --- | ---: | ---: | ---: | ---: |")
    for k in (100, 1000):
        lat_cols = [
            fmt_pair(
                case_us(s_alder, f"decode_0pct_t1024/{imp}/{k}"),
                case_us(s_tiger, f"decode_0pct_t1024/{imp}/{k}"),
            )
            for imp in ("raptor_q", "cberner", "graptor_q", "xssnick")
        ]
        tp_cols = [
            fmt_pair(
                case_gib_s(s_alder, f"decode_0pct_t1024/{imp}/{k}"),
                case_gib_s(s_tiger, f"decode_0pct_t1024/{imp}/{k}"),
            )
            for imp in ("raptor_q", "cberner", "graptor_q", "xssnick")
        ]
        out.append(f"| {k:,} | Latency (`µs`) | " + " | ".join(lat_cols) + " |")
        out.append(f"| {k:,} | Throughput (`GiB/s`) | " + " | ".join(tp_cols) + " |")
    out.append("")
    out.append("![Lossless decode throughput](benchmarks/charts/lossless_decode.svg)")
    out.append("")

    # Table 4: Lossy Decode (5% Erasure, K <= 1000)
    out.append("## Single-Block Lossy Decode (5% Independent Erasure, `K = 10..1,000`)")
    out.append("")
    out.append(
        "Drop `max(1, floor(K / 20))` source symbols selected by `wchannel` deterministic CRN sampling, "
        "feed the surviving source symbols plus repair symbols (`lost + 2` available), and recover the full source block."
    )
    out.append("")
    out.append(
        "| Symbol Size (`B`) | `K` | `raptor-q` (`µs`) | `cberner/raptorq` (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |"
    )
    out.append("| ---: | ---: | ---: | ---: | ---: | ---: |")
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
                for imp in ("raptor_q", "cberner", "graptor_q", "xssnick")
            ]
            out.append(f"| {t:,} | {k:,} | " + " | ".join(cols) + " |")
    out.append("")
    out.append("![5% erasure decode latency](benchmarks/charts/decode_5pct.svg)")
    out.append("")

    # Table 5: Maximum RFC Block Size (K = 56,403)
    out.append("## Maximum RFC Block Size (`K = 56,403`, `T = 64 B`, 3.44 MiB)")
    out.append("")
    out.append(
        "`xssnick/raptorq` is omitted (`-`) at `K = 56,403`."
    )
    out.append("")
    out.append(
        "| Operation | `raptor-q` (`ms`) | `cberner/raptorq` cold (`ms`) | `cberner/raptorq` cached (`ms`) | `graptor-q` cold (`ms`) | `graptor-q` cached (`ms`) | `xssnick/raptorq` (`ms`) |"
    )
    out.append("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    prep_cols = [
        fmt_pair(
            case_ms(s_alder, f"prepare_t64/{imp}/56403"),
            case_ms(s_tiger, f"prepare_t64/{imp}/56403"),
        )
        for imp in ("raptor_q", "cberner_cold", "cberner_cached", "graptor_q_cold", "graptor_q_cached")
    ]
    out.append("| Prepare + first repair | " + " | ".join(prep_cols) + " | - / - |")
    dec_cols = [
        fmt_pair(
            case_ms(s_alder, "decode_5pct_t64/raptor_q/56403"),
            case_ms(s_tiger, "decode_5pct_t64/raptor_q/56403"),
        ),
        fmt_pair(
            case_ms(s_alder, "decode_5pct_t64/cberner/56403"),
            case_ms(s_tiger, "decode_5pct_t64/cberner/56403"),
        ),
        "- / -",
        fmt_pair(
            case_ms(s_alder, "decode_5pct_t64/graptor_q/56403"),
            case_ms(s_tiger, "decode_5pct_t64/graptor_q/56403"),
        ),
        "- / -",
        "- / -",
    ]
    out.append("| Decode (5% erasure, 2,820 lost) | " + " | ".join(dec_cols) + " |")
    out.append("")

    # Table 6: Multi-Block Object Codec
    out.append("## Multi-Block Object Codec (`Z = 8`, `K = 100`, `T = 1,024 B`, `F = 800 KiB`)")
    out.append("")
    out.append(
        "`raptor-q` reuses its analyzed `gfm::hybrid::Hybrid` factorization across blocks sharing `K'` inside `ObjectEncoder`. "
        "`cberner/raptorq` and `graptor-q` use their default object APIs (which include their process-global encoding-plan caches on encode). "
        "`xssnick/raptorq` exposes a single-block API only (`-`)."
    )
    out.append("")
    out.append(
        "| Operation | `raptor-q` (`µs`) | `cberner/raptorq` (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |"
    )
    out.append("| --- | ---: | ---: | ---: | ---: |")
    for op_key, op_label in (
        ("encode", "Encode (8 blocks + 1 repair/block)"),
        ("decode_5pct", "Decode (5% erasure per block)"),
    ):
        cols = [
            fmt_pair(
                case_us(s_alder, f"object_8x100_t1024/{op_key}/{imp}"),
                case_us(s_tiger, f"object_8x100_t1024/{op_key}/{imp}"),
            )
            for imp in ("raptor_q", "cberner", "graptor_q")
        ]
        out.append(f"| {op_label} | " + " | ".join(cols) + " | - / - |")
    out.append("")
    out.append("![Multi-block object codec latency](benchmarks/charts/object_codec.svg)")
    out.append("")

    # Table 7: Matched tiers on i5-1135G7: simd512
    out.append("## Matched Tiers on the i5-1135G7: `simd512`")
    out.append("")
    out.append(
        "Same session, same host (`Intel Core i5-1135G7`, `ETALE_CORE=3`). "
        "`v3_gfni_crypto` is the default feature build; `v4x` enables `--features simd512`. "
        "The fastest competitor column takes the minimum median across all competitors measured in that same session "
        "(using cold single-block prepare for parity with `raptor-q`'s uncached prepare)."
    )
    out.append("")
    out.append(
        "| Workload | Unit | `raptor-q`, `v3_gfni_crypto` | `raptor-q`, `v4x` | Fastest competitor |"
    )
    out.append("| --- | --- | ---: | ---: | ---: |")

    matched_specs = [
        (
            "Prepare `K = 100, T = 64 B`",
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
            "Prepare `K = 1,000, T = 64 B`",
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
            "Prepare `K = 56,403, T = 64 B`",
            "ms",
            1_000_000.0,
            "prepare_t64/raptor_q/56403",
            [
                ("`cberner/raptorq` cold", "prepare_t64/cberner_cold/56403"),
                ("`graptor-q` cold", "prepare_t64/graptor_q_cold/56403"),
            ],
        ),
        (
            "Prepare `K = 1,000, T = 1,024 B`",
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
            "Repair `K = 1,000, T = 64 B` (64-sym batch)",
            "ns/symbol",
            64.0,
            "repair_batch64/raptor_q/64",
            [
                ("`cberner/raptorq`", "repair_batch64/cberner/64"),
                ("`graptor-q`", "repair_batch64/graptor_q/64"),
                ("`xssnick/raptorq`", "repair_batch64/xssnick/64"),
            ],
        ),
        (
            "Repair `K = 1,000, T = 1,024 B` (64-sym batch)",
            "ns/symbol",
            64.0,
            "repair_batch64/raptor_q/1024",
            [
                ("`cberner/raptorq`", "repair_batch64/cberner/1024"),
                ("`graptor-q`", "repair_batch64/graptor_q/1024"),
                ("`xssnick/raptorq`", "repair_batch64/xssnick/1024"),
            ],
        ),
        (
            "0% decode `K = 1,000, T = 1,024 B`",
            "µs",
            1_000.0,
            "decode_0pct_t1024/raptor_q/1000",
            [
                ("`cberner/raptorq`", "decode_0pct_t1024/cberner/1000"),
                ("`graptor-q`", "decode_0pct_t1024/graptor_q/1000"),
                ("`xssnick/raptorq`", "decode_0pct_t1024/xssnick/1000"),
            ],
        ),
        (
            "5% decode `K = 100, T = 64 B`",
            "µs",
            1_000.0,
            "decode_5pct_t64/raptor_q/100",
            [
                ("`cberner/raptorq`", "decode_5pct_t64/cberner/100"),
                ("`graptor-q`", "decode_5pct_t64/graptor_q/100"),
                ("`xssnick/raptorq`", "decode_5pct_t64/xssnick/100"),
            ],
        ),
        (
            "5% decode `K = 1,000, T = 64 B`",
            "µs",
            1_000.0,
            "decode_5pct_t64/raptor_q/1000",
            [
                ("`cberner/raptorq`", "decode_5pct_t64/cberner/1000"),
                ("`graptor-q`", "decode_5pct_t64/graptor_q/1000"),
                ("`xssnick/raptorq`", "decode_5pct_t64/xssnick/1000"),
            ],
        ),
        (
            "5% decode `K = 56,403, T = 64 B`",
            "ms",
            1_000_000.0,
            "decode_5pct_t64/raptor_q/56403",
            [
                ("`cberner/raptorq`", "decode_5pct_t64/cberner/56403"),
                ("`graptor-q`", "decode_5pct_t64/graptor_q/56403"),
            ],
        ),
        (
            "5% decode `K = 1,000, T = 1,024 B`",
            "µs",
            1_000.0,
            "decode_5pct_t1024/raptor_q/1000",
            [
                ("`cberner/raptorq`", "decode_5pct_t1024/cberner/1000"),
                ("`graptor-q`", "decode_5pct_t1024/graptor_q/1000"),
                ("`xssnick/raptorq`", "decode_5pct_t1024/xssnick/1000"),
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
                ("`cberner/raptorq`", "object_8x100_t1024/decode_5pct/cberner"),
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

    # Caveats & Measurement Details
    out.append("## Caveats & Measurement Details")
    out.append("")
    out.append("- Rows where other implementations have lower latency or higher throughput than `raptor-q` (native best tier):")
    out.append(
        "  - Single-block prepare (`K = 10..56,403`), 5%-loss single-block decode, and multi-block object encode/decode: "
        "`graptor-q` is faster across all measured geometries on both hosts, and `xssnick/raptorq` is faster at every measured `K <= 1,000`."
    )
    out.append(
        "  - Against `cberner/raptorq`: `cberner/raptorq` is faster on `K = 10` (`T = 64 B`, `T = 1,024 B`) and `K = 56,403` (`T = 64 B`) cold prepare and 5%-loss decode on both hosts, "
        "on `K = 1,000, T = 1,024 B` 5%-loss decode and multi-block object encode on the `i5-1135G7`, "
        "and via its cached-plan path at every `K` on single-block prepare. "
        "On the `i5-1135G7`, the default `v3_gfni_crypto` build is additionally slower than `cberner/raptorq` cold prepare at `K = 1,000, T = 1,024 B` (matched-tier table)."
    )
    out.append(
        "  - Steady-state repair (`K = 1,000`, 64-symbol batch): `graptor-q` is faster at `T = 1,024 B` on both hosts."
    )
    out.append(
        "- Encoding-plan caches: `cberner/raptorq` (`SourceBlockEncoder::new`) and `graptor-q` (`WithPlanCache(true)`) "
        "keep process-global LRU caches of solved encoding schedules keyed by `K`. "
        "Cold columns bypass those caches (`SourceBlockEncodingPlan::generate` / `WithPlanCache(false)`). "
        "`raptor-q` has no process-global cache; `ObjectEncoder` reuses one analyzed `gfm::hybrid::Hybrid` schedule across blocks sharing `K'` within the same object."
    )
    out.append(
        "- Go baselines (`graptor-q v0.2.2`, `xssnick/raptorq v1.6.0`) are linked as one static `c-archive` built with Go "
        "`-mod=readonly -trimpath`, constrained to single-threaded execution (`runtime.GOMAXPROCS(1)`, `graptorq.WithConcurrency(1)`). "
        "Each Criterion iteration makes one cgo call covering a full encode, decode, or 64-symbol repair batch so FFI transition overhead is amortized; Go GC and slice allocations inside each library remain inside the timed region."
    )
    out.append(
        "- Every measured case runs a pre-timing parity check (`all_competitors --test`) asserting byte-identical repair symbols "
        "and exact decoded source bytes across all measured implementations."
    )
    out.append(
        "- 5% erasure patterns are generated by `wchannel` `v0.2.0` (`Seed` / `Domain::PatternSupport`) with common random numbers shared across all implementations."
    )
    out.append(
        "- Harness targets: `benches/codec.rs` (this crate), `benches/competitors.rs` (`raptor-q` vs `cberner/raptorq`), "
        "and the dev-only, unpublished `benchmarks/native/` workspace (all four implementations; requires a Go toolchain and C compiler)."
    )
    out.append(
        "- Audit artifacts: [benchmarks/sessions.json](benchmarks/sessions.json), "
        "[benchmarks/publish.py](benchmarks/publish.py), and SVG charts under `benchmarks/charts/`."
    )
    out.append(
        "- Reproduce under the exclusive target CPU lock, pinned to `ETALE_CORE` with ASLR disabled:"
    )
    out.append("  ```sh")
    out.append(
        "  # Build outside the lock (add --features simd512 on AVX-512 hosts)"
    )
    out.append(
        "  cargo bench --manifest-path benchmarks/native/Cargo.toml --bench all_competitors --no-run"
    )
    out.append(
        "  # Run the compiled binary under etale-bench with setarch x86_64 -R, or via:"
    )
    out.append("  just bench native --noplot --save-baseline pub")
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
