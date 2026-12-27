// Draws the `BalanceChart` that `bj_sim::balance` makes of a seat's rounds.
// [FR-VIZ-010]

export interface BalanceStretch { session: number | null; points: [round: number, balance: number][]; ruined: boolean }
export interface BalanceChart { bankroll: number | null; from: number; to: number; stretches: BalanceStretch[] }

const HEIGHT = 150;
const LEFT = 48;
const RIGHT = 10;
const TOP = 14;
const BOTTOM = 18;
/** Session boundaries closer than this would hide the line. */
const MIN_BOUNDARY_PX = 5;
/** Room for "sits out" beside a session's end. */
const MIN_LABEL_PX = 48;

/** The columns the plot has for a drawing this wide. */
export const plotWidth = (width: number) => Math.max(1, Math.floor(width - LEFT - RIGHT));

function node(tag: string, attrs: Record<string, string | number>, text = ""): SVGElement {
  const n = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, `${v}`);
  n.textContent = text;
  return n;
}

/** Up to `count` round numbers from `low` to `high`. */
function ticks(low: number, high: number, count: number, whole = false): number[] {
  const raw = (high - low) / count;
  const power = 10 ** Math.floor(Math.log10(raw));
  let step = [1, 2, 5, 10].map((m) => m * power).find((s) => s >= raw)!;
  if (whole) step = Math.max(1, step);
  const out = [];
  for (let i = Math.ceil(low / step); i * step <= high + step * 1e-9; i++) out.push(Number((i * step).toFixed(6)));
  return out;
}

const count = (n: number) => n.toLocaleString("en-US");

/** Redraw `svg`; `pointed` is told the round picked with the mouse or
 *  the arrow keys, or null. */
