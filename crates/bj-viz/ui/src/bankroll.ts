// Draws the `BalanceChart` that `bj_sim::balance` makes of a seat's rounds.
// [FR-VIZ-010]

export interface BalanceStretch { points: [round: number, balance: number][]; ruined: boolean }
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

/** Redraw `svg`; `pointed` is told the round under the mouse, or null. */
export function drawBalance(
  svg: SVGSVGElement,
  chart: BalanceChart,
  pointed: (at: { round: number; balance: number; session: number } | null) => void,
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
      svg.append(node("text", { class: "tick named", x: (left + right) / 2, y: (TOP + HEIGHT - BOTTOM) / 2, "text-anchor": "middle" }, "sits out"));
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
  svg.onmousemove = (ev) => {
    const round = from + ((ev.offsetX - LEFT) / (width - LEFT - RIGHT)) * (to - from);
    let session = bounds.length - 1;
    while (session > 0 && bounds[session] > round) session--;
    const nearest = stretches[session].points.reduce((a, b) =>
      Math.abs(b[0] - round) < Math.abs(a[0] - round) ? b : a);
    const at = x(nearest[0]);
    cross.setAttribute("x1", `${at}`);
    cross.setAttribute("x2", `${at}`);
    dot.setAttribute("cx", `${at}`);
    dot.setAttribute("cy", `${y(nearest[1])}`);
    svg.append(cross, dot);
    pointed({ round: nearest[0], balance: nearest[1], session });
  };
  svg.onmouseleave = () => {
    cross.remove();
    dot.remove();
    pointed(null);
  };
}
