// Draws the `TableView` that `bj_sim::live` rebuilds from game events.
// All table state comes from Rust; this file only renders it and drives the
// step/play/jump controls. [FR-VIZ-003] [FR-VIZ-004] [FR-VIZ-005]

import { invoke } from "@tauri-apps/api/core";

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
interface HandView {
  cards: Card[]; total: number; soft: boolean; actions: Action[];
  outcome: Outcome | null; net: number | null;
}
interface SeatView {
  hands: HandView[]; insured: boolean | null; even_money: boolean | null;
  insurance_net: number | null; total_net: number | null;
}
interface TableView {
  round: number; dealer: Card[]; dealer_total: number; hole_hidden: boolean;
  seats: SeatView[]; round_over: boolean; shuffles: number;
  running_count: number; true_count: number; cards_remaining: number;
}
interface Frame { chunk: number; view: TableView; at_start: boolean; at_end: boolean }
interface Opened { seats: string[]; frame: Frame }
interface Moved { events: LiveEvent[]; frame: Frame }

// ---- Formatting ----

const RANKS = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "T", "J", "Q", "K"];
const rank = (c: Card) => RANKS[c] ?? "?";
const signed = (n: number) => (n > 0 ? `+${n}` : `${n}`);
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
  if ("BetPlaced" in e) {
    const b = e.BetPlaced;
    return b.amount > 0 ? `Seat ${b.seat + 1} bets ${b.amount}` : `Seat ${b.seat + 1} sits out`;
  }
  if ("Deal" in e) {
    // The log must not give away a face-down card.
    const card = e.Deal.to === "DealerHole" && view?.hole_hidden ? "▮" : rank(e.Deal.card);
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
  return `Seat ${s.seat + 1} hand ${s.hand_idx + 1}: ${OUTCOME_TEXT[s.outcome]} ${signed(s.net)}`;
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

let view: TableView | null = null;
let frame: Frame | null = null;
let seatNames: string[] = [];

function render(f: Frame) {
  frame = f;
  const v = (view = f.view);
  // Numbered from 0, like `chunk_id` and `round_in_chunk` in the output tables.
  $("round").textContent =
    `Chunk ${f.chunk} · Round ${v.round}${v.round_over ? " (over)" : ""} · shuffles ${v.shuffles}` +
    (f.at_end ? " · end of recording" : "");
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
  dealer.append(dCards, el("div", "total", totalText(v.dealer_total, false, v.dealer.length)));

  const seats = $("seats");
  seats.replaceChildren();
  v.seats.forEach((seat, s) => {
    const box = el("div", "seat", "");
    box.append(el("div", "label", `Seat ${s + 1}`));
    box.append(el("div", "strategy", seatNames[s] ?? ""));
    for (const hand of seat.hands) {
      const h = el("div", "hand", "");
      const cards = el("div", "cards", "");
      hand.cards.forEach((c) => cards.append(cardEl(c)));
      h.append(cards, el("div", "total", totalText(hand.total, hand.soft, hand.cards.length)));
      if (hand.actions.length) h.append(el("div", "actions", hand.actions.join(" · ")));
      if (hand.outcome !== null && hand.net !== null) {
        const cls = hand.net > 0 ? "outcome win" : hand.net < 0 ? "outcome loss" : "outcome";
        h.append(el("div", cls, `${OUTCOME_TEXT[hand.outcome]} ${signed(hand.net)}`));
      }
      box.append(h);
    }
    if (seat.insured !== null) box.append(el("div", "side", seat.insured ? "Insured" : "No insurance"));
    if (seat.even_money !== null) box.append(el("div", "side", seat.even_money ? "Even money" : "No even money"));
    if (seat.total_net !== null) box.append(el("div", "net", `Round net ${signed(seat.total_net)}`));
    seats.append(box);
  });
}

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
  const p = $("error");
  p.hidden = message === null;
  p.textContent = message ?? "";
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

// Commands run one after another, so a reply never draws over a later one's.
let pending: Promise<void> = Promise.resolve();

function run(action: () => Promise<void>): Promise<void> {
  pending = pending.then(async () => {
    try {
      await action();
      showError(null);
    } catch (e) {
      playing = false;
      showError(String(e));
    }
    updateControls();
  });
  return pending;
}

const step = (count: number) =>
  run(async () => {
    const out = await invoke<Moved>("step", { count });
    render(out.frame);
    log(out.events);
    if (out.frame.at_end) playing = false;
  });

// [FR-VIZ-006]
const back = () =>
  run(async () => {
    render(await invoke<Frame>("back"));
    $("log").firstElementChild?.remove();
  });

// [FR-VIZ-006]
const goto = (chunk: number, round: number) =>
  run(async () => {
    const out = await invoke<Moved>("goto", { chunk, round });
    $("log").replaceChildren();
    render(out.frame);
    log(out.events);
  });

function setPlaying(on: boolean) {
  playing = on;
  updateControls();
  if (on) void tick();
}

// One step call per frame at most; faster speeds play several events per call.
const MIN_TICK_MS = 16;
let timer: number | undefined;

async function tick() {
  clearTimeout(timer);
  if (!playing) return;
  const speed = Number(($("speed") as HTMLSelectElement).value);
  const interval = Math.max(1000 / speed, MIN_TICK_MS);
  const count = Math.max(1, Math.round((speed * interval) / 1000));
  const started = performance.now();
  await step(count);
  // Pause takes effect after the step in flight; speed changes apply on the next tick.
  clearTimeout(timer);
  if (playing) timer = setTimeout(tick, Math.max(0, interval - (performance.now() - started)));
}

field("file").addEventListener("change", () => {
  const file = field("file").files?.[0];
  if (!file) return;
  setPlaying(false);
  void run(async () => {
    try {
      const out = await invoke<Opened>("open", { name: file.name, text: await file.text() });
      seatNames = out.seats;
      $("name").textContent = file.name;
      $("log").replaceChildren();
      render(out.frame);
    } catch (e) {
      throw `${file.name}: ${String(e)}`;
    } finally {
      // Lets the same file be chosen again, for example after a new run.
      field("file").value = "";
    }
  });
});

button("step").addEventListener("click", () => void step(1));
button("back").addEventListener("click", () => void back());
button("play").addEventListener("click", () => setPlaying(!playing));
$("goto").addEventListener("submit", (ev) => {
  ev.preventDefault();
  setPlaying(false);
  void goto(field("chunk").valueAsNumber, field("to-round").valueAsNumber);
});
