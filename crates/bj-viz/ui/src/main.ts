// Draws the `TableView` that `bj_sim::live` rebuilds from game events.
// All table state comes from Rust; this file only renders it and drives the
// step/play/jump controls. [FR-VIZ-003] [FR-VIZ-004] [FR-VIZ-005] [FR-VIZ-008]
// [FR-VIZ-009]

import { invoke } from "@tauri-apps/api/core";
import { drawBalance, plotWidth, type BalanceChart } from "./bankroll";

// ---- Shapes serialized by bj-sim (serde's default enum encoding) ----

type Card = number; // rank code: 0 = A, 1 = 2, …, 9 = T, 10 = J, 11 = Q, 12 = K
type Action = "Hit" | "Stand" | "Double" | "Split" | "Surrender";
type Outcome =
  | "Win" | "Loss" | "Push" | "BlackjackWin" | "Surrender" | "Bust" | "DealerBlackjackLoss";
type DealTarget =
  | "DealerUp"
  | "DealerHole"
  | { Seat: number }
  | { SeatHand: { seat: number; hand_idx: number } };
type GameEvent =
  | "Shuffle"
  | "RoundEnd"
  | { Burn: { card_count: number } }
  | { SessionStart: { bankroll: number; min_bet: number } }
  | { BetPlaced: { seat: number; amount: number } }
  | { Deal: { to: DealTarget; card: Card } }
  | { HoleCardRevealed: { card: Card } }
  | { InsuranceOffered: { seat: number } }
  | { InsuranceTaken: { seat: number; taken: boolean } }
  | { EvenMoneyOffered: { seat: number } }
  | { EvenMoneyTaken: { seat: number; taken: boolean } }
  | { Peek: { blackjack: boolean } }
  | { PlayerDecision: { seat: number; hand_idx: number; action: Action } }
  | { Split: { seat: number } }
  | { DealerDraw: { card: Card } }
  | { Settle: { seat: number; hand_idx: number; outcome: Outcome; net: number } };

interface LiveEvent { chunk: number; round: number; event: GameEvent }
type ChartTable = "Hard" | "Soft" | "Pairs";
interface CellRef { table: ChartTable; row: number; col: number }
interface ChartPlay { cell: CellRef; action: Action; departs: boolean; pair_by_total: boolean }
interface HandView {
  cards: Card[]; total: number; soft: boolean; actions: Action[];
  chart_plays: (ChartPlay | null)[]; // one for each of `actions`
  bet: number; outcome: Outcome | null; net: number | null;
}
interface SeatView {
  bet: number; balance: number; ruined: boolean; insurance_bet: number | null;
  hands: HandView[]; insured: boolean | null; even_money: boolean | null;
  insurance_net: number | null; total_net: number | null; last_hand: number | null;
}
interface SessionView { number: number; round: number; bankroll: number; min_bet: number }
interface TableView {
  round: number; dealer: Card[]; dealer_total: number; dealer_soft: boolean; hole_hidden: boolean;
  seats: SeatView[]; session: SessionView | null; last_seat: number | null; round_over: boolean; shuffles: number;
  running_count: number; true_count: number; cards_remaining: number;
}
interface Frame { chunk: number; view: TableView; at_start: boolean; at_end: boolean }
type CellCode = "H" | "S" | "Dh" | "Ds" | "P" | "Ph" | "Rh" | "Rs" | "Rp";
interface Chart { id: string; name: string; hard: CellCode[][]; soft: CellCode[][]; pairs: CellCode[][] }
type SeatChart = { Chart: Chart } | "NoChart" | "NotRecorded";
interface SeatInfo { strategy: string; chart: SeatChart; chart_file: string | null }
interface Opened { seats: SeatInfo[]; hole_card_face_down: boolean; dollars_per_unit: number | null;
  bankrolls_known: boolean; frame: Frame }
interface OpenError { message: string; needs_chart_folder: boolean }
interface Stepped { events: LiveEvent[]; frame: Frame }
interface Moved { log: LiveEvent[]; frame: Frame }