export function drawBalance(
  svg: SVGSVGElement,
  chart: BalanceChart,
  pointed: (at: { round: number; balance: number; session: number | null } | null) => void,
) {
  const width = svg.clientWidth;
  svg.setAttribute("viewBox", `0 0 ${width} ${HEIGHT}`);
  svg.replaceChildren();

  const start = chart.bankroll ?? 0;
  const { from, stretches } = chart;
  // An empty chart still needs a scale.
  const to = Math.max(chart.to, from + 1);
  let low = start;
  let high = start;
  for (const s of stretches) for (const [, b] of s.points) {
    low = Math.min(low, b);
    high = Math.max(high, b);
  }
  if (low === high) [low, high] = [low - 1, high + 1];
  const x = (round: number) => LEFT + ((round - from) / (to - from)) * (width - LEFT - RIGHT);
  const y = (balance: number) => HEIGHT - BOTTOM - ((balance - low) / (high - low)) * (HEIGHT - TOP - BOTTOM);

  const defs = node("defs", {});
  const hatch = node("pattern", {
    id: "sits-out", width: 6, height: 6, patternUnits: "userSpaceOnUse", patternTransform: "rotate(45)",
  });
  hatch.append(node("line", { x1: 0, y1: 0, x2: 0, y2: 6, class: "hatch" }));
  defs.append(hatch);
  svg.append(defs);

  for (const t of ticks(low, high, 4)) {
    svg.append(
      node("line", { class: "gridline", x1: LEFT, x2: width - RIGHT, y1: y(t), y2: y(t) }),
      node("text", { class: "tick", x: LEFT - 6, y: y(t) + 4, "text-anchor": "end" }, count(t)),
    );
  }
  for (const t of ticks(from, to, Math.max(2, Math.floor(width / 120)), true)) {
    // The last label would be cut off at the edge.
    const anchor = width - x(t) < 30 ? "end" : "middle";
    const at = anchor === "end" ? width - RIGHT : x(t);
    svg.append(node("text", { class: "tick", x: at, y: HEIGHT - 4, "text-anchor": anchor }, count(t)));
  }
  svg.append(node("line", { class: "start", x1: LEFT, x2: width - RIGHT, y1: y(start), y2: y(start) }));

  const bounds = stretches.map((s) => s.points[0][0]);
  const spacing = (width - LEFT - RIGHT) / stretches.length;
  let line = "";
  stretches.forEach((s, i) => {
    if (i > 0 && spacing >= MIN_BOUNDARY_PX) {
      svg.append(node("line", { class: "boundary", x1: x(bounds[i]), x2: x(bounds[i]), y1: TOP - 8, y2: HEIGHT - BOTTOM }));
    }
    line += s.points.map(([r, b], j) => `${j ? "L" : "M"}${x(r).toFixed(1)} ${y(b).toFixed(1)}`).join("");
    if (!s.ruined) return;
    const [ruinRound, ruinBalance] = s.points[s.points.length - 1];
    const left = x(ruinRound);
    const right = x(bounds[i + 1] ?? chart.to);
    if (right > left) {
      svg.append(node("rect", { class: "out", x: left, y: TOP - 8, width: right - left, height: HEIGHT - BOTTOM - TOP + 8 }));
    }
    if (right - left >= MIN_LABEL_PX) {
      // Clear of the starting line, whose label is at the right edge.
      const middle = (TOP + HEIGHT - BOTTOM) / 2;
      const labelY = Math.abs(middle - y(start)) < 20 ? middle + 30 : middle;
      svg.append(node("text", { class: "tick named", x: (left + right) / 2, y: labelY, "text-anchor": "middle" }, "sits out"));
    }
    if (spacing >= MIN_BOUNDARY_PX * 2) {
      svg.append(node("text", { class: "ruin", x: left, y: y(ruinBalance) + 4, "text-anchor": "middle" }, "✕"));
    }
  });
  svg.append(node("path", { class: "balance", d: line }));
  // Under the line it names when there is no room above.
  const startY = y(start) - 4 < TOP + 8 ? y(start) + 13 : y(start) - 4;
  svg.append(node("text", { class: "tick named", x: width - RIGHT, y: startY, "text-anchor": "end" }, `start ${count(start)}`));

  const cross = node("line", { class: "cross", y1: TOP - 8, y2: HEIGHT - BOTTOM });
  const dot = node("circle", { class: "dot", r: 4 });
  // Every point in order, each with its stretch.
  const points = stretches.flatMap((s, i) => s.points.map((p) => ({ p, i })));
  let picked: number | null = null;
  const pick = (index: number) => {
    picked = index;
    const { p, i } = points[index];
    const at = x(p[0]);
    cross.setAttribute("x1", `${at}`);
    cross.setAttribute("x2", `${at}`);
    dot.setAttribute("cx", `${at}`);
    dot.setAttribute("cy", `${y(p[1])}`);
    svg.append(cross, dot);
    pointed({ round: p[0], balance: p[1], session: stretches[i].session });
  };
  const drop = () => {
    picked = null;
    cross.remove();
    dot.remove();
    pointed(null);
  };
  svg.onmousemove = (ev) => {
    const round = from + ((ev.offsetX - LEFT) / (width - LEFT - RIGHT)) * (to - from);
    let stretch = bounds.length - 1;
    while (stretch > 0 && bounds[stretch] > round) stretch--;
    let nearest = points.findIndex((q) => q.i === stretch);
    for (let k = nearest; k < points.length && points[k].i === stretch; k++) {
      if (Math.abs(points[k].p[0] - round) < Math.abs(points[nearest].p[0] - round)) nearest = k;
    }
    pick(nearest);
  };
  svg.onmouseleave = drop;
  svg.onblur = drop;
  svg.onkeydown = (ev) => {
    const last = points.length - 1;
    const to = {
      ArrowLeft: picked === null ? last : Math.max(0, picked - 1),
      ArrowRight: picked === null ? 0 : Math.min(last, picked + 1),
      Home: 0,
      End: last,
    }[ev.key];
    if (to === undefined) return;
    ev.preventDefault();
    pick(to);
  };
}
