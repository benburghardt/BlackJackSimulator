// Draws the `TableView` that `bj_sim::live` rebuilds from game events.
// All table state comes from Rust; this file only renders it and drives the
// step/play controls. [FR-VIZ-003] [FR-VIZ-004] [FR-VIZ-005]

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

interface LiveEvent { round: number; event: GameEvent }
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
interface StepOut { events: LiveEvent[]; view: TableView }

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

function render(v: TableView) {
  $("round").textContent =
    `Round ${v.round + 1}${v.round_over ? " (over)" : ""} · shuffles ${v.shuffles}`;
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
    list.prepend(el("li", "", `R${e.round + 1}  ${describe(e.event)}`));
  }
  while (list.childElementCount > LOG_LINES) list.lastElementChild?.remove();
}

function showError(message: string | null) {
  const p = $("error");
  p.hidden = message === null;
  p.textContent = message ?? "";
}

// ---- Controls ----

let playing = false;

async function step(count: number) {
  try {
    const out = await invoke<StepOut>("step", { count });
    view = out.view;
    log(out.events);
    render(out.view);
  } catch (e) {
    setPlaying(false);
    showError(String(e));
  }
}

function setPlaying(on: boolean) {
  playing = on;
  $("play").textContent = on ? "Pause" : "Play";
  ($("step") as HTMLButtonElement).disabled = on;
  if (on) void tick();
}

// One step call per frame at most; faster speeds play several events per call.
const MIN_TICK_MS = 16;

async function tick() {
  if (!playing) return;
  const speed = Number(($("speed") as HTMLSelectElement).value);
  const interval = Math.max(1000 / speed, MIN_TICK_MS);
  const count = Math.max(1, Math.round((speed * interval) / 1000));
  const started = performance.now();
  await step(count);
  // Pause takes effect after the step in flight; speed changes apply on the next tick.
  if (playing) setTimeout(tick, Math.max(0, interval - (performance.now() - started)));
}

$("file").addEventListener("change", async (ev) => {
  const file = (ev.target as HTMLInputElement).files?.[0];
  if (!file) return;
  setPlaying(false);
  try {
    view = await invoke<TableView>("open_experiment", { text: await file.text() });
    showError(null);
    $("name").textContent = file.name;
    $("log").replaceChildren();
    ($("step") as HTMLButtonElement).disabled = false;
    ($("play") as HTMLButtonElement).disabled = false;
    render(view);
  } catch (e) {
    showError(`${file.name}: ${String(e)}`);
  }
});

$("step").addEventListener("click", () => void step(1));
$("play").addEventListener("click", () => setPlaying(!playing));