// ---- Formatting ----

const RANKS = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "T", "J", "Q", "K"];
const rank = (c: Card) => RANKS[c] ?? "?";
const signed = (n: number) => (n > 0 ? `+${n}` : `${n}`);
let dollarsPerUnit: number | null = null;
// Sums of floats: cents of a unit are as fine as anything shown.
const units = (n: number) => (Number(n.toFixed(2)) + 0).toLocaleString("en-US");
/** An amount in dollars, in brackets, if the experiment gives a value. [FR-BET-010] */
function dollars(n: number, sign = false): string {
  if (dollarsPerUnit === null) return "";
  const value = Number((n * dollarsPerUnit).toFixed(2));
  const digits = Number.isInteger(value) ? 0 : 2;
  const text = Math.abs(value).toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits });
  return ` (${value < 0 ? "-" : sign && value > 0 ? "+" : ""}$${text})`;
}
const money = (n: number) => units(n) + dollars(n);
const signedMoney = (n: number) => (units(n) === "0" ? "0" : (n > 0 ? "+" : "") + units(n)) + dollars(n, true);
const OUTCOME_TEXT: Record<Outcome, string> = {
  Win: "Win", Loss: "Loss", Push: "Push", BlackjackWin: "Blackjack",
  Surrender: "Surrender", Bust: "Bust", DealerBlackjackLoss: "Dealer BJ",
};

function target(t: DealTarget): string {
  if (t === "DealerUp") return "dealer (up)";
  if (t === "DealerHole") return "dealer (hole)";
  if ("Seat" in t) return `seat ${t.Seat + 1}`;
  return `seat ${t.SeatHand.seat + 1} hand ${t.SeatHand.hand_idx + 1}`;
}

function describe(e: GameEvent): string {
  if (e === "Shuffle") return "Shuffle";
  if (e === "RoundEnd") return "Round ends";
  if ("Burn" in e) return `Burn ${e.Burn.card_count}`;
  if ("SessionStart" in e) return `Session starts: ${units(e.SessionStart.bankroll)} units each`;
  if ("BetPlaced" in e) {
    const b = e.BetPlaced;
    return b.amount > 0 ? `Seat ${b.seat + 1} bets ${money(b.amount)}` : `Seat ${b.seat + 1} sits out`;
  }
  if ("Deal" in e) {
    // The log must not give away a face-down card; the reveal has its own line.
    const card = e.Deal.to === "DealerHole" && holeCardFaceDown ? "▮" : rank(e.Deal.card);
    return `Deal ${card} to ${target(e.Deal.to)}`;
  }
  if ("HoleCardRevealed" in e) return `Hole card is ${rank(e.HoleCardRevealed.card)}`;
  if ("InsuranceOffered" in e) return `Insurance offered to seat ${e.InsuranceOffered.seat + 1}`;
  if ("InsuranceTaken" in e)
    return `Seat ${e.InsuranceTaken.seat + 1} ${e.InsuranceTaken.taken ? "takes" : "declines"} insurance`;
  if ("EvenMoneyOffered" in e) return `Even money offered to seat ${e.EvenMoneyOffered.seat + 1}`;
  if ("EvenMoneyTaken" in e)
    return `Seat ${e.EvenMoneyTaken.seat + 1} ${e.EvenMoneyTaken.taken ? "takes" : "declines"} even money`;
  if ("Peek" in e) return `Dealer peeks: ${e.Peek.blackjack ? "blackjack" : "no blackjack"}`;
  if ("PlayerDecision" in e) {
    const d = e.PlayerDecision;
    return `Seat ${d.seat + 1} hand ${d.hand_idx + 1}: ${d.action}`;
  }
  if ("Split" in e) return `Seat ${e.Split.seat + 1} splits`;
  if ("DealerDraw" in e) return `Dealer draws ${rank(e.DealerDraw.card)}`;
  const s = e.Settle;
  return `Seat ${s.seat + 1} hand ${s.hand_idx + 1}: ${OUTCOME_TEXT[s.outcome]} ${signedMoney(s.net)}`;
}

// ---- Rendering ----

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const el = (tag: string, cls: string, text = "") => {
  const node = document.createElement(tag);
  node.className = cls;
  node.textContent = text;
  return node;
};

function cardEl(c: Card | null): HTMLElement {
  // Suits are not modelled (SPEC §16.5), so every face is drawn the same way.
  return c === null ? el("span", "card back") : el("span", "card", rank(c));
}

function totalText(total: number, soft: boolean, cards: number): string {
  if (cards === 0) return "";
  return soft ? `soft ${total}` : `${total}`;
}

let frame: Frame | null = null;
let seatInfo: SeatInfo[] = [];
let holeCardFaceDown = true;

function render(f: Frame) {
  frame = f;
  const v = f.view;
  // Numbered from 0, like `chunk_id` and `round_in_chunk` in the output tables.
  $("round").textContent =
    `Chunk ${f.chunk} · Round ${v.round}${v.round_over ? " (over)" : ""} · shuffles ${v.shuffles}` +
    (f.at_end ? " · end of recording" : "");
  $("session").textContent = v.session
    ? `Session ${v.session.number} · round ${v.session.round} · started with ${money(v.session.bankroll)}`
    : "";
  $("shoe").textContent =
    `Running count ${signed(v.running_count)} · True count ${signed(Number(v.true_count.toFixed(1)))}` +
    ` · ${v.cards_remaining} cards left`;

  const dealer = $("dealer");
  dealer.replaceChildren(el("div", "label", "Dealer"));
  const dCards = el("div", "cards", "");
  v.dealer.forEach((c, i) => {
    dCards.append(cardEl(c));
    if (i === 0 && v.hole_hidden) dCards.append(cardEl(null));
  });
  dealer.append(dCards, el("div", "total", totalText(v.dealer_total, v.dealer_soft, v.dealer.length)));

  const seats = $("seats");
  seats.replaceChildren();
  v.seats.forEach((seat, s) => {
    const playedLast = v.last_seat === s && seat.last_hand !== null;
    const box = el("div", `seat${playedLast ? " current" : ""}${seat.bet === 0 ? " out" : ""}`, "");
    box.append(el("div", "label", `${playedLast ? "▸ " : ""}Seat ${s + 1}`));
    const strategy = el("div", "strategy", seatInfo[s]?.strategy ?? "");
    strategy.title = strategy.textContent ?? "";
    box.append(strategy);
    box.append(balanceEl(v, seat));
    if (seat.bet === 0) box.append(el("div", "side", "Sits this round out"));
    seat.hands.forEach((hand, i) => {
      const h = el("div", playedLast && seat.last_hand === i ? "hand current" : "hand", "");
      const cards = el("div", "cards", "");
      hand.cards.forEach((c) => cards.append(cardEl(c)));
      h.append(cards, el("div", "total", totalText(hand.total, hand.soft, hand.cards.length)));
      h.append(el("div", "bets", `Bet ${money(hand.bet)}`));
      if (hand.actions.length) h.append(actionsEl(hand));
      if (hand.outcome !== null && hand.net !== null) {
        const cls = hand.net > 0 ? "outcome win" : hand.net < 0 ? "outcome loss" : "outcome";
        h.append(el("div", cls, `${OUTCOME_TEXT[hand.outcome]} ${signedMoney(hand.net)}`));
      }
      box.append(h);
    });
    if (seat.insured !== null) box.append(insuranceEl(seat));
    if (seat.even_money !== null) box.append(el("div", "side", seat.even_money ? "Even money" : "No even money"));
    if (seat.total_net !== null && seat.bet > 0) box.append(el("div", "net", `Round net ${signedMoney(seat.total_net)}`));
    seats.append(box);
  });
  renderChart();
}

/** What a seat has, or has won when funds are unlimited. [FR-VIZ-009] */
function balanceEl(v: TableView, seat: SeatView): HTMLElement {
  if (!v.session) return el("div", "bankroll-line", `Net so far ${signedMoney(seat.balance)}`);
  const line = el("div", "bankroll-line", `Bankroll ${money(seat.balance)}`);
  if (seat.ruined) line.append(el("div", "ruined", "✕ Ruined"));
  return line;
}

/** The plays on a hand, saying where one departs from the chart. */
function actionsEl(hand: HandView): HTMLElement {
  const line = el("div", "actions", "");
  hand.actions.forEach((action, i) => {
    const play = hand.chart_plays[i];
    if (i > 0) line.append(" · ");
    line.append(play?.departs ? el("span", "departs", `≠ ${action} (chart: ${play.action})`) : action);
  });
  return line;
}

// [FR-VIZ-011]
function insuranceEl(seat: SeatView): HTMLElement {
  if (!seat.insured) return el("div", "side", "No insurance");
  const net = seat.insurance_net;
  if (net === null) return el("div", "side", `Insured for ${money(seat.insurance_bet ?? 0)}`);
  return net > 0
    ? el("div", "outcome win", `Insurance won ${signedMoney(net)}`)
    : el("div", "outcome loss", `Insurance lost ${signedMoney(net)}`);
}

// ---- Strategy chart [FR-VIZ-008] ----

const DEALER = ["2", "3", "4", "5", "6", "7", "8", "9", "T", "A"];
const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => from + i);
// Rows in the order they are drawn, each with its index in the chart's table
// and its name in a sentence.
const TABLES: { table: ChartTable; key: "hard" | "soft" | "pairs"; title: string;
                rows: { row: number; label: string; name: string }[] }[] = [
  { table: "Hard", key: "hard", title: "Hard totals",
    rows: range(4, 21).map((t) => ({ row: t - 4, label: `${t}`, name: `hard ${t}` })) },
  { table: "Soft", key: "soft", title: "Soft totals",
    rows: range(12, 21).map((t) => ({ row: t - 12, label: t === 12 ? "A,A*" : `A,${t - 11}`, name: `soft ${t}` })) },
  { table: "Pairs", key: "pairs", title: "Pairs",
    rows: [2, 3, 4, 5, 6, 7, 8, 9, 10, 1].map((v) => {
      const label = v === 1 ? "A,A" : v === 10 ? "T,T" : `${v},${v}`;
      return { row: v - 1, label, name: `a pair, ${label},` };
    }) },
];
const cellId = (c: CellRef) => `${c.table}-${c.row}-${c.col}`;

/** Follow the play, or stay on one seat. */
let pinnedSeat: number | null = null;
/** The chart the tables were last built for. */
let drawnChart: SeatChart | null = null;
let cells = new Map<string, HTMLElement>();

function buildTables(chart: SeatChart) {
  if (chart === drawnChart) return;
  drawnChart = chart;
  cells = new Map();
  const box = $("chart-tables");
  box.replaceChildren();
  // Following the play to a seat without a chart must not make the event list jump.
  const anyChart = seatInfo.some((s) => typeof s.chart !== "string");
  box.classList.toggle("reserved", anyChart);
  $("chart-legend").hidden = !anyChart;
  $("chart-legend").style.visibility = typeof chart === "string" ? "hidden" : "";
  if (typeof chart === "string") {
    box.append(el("p", "no-chart", chart === "NoChart"
      ? "No chart"
      : "This event log does not say which charts were played. Logs written by a newer bjsim do."));
    return;
  }
  for (const { table, key, title, rows } of TABLES) {
    const t = el("table", `grid ${key}`, "");
    t.append(el("caption", "", title));
    const head = el("tr", "", "");
    head.append(el("th", "", ""));
    DEALER.forEach((up, col) => {
      const th = el("th", "", up);
      cells.set(`${table}-up-${col}`, th);
      head.append(th);
    });
    t.append(head);
    for (const { row, label } of rows) {
      const tr = el("tr", "", "");
      const th = el("th", "", label);
      cells.set(`${table}-row-${row}`, th);
      tr.append(th);
      chart.Chart[key][row].forEach((code, col) => {
        const td = el("td", `code-${code[0]}`, code);
        cells.set(cellId({ table, row, col }), td);
        tr.append(td);
      });
      t.append(tr);
    }
    box.append(t);
  }
}

function renderChart() {
  if (!frame) return;
  const v = frame.view;
  const s = pinnedSeat ?? v.last_seat ?? 0;
  const info = seatInfo[s];
  const seat = v.seats[s];
  if (!info || !seat) return;
  buildTables(info.chart);

  const chart = typeof info.chart === "string" ? null : info.chart.Chart;
  const name = chart && (chart.name || chart.id);
  $("chart-source").textContent = `Seat ${s + 1} · ${info.strategy}${name ? ` · chart: ${name}` : ""}`;
  // [FR-VIZ-012]
  $("chart-file").hidden = seatInfo.every((i) => i.chart_file === null);
  $("chart-file").title = info.chart_file ?? "";
  $("chart-file").replaceChildren(el("bdi", "", info.chart_file ?? ""));

  for (const c of cells.values()) {
    c.classList.remove("used", "departed");
    c.removeAttribute("aria-current");
  }
  const line = $("chart-play");
  line.className = "chart-play";
  line.replaceChildren();
  const hand = seat.last_hand === null ? undefined : seat.hands[seat.last_hand];
  const action = hand?.actions.at(-1);
  const play = hand?.chart_plays.at(-1);
  if (!chart) return;
  if (!action || !play) {
    // [FR-BET-016]
    line.textContent = seat.bet === 0 ? "Sits this round out" : "No play yet this round";
    return;
  }

  const { cell } = play;
  const row = TABLES.find((t) => t.table === cell.table)!.rows.find((r) => r.row === cell.row)!;
  const used = cells.get(cellId(cell))!;
  used.classList.add("used");
  used.setAttribute("aria-current", "true");
  if (play.departs) used.classList.add("departed");
  cells.get(`${cell.table}-row-${cell.row}`)!.classList.add("used");
  cells.get(`${cell.table}-up-${cell.col}`)!.classList.add("used");

  const where = `Hand ${seat.last_hand! + 1}: ${row.name} against ${DEALER[cell.col]}` +
    (play.pair_by_total ? " (a pair played by its total)" : "");
  line.append(el("div", "", ""), el("div", "verdict", ""));
  line.children[0].textContent = `${where} → ${used.textContent}`;
  line.children[1].textContent = play.departs
    ? `≠ Departs from the chart: ${action}, not ${play.action}`
    : `= ${action}, as the chart says`;
  if (play.departs) line.classList.add("departs");
}

// ---- Bankroll chart [FR-VIZ-010] ----

let bankrollsKnown = true;
/** The position and choices the chart was last drawn for. */
let drawnBalance = "";

/** Fetch and draw the chart, if a round ended or was undone since the last one. */
async function renderBalance() {
  if (!frame) return;
  const svg = document.querySelector<SVGSVGElement>("#balance")!;
  const v = frame.view;
  const seat = Number($<HTMLSelectElement>("balance-seat").value);
  const scope = $<HTMLSelectElement>("balance-scope");
  scope.hidden = v.session === null;
  const latestSession = v.session !== null && scope.value === "session";
  const key = [frame.chunk, v.round, v.round_over, v.session !== null, seat, latestSession, svg.clientWidth].join();
  if (key === drawnBalance) return;
  const chart = await invoke<BalanceChart | null>("balance_chart", { seat, latestSession, width: plotWidth(svg.clientWidth) });
  if (!chart) return;
  drawnBalance = key;

  $("balance-title").textContent = v.session ? "Bankroll" : "Units won";
  const rounds = (n: number) => `${n.toLocaleString("en-US")} round${n === 1 ? "" : "s"}`;
  const ruins = chart.stretches.filter((s) => s.ruined).length;
  const sessions = chart.stretches.length;
  const summary = !v.session
    ? `${bankrollsKnown ? "Unlimited funds" : "This older log does not say if there was a bankroll"} · ${rounds(chart.to)} of this chunk`
    : latestSession
      ? `${rounds(chart.to - chart.from)}${ruins ? " · ✕ ruined" : ""}`
      : `${sessions} session${sessions === 1 ? "" : "s"}, ${ruins} ended in ruin · ${rounds(chart.to)}`;
  $("balance-note").textContent = summary;
  const now = v.seats[seat].balance;
  svg.setAttribute("aria-label", `Seat ${seat + 1}: ${summary}. Now ${money(now)}.`);
  drawBalance(svg, chart, (at) => {
    $("balance-note").textContent = at
      ? `${at.session === null ? "" : `Session ${at.session} · `}after ${rounds(at.round)}: ${money(at.balance)}`
      : summary;
  });
}

/** Redraw after a change of choice or width, leaving any error message alone. */
function redrawBalance() {
  pending = pending.then(renderBalance).catch((e) => showError(String(e)));
}

// Read out a point picked with the arrow keys, but not every round that ends.
$("balance").addEventListener("focus", () => ($("balance-note").ariaLive = "polite"));
$("balance").addEventListener("blur", () => ($("balance-note").ariaLive = "off"));
for (const id of ["balance-seat", "balance-scope"]) $(id).addEventListener("change", redrawBalance);
new ResizeObserver(redrawBalance).observe(document.querySelector("#balance")!);

function setSeats(seats: SeatInfo[]) {
  seatInfo = seats;
  pinnedSeat = null;
  const select = $<HTMLSelectElement>("chart-seat");
  select.replaceChildren(
    new Option("Follow the play", ""),
    ...seats.map((info, s) => new Option(`Seat ${s + 1} · ${info.strategy}`, `${s}`)),
  );
  select.disabled = false;
  const balance = $<HTMLSelectElement>("balance-seat");
  balance.replaceChildren(...seats.map((info, s) => new Option(`Seat ${s + 1} · ${info.strategy}`, `${s}`)));
  balance.disabled = false;
  drawnBalance = "";
}

$("chart-seat").addEventListener("change", () => {
  const value = $<HTMLSelectElement>("chart-seat").value;
  pinnedSeat = value === "" ? null : Number(value);
  renderChart();
});

const LOG_LINES = 200;

function log(events: LiveEvent[]) {
  const list = $("log");
  // At high speed only the tail of a batch can be seen anyway.
  for (const e of events.slice(-LOG_LINES)) {
    list.prepend(el("li", "", `R${e.round}  ${describe(e.event)}`));
  }
  while (list.childElementCount > LOG_LINES) list.lastElementChild?.remove();
}

function showError(message: string | null) {
  $("error").hidden = message === null;
  $("error-text").textContent = message ?? "";
  $("folder-form").hidden = true;
}

// ---- Controls ----

const button = (id: string) => $(id) as HTMLButtonElement;
const field = (id: string) => $(id) as HTMLInputElement;

let playing = false;

function updateControls() {
  const open = frame !== null;
  button("play").textContent = playing ? "Pause" : "Play";
  button("play").disabled = !open || (frame!.at_end && !playing);
  button("step").disabled = !open || playing || frame!.at_end;
  button("back").disabled = !open || playing || frame!.at_start;
  button("go").disabled = !open;
}

class OpenFailed extends Error {
  constructor(message: string, readonly needsChartFolder: boolean) {
    super(message);
  }
}

// Commands run one after another, so a reply never draws over a later one's.
let pending: Promise<void> = Promise.resolve();

function run(action: () => Promise<void>): Promise<void> {
  pending = pending.then(async () => {
    try {
      await action();
      showError(null);
    } catch (e) {
      playing = false;
      showError(e instanceof Error ? e.message : String(e));
      $("folder-form").hidden = !(e instanceof OpenFailed && e.needsChartFolder);
    }
    updateControls();
  });
  return pending;
}

const step = (count: number) =>
  run(async () => {
    const out = await invoke<Stepped>("step", { count });
    render(out.frame);
    log(out.events);
    if (out.frame.at_end) playing = false;
    await renderBalance();
  });

/** Show a position reached other than by stepping forwards. [FR-VIZ-013] */
async function moveTo(out: Moved) {
  render(out.frame);
  $("log").replaceChildren();
  log(out.log);
  await renderBalance();
}

// [FR-VIZ-006]
const back = () => run(async () => moveTo(await invoke<Moved>("back")));

// [FR-VIZ-006]
const goto = (chunk: number, round: number) =>
  run(async () => moveTo(await invoke<Moved>("goto", { chunk, round })));

function setPlaying(on: boolean) {
  playing = on;
  updateControls();
  if (on) {
    owed = 1;
    last = performance.now();
    void tick();
  }
}

// One step call per frame at most; faster speeds play several events per call.
const MIN_TICK_MS = 16;
// The most time a slow step is made up for, so play never runs on in a burst.
const MAX_CATCH_UP_MS = 250;
let timer: number | undefined;
/** Events due by the clock and not yet played, in fractions too: timers are late
 *  and whole events per tick would round the speed. */
let owed = 0;
let last = 0;

async function tick() {
  clearTimeout(timer);
  if (!playing) return;
  const speed = Number($<HTMLSelectElement>("speed").value);
  const now = performance.now();
  owed += (speed * Math.min(now - last, Math.max(MAX_CATCH_UP_MS, 1000 / speed))) / 1000;
  last = now;
  const count = Math.floor(owed);
  if (count > 0) {
    owed -= count;
    await step(count);
  }
  // Pause takes effect after the step in flight; speed changes apply on the next tick.
  clearTimeout(timer);
  const due = ((1 - owed) * 1000) / speed - (performance.now() - now);
  if (playing) timer = setTimeout(tick, Math.max(MIN_TICK_MS - (performance.now() - now), due, 0));
}

/** The last file chosen, to open again once the chart folder is known. */
let chosen: { name: string; text: string } | null = null;

const open = () =>
  run(async () => {
    if (!chosen) return;
    const { name, text } = chosen;
    try {
      // An empty folder leaves it to the app where to look. [FR-VIZ-012]
      const out = await invoke<Opened>("open", { name, text, chartFolder: field("folder").value.trim() || null });
      setSeats(out.seats);
      holeCardFaceDown = out.hole_card_face_down;
      dollarsPerUnit = out.dollars_per_unit;
      bankrollsKnown = out.bankrolls_known;
      $("name").textContent = name;
      $("log").replaceChildren();
      render(out.frame);
      await renderBalance();
    } catch (e) {
      const { message, needs_chart_folder } = e as OpenError;
      throw new OpenFailed(`${name}: ${message ?? String(e)}`, needs_chart_folder);
    }
  });

field("file").addEventListener("change", async () => {
  const file = field("file").files?.[0];
  if (!file) return;
  setPlaying(false);
  chosen = { name: file.name, text: await file.text() };
  // Lets the same file be chosen again, for example after a new run.
  field("file").value = "";
  await open();
});

$("folder-form").addEventListener("submit", (ev) => {
  ev.preventDefault();
  void open();
});

button("step").addEventListener("click", () => void step(1));
button("back").addEventListener("click", () => void back());
button("play").addEventListener("click", () => setPlaying(!playing));
$("goto").addEventListener("submit", (ev) => {
  ev.preventDefault();
  setPlaying(false);
  void goto(field("chunk").valueAsNumber, field("to-round").valueAsNumber);
});
