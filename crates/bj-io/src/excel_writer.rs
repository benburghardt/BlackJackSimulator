//! Excel summary workbook writer. [FR-IO-008]
//!
//! Produces `summary.xlsx` with the sheets of SPEC §9.4.

use std::path::Path;

use rust_xlsxwriter::{
    ConditionalFormat3ColorScale, ConditionalFormatType, Format, Note, Workbook, Worksheet,
};

use bj_sim::aggregator::{Estimate, SeatAccumulator, WelfordAccumulator};
use bj_sim::excel_aggregator::{
    class_cards, dealer_up_label, index_to_class, ExcelAccumulator, Ranking, Verdict, NUM_ACTIONS,
    NUM_CLASSES, NUM_DEALER_UP,
};
use bj_sim::manifest::Manifest;
use bj_sim::FirstPlays;

use crate::error::IoError;

/// Write the summary workbook with all §9.4 sheets. [FR-IO-008]
pub fn write_summary(
    path: &Path,
    manifest: &Manifest,
    seat_accumulators: &[SeatAccumulator],
    excel_accumulators: &[ExcelAccumulator],
    first_plays: &[FirstPlays],
    config_toml: &str,
) -> Result<(), IoError> {
    let mut workbook = Workbook::new();

    write_overview_sheet(&mut workbook, manifest, seat_accumulators)?;
    write_betting_sheet(&mut workbook, manifest, seat_accumulators)?;
    write_compare_sheet(&mut workbook, seat_accumulators, excel_accumulators, &manifest.seats)?;

    // One EV_seat<i>_<strategy> sheet per seat. [FR-IO-011]
    for (i, ea) in excel_accumulators.iter().enumerate() {
        let strategy_id = &manifest.seats[i].strategy_id;
        write_ev_by_situation_sheet(&mut workbook, ea, strategy_id, i)?;
    }

    // ActionEV_s<i>_<strategy> only for explore seats. [FR-IO-012]
    for (i, ea) in excel_accumulators.iter().enumerate() {
        if ea.action_ev.is_some() {
            let strategy_id = &manifest.seats[i].strategy_id;
            write_action_ev_sheet(&mut workbook, ea, strategy_id, i, &first_plays[i])?;
        }
    }

    write_count_buckets_sheet(&mut workbook, excel_accumulators, manifest)?;

    // A plain run is a sweep of one point. [FR-IO-015]
    let strategy_ids: Vec<String> = manifest.seats.iter().map(|s| s.strategy_id.clone()).collect();
    let single = SweepSheetPoint {
        config_id: manifest.experiment.config_id,
        params: &[],
        strategy_ids: &strategy_ids,
        seats: seat_accumulators,
        sit_out: allows_sitting_out(manifest),
    };
    write_sweep_sheet(&mut workbook, &[], std::slice::from_ref(&single))?;
    write_config_sheet(&mut workbook, Some(manifest), config_toml)?;

    workbook.save(path)?;
    Ok(())
}

// --- Format helpers ---

fn pct_fmt() -> Format {
    Format::new().set_num_format("0.00%")
}

fn dec6_fmt() -> Format {
    Format::new().set_num_format("0.000000")
}

fn dec4_fmt() -> Format {
    Format::new().set_num_format("0.0000")
}

fn header_fmt() -> Format {
    Format::new().set_bold()
}

fn write_header_row(sheet: &mut Worksheet, row: u32, headers: &[&str]) -> Result<(), IoError> {
    let fmt = header_fmt();
    for (c, h) in headers.iter().enumerate() {
        sheet.write_string_with_format(row, c as u16, *h, &fmt)?;
    }
    Ok(())
}

/// [FR-BET-016]
fn allows_sitting_out(manifest: &Manifest) -> bool {
    manifest.seats.iter().any(|s| s.sit_out.is_some())
}

/// Say on a header that its column is per round at the table. [FR-BET-016]
fn note_table_rounds(sheet: &mut Worksheet, columns: &[u16]) -> Result<(), IoError> {
    for &col in columns {
        let note = Note::new(
            "Of all rounds the seat was at the table with money, those it sat out by choice included. The \
             Betting sheet has the rounds played and the net of those.",
        );
        sheet.insert_note(0, col, &note.set_width(260).set_height(80))?;
    }
    Ok(())
}

// --- Sheet writers ---

/// Overview sheet: per-seat statistics and outcome rates. [FR-IO-009]
fn write_overview_sheet(
    workbook: &mut Workbook,
    manifest: &Manifest,
    seats: &[SeatAccumulator],
) -> Result<(), IoError> {
    let sheet = workbook.add_worksheet();
    sheet.set_name("Overview")?;

    let headers = [
        "Seat",
        "Strategy",
        "Rounds",
        "Hands",
        "Wagered",
        "Mean Net",
        "Return/Initial Bet",
        "Return/Unit Wagered",
        "Std Dev",
        "95% CI Lower",
        "95% CI Upper",
        "Win Rate",
        "Loss Rate",
        "Push Rate",
        "Blackjack Rate",
        "Bust Rate",
        "Surrender Rate",
        "Dealer BJ Loss Rate",
        "Double Freq",
        "Split Freq",
        "Insurance Taken",
        "Insurance Won",
        "Book Agreement",
        "basic_computed Agreement",
        "Shoes",
        "Mean Net/Shoe",
        "Net/Shoe 95% CI Lower",
        "Net/Shoe 95% CI Upper",
    ];
    write_header_row(sheet, 0, &headers)?;
    if allows_sitting_out(manifest) {
        note_table_rounds(sheet, &[2, 5, 8, 9, 10])?;
    }

    let pct = pct_fmt();
    let d6 = dec6_fmt();

    for (i, acc) in seats.iter().enumerate() {
        let row = (i + 1) as u32;
        let ms = &manifest.seats[i];
        let total_hands = acc.total_hands.max(1) as f64;
        let net = acc.table_net(); // [FR-BET-016]

        sheet.write_number(row, 0, i as f64)?;
        sheet.write_string(row, 1, &ms.strategy_id)?;
        sheet.write_number(row, 2, acc.table_rounds() as f64)?;
        sheet.write_number(row, 3, acc.total_hands as f64)?;
        sheet.write_number_with_format(row, 4, acc.total_wagered, &dec4_fmt())?;
        sheet.write_number_with_format(row, 5, net.mean, &d6)?;

        // A seat that sat out every round has no returns. [FR-BET-016]
        if acc.total_rounds > 0 {
            // Return/initial bet: total net / total initial bets [FR-BET-008]
            let return_per_bet = acc.net.mean / acc.mean_initial_bet();
            sheet.write_number_with_format(row, 6, return_per_bet, &d6)?;

            // Return/unit wagered
            let return_per_wagered = (acc.net.mean * acc.total_rounds as f64) / acc.total_wagered;
            sheet.write_number_with_format(row, 7, return_per_wagered, &d6)?;
        }

        sheet.write_number_with_format(row, 8, net.std_dev(), &d6)?;
        let ci_half = acc.mean_net_ci_half();
        sheet.write_number_with_format(row, 9, net.mean - ci_half, &d6)?;
        sheet.write_number_with_format(row, 10, net.mean + ci_half, &d6)?;

        // Outcome rates (per hand)
        sheet.write_number_with_format(row, 11, acc.wins as f64 / total_hands, &pct)?;
        sheet.write_number_with_format(row, 12, acc.losses as f64 / total_hands, &pct)?;
        sheet.write_number_with_format(row, 13, acc.pushes as f64 / total_hands, &pct)?;
        sheet.write_number_with_format(row, 14, acc.blackjacks as f64 / total_hands, &pct)?;
        sheet.write_number_with_format(row, 15, acc.busts as f64 / total_hands, &pct)?;
        sheet.write_number_with_format(row, 16, acc.surrenders as f64 / total_hands, &pct)?;
        sheet.write_number_with_format(row, 17, acc.dealer_bj_losses as f64 / total_hands, &pct)?;

        // Action frequencies (per hand)
        sheet.write_number_with_format(row, 18, acc.doubles as f64 / total_hands, &pct)?;
        sheet.write_number_with_format(row, 19, acc.splits as f64 / total_hands, &pct)?;

        // Insurance
        sheet.write_number(row, 20, acc.insurance_taken as f64)?;
        sheet.write_number(row, 21, acc.insurance_won as f64)?;

        // Agreement with the reference charts [FR-IO-009] [FR-IO-018]
        let rate = |same: u64, compared: u64| same as f64 / compared.max(1) as f64;
        sheet.write_number_with_format(row, 22, rate(acc.book_agreements, acc.book_comparisons), &pct)?;
        sheet.write_number_with_format(row, 23, rate(acc.basic_agreements, acc.basic_comparisons), &pct)?;

        // Net per completed shoe [FR-STRAT-025]
        let shoe_ci_half = acc.shoe_net.ci_95_half();
        sheet.write_number(row, 24, acc.shoe_net.count as f64)?;
        sheet.write_number_with_format(row, 25, acc.shoe_net.mean, &d6)?;
        sheet.write_number_with_format(row, 26, acc.shoe_net.mean - shoe_ci_half, &d6)?;
        sheet.write_number_with_format(row, 27, acc.shoe_net.mean + shoe_ci_half, &d6)?;
    }

    // Auto-fit column widths.
    for c in 0..headers.len() as u16 {
        sheet.set_column_width(c, 16)?;
    }

    Ok(())
}

/// Betting sheet: return per initial bet, N0, SCORE and the results of the
/// bankroll sessions, with their intervals. Cells of results that do not apply
/// are empty. [FR-IO-021]
fn write_betting_sheet(
    workbook: &mut Workbook,
    manifest: &Manifest,
    seats: &[SeatAccumulator],
) -> Result<(), IoError> {
    let sheet = workbook.add_worksheet();
    sheet.set_name("Betting")?;

    let dollars = manifest.experiment.dollars_per_unit;
    let mut headers: Vec<String> =
        ["Seat", "Strategy", "Rounds", "Mean Initial Bet"].map(String::from).to_vec();
    for name in ["Return/Initial Bet", "N0", "SCORE"] {
        headers.extend([name.to_string(), format!("{name} CI Lower"), format!("{name} CI Upper")]);
    }
    headers.extend(["Sessions", "Mean Rounds/Session"].map(String::from));
    for name in ["Risk of Ruin", "Mean Drawdown"] {
        headers.extend([name.to_string(), format!("{name} CI Lower"), format!("{name} CI Upper")]);
    }
    if dollars.is_some() {
        // [FR-BET-010]
        headers.extend(["Mean Net ($)", "Mean Initial Bet ($)", "Mean Drawdown ($)"].map(String::from));
    }
    // [FR-BET-016]
    let sit_out_col = headers.len() as u16;
    let sit_out = allows_sitting_out(manifest);
    if sit_out {
        headers.extend(["Rounds Played", "Rounds Sat Out", "Share Played", "Net/Round Played"].map(String::from));
        headers.extend(["Net/Round Played CI Lower", "Net/Round Played CI Upper"].map(String::from));
    }
    write_header_row(sheet, 0, &headers.iter().map(String::as_str).collect::<Vec<_>>())?;
    if sit_out {
        note_table_rounds(sheet, &[2, 7, 10])?;
    }

    let (d6, d4, pct) = (dec6_fmt(), dec4_fmt(), pct_fmt());
    for (i, acc) in seats.iter().enumerate() {
        let row = i as u32 + 1;
        let sessions = &acc.sessions;
        sheet.write_number(row, 0, i as f64)?;
        sheet.write_string(row, 1, &manifest.seats[i].strategy_id)?;
        sheet.write_number(row, 2, acc.table_rounds() as f64)?;
        if acc.total_rounds > 0 {
            sheet.write_number_with_format(row, 3, acc.mean_initial_bet(), &d6)?;
        }
        write_estimate(sheet, row, 4, acc.return_per_initial_bet(), &d6)?;
        write_estimate(sheet, row, 7, acc.n0(), &d4)?;
        write_estimate(sheet, row, 10, acc.score(), &d4)?;
        if sessions.count() > 0 {
            sheet.write_number(row, 13, sessions.count() as f64)?;
            sheet.write_number_with_format(row, 14, sessions.per_round.x / sessions.count() as f64, &d4)?;
        }
        write_estimate(sheet, row, 15, sessions.risk_of_ruin(), &pct)?;
        write_estimate(sheet, row, 18, sessions.mean_drawdown(), &d4)?;
        if let Some(per_unit) = dollars {
            sheet.write_number_with_format(row, 21, acc.table_net().mean * per_unit, &d4)?;
            sheet.write_number_with_format(row, 22, acc.mean_initial_bet() * per_unit, &d4)?;
            if let Some(drawdown) = sessions.mean_drawdown() {
                sheet.write_number_with_format(row, 23, drawdown.value * per_unit, &d4)?;
            }
        }
        if sit_out {
            let share = acc.total_rounds as f64 / acc.table_rounds().max(1) as f64;
            sheet.write_number(row, sit_out_col, acc.total_rounds as f64)?;
            sheet.write_number(row, sit_out_col + 1, acc.rounds_sat_out as f64)?;
            sheet.write_number_with_format(row, sit_out_col + 2, share, &pct)?;
            write_estimate(sheet, row, sit_out_col + 3, acc.net_per_round_played(), &d6)?;
        }
    }
    for c in 0..headers.len() as u16 {
        sheet.set_column_width(c, 18)?;
    }
    sheet.set_freeze_panes(1, 0)?;
    Ok(())
}

/// A result and the ends of its interval in three cells, empty where missing.
fn write_estimate(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    estimate: Option<Estimate>,
    format: &Format,
) -> Result<(), IoError> {
    let Some(e) = estimate else { return Ok(()) };
    for (c, value) in [Some(e.value), e.ci_95_lower, e.ci_95_upper].into_iter().enumerate() {
        if let Some(value) = value {
            sheet.write_number_with_format(row, col + c as u16, value, format)?;
        }
    }
    Ok(())
}

/// Compare sheet: pairwise differences in return per initial bet, with intervals
/// that take in how the seats at one table win and lose together. [FR-IO-010]
fn write_compare_sheet(
    workbook: &mut Workbook,
    seats: &[SeatAccumulator],
    excel_accumulators: &[ExcelAccumulator],
    manifest_seats: &[bj_sim::manifest::ManifestSeat],
) -> Result<(), IoError> {
    let sheet = workbook.add_worksheet();
    sheet.set_name("Compare")?;

    let headers = [
        "Seat A",
        "Strategy A",
        "Seat B",
        "Strategy B",
        "Return Diff (A−B)",
        "CI Lower",
        "CI Upper",
        "Significant?",
    ];
    write_header_row(sheet, 0, &headers)?;

    let d6 = dec6_fmt();
    let mut row = 1u32;
    for i in 0..seats.len() {
        for (pair, j) in excel_accumulators[i].pairs.iter().zip(i + 1..) {
            let difference = pair.difference(seats[i].bet_samples(), seats[j].bet_samples());
            sheet.write_number(row, 0, i as f64)?;
            sheet.write_string(row, 1, &manifest_seats[i].strategy_id)?;
            sheet.write_number(row, 2, j as f64)?;
            sheet.write_string(row, 3, &manifest_seats[j].strategy_id)?;
            write_estimate(sheet, row, 4, difference, &d6)?;
            let significant = difference.is_some_and(excludes_zero);
            sheet.write_string(row, 7, if significant { "Yes" } else { "Not significant" })?;
            row += 1;
        }
    }

    for c in 0..headers.len() as u16 {
        sheet.set_column_width(c, 16)?;
    }

    Ok(())
}

fn excludes_zero(e: Estimate) -> bool {
    e.ci_95_lower.is_some_and(|l| l > 0.0) || e.ci_95_upper.is_some_and(|u| u < 0.0)
}

/// EV_seat<i>_<strategy> sheet: grid of mean net by (start_class × dealer_up), with
/// the number of samples in a second grid beside it. [FR-IO-011]
fn write_ev_by_situation_sheet(
    workbook: &mut Workbook,
    ea: &ExcelAccumulator,
    strategy_id: &str,
    seat_idx: usize,
) -> Result<(), IoError> {
    let name = format!("EV_seat{seat_idx}_{strategy_id}");
    // Sheet name max 31 chars
    let name = if name.len() > 31 {
        name[..31].to_string()
    } else {
        name
    };
    let sheet = workbook.add_worksheet();
    sheet.set_name(&name)?;

    let d6 = dec6_fmt();
    let hdr = header_fmt();

    // Header row: blank + dealer up columns
    const N_COL: u16 = NUM_DEALER_UP as u16 + 3;
    sheet.write_string_with_format(0, 0, "Start Class", &hdr)?;
    for col in 0..NUM_DEALER_UP {
        sheet.write_string_with_format(0, N_COL + col as u16, format!("N {}", dealer_up_label(col)), &hdr)?;
    }
    sheet.write_string_with_format(0, N_COL + NUM_DEALER_UP as u16, "N Overall", &hdr)?;
    for col in 0..NUM_DEALER_UP {
        sheet.write_string_with_format(0, (col + 1) as u16, dealer_up_label(col), &hdr)?;
    }
    sheet.write_string_with_format(0, (NUM_DEALER_UP + 1) as u16, "Overall", &hdr)?;

    // Data rows
    for class_idx in 0..NUM_CLASSES {
        let row = (class_idx + 1) as u32;
        sheet.write_string(row, 0, index_to_class(class_idx))?;

        let mut overall = WelfordAccumulator::new();

        for (d_col, acc) in ea.situation_net[class_idx].iter().enumerate() {
            if acc.count > 0 {
                sheet.write_number_with_format(row, (d_col + 1) as u16, acc.mean, &d6)?;
                sheet.write_number(row, N_COL + d_col as u16, acc.count as f64)?;
                overall.merge(acc);
            }
        }

        if overall.count > 0 {
            sheet.write_number_with_format(
                row,
                (NUM_DEALER_UP + 1) as u16,
                overall.mean,
                &d6,
            )?;
            sheet.write_number(row, N_COL + NUM_DEALER_UP as u16, overall.count as f64)?;
        }
    }

    // Green–red conditional formatting on the data cells.
    let first_data_row = 1u32;
    let last_data_row = NUM_CLASSES as u32;
    let first_data_col = 1u16;
    let last_data_col = NUM_DEALER_UP as u16;

    let cf = ConditionalFormat3ColorScale::new()
        .set_minimum(ConditionalFormatType::Lowest, 0)
        .set_minimum_color(rust_xlsxwriter::Color::Red)
        .set_midpoint(ConditionalFormatType::Number, 0.0)
        .set_midpoint_color(rust_xlsxwriter::Color::White)
        .set_maximum(ConditionalFormatType::Highest, 0)
        .set_maximum_color(rust_xlsxwriter::Color::Green);

    sheet.add_conditional_format(
        first_data_row,
        first_data_col,
        last_data_row,
        last_data_col,
        &cf,
    )?;

    sheet.set_column_width(0, 12)?;
    for c in 1..=(NUM_DEALER_UP + 1) as u16 {
        sheet.set_column_width(c, 12)?;
    }

    Ok(())
}

const ACTION_NAMES: [&str; NUM_ACTIONS] = ["Hit", "Stand", "Double", "Split", "Surrender"];

const BEST_ACTION_NOTE: &str = "The action with the highest EV in this run. A question mark means that \
    the run cannot tell yet: the 95% interval of another legal action overlaps, or one was played \
    fewer than 100 times. These are the results of the plays this seat made, each followed by its \
    base strategy. They can be compared across actions because the seat picks its first play at \
    random. When the plays that follow are not those of a good strategy, nothing is ranked: the \
    highest EV may then belong to a play that is only good for a player who goes on badly.";

/// ActionEV_s<i>_<strategy> sheet for explore seats: the result of each action in each
/// situation, the best one, and whether each chart plays it. A base without a chart
/// leaves its column empty, and a poor one all of these. [FR-IO-012]
fn write_action_ev_sheet(
    workbook: &mut Workbook,
    ea: &ExcelAccumulator,
    strategy_id: &str,
    seat_idx: usize,
    first_plays: &FirstPlays,
) -> Result<(), IoError> {
    let name = format!("ActionEV_s{seat_idx}_{strategy_id}");
    let name = if name.len() > 31 {
        name[..31].to_string()
    } else {
        name
    };
    let sheet = workbook.add_worksheet();
    sheet.set_name(&name)?;

    let d6 = dec6_fmt();
    let hdr = header_fmt();

    let mut headers = vec!["Start Class".to_string(), "Dealer Up".to_string()];
    for name in ACTION_NAMES.into_iter().chain(["Decline Surrender"]) {
        headers.extend(["EV", "CI±", "N"].map(|what| format!("{name} {what}")));
    }
    let best_col = headers.len() as u16;
    headers.extend(["Best Action", "Best Is Clear"].map(String::from));
    headers.extend(FirstPlays::CHARTS.iter().map(|name| format!("Matches {name}")));
    for (c, h) in headers.iter().enumerate() {
        sheet.write_string_with_format(0, c as u16, h, &hdr)?;
    }
    sheet.insert_note(0, best_col, &Note::new(BEST_ACTION_NOTE).set_width(360).set_height(200))?;

    let mut row = 1u32;
    for class_idx in 0..NUM_CLASSES {
        let Some(cards) = class_cards(class_idx) else { continue };
        for d_col in 0..NUM_DEALER_UP {
            // Only write rows that have data
            let results = ea.action_results(class_idx, d_col);
            if results.iter().all(Option::is_none) {
                continue;
            }

            sheet.write_string(row, 0, index_to_class(class_idx))?;
            sheet.write_string(row, 1, dealer_up_label(d_col))?;
            for (a, result) in results.iter().enumerate() {
                let Some(result) = result else { continue };
                let col = (2 + a * 3) as u16;
                sheet.write_number_with_format(row, col, result.ev, &d6)?;
                if let Some(half) = result.ci_95_half {
                    sheet.write_number_with_format(row, col + 1, half, &d6)?;
                }
                sheet.write_number(row, col + 2, result.count as f64)?;
            }

            if let Some(reason) = first_plays.unranked() {
                sheet.write_string(row, best_col + 1, format!("Not ranked: {reason}"))?;
                row += 1;
                continue;
            }
            let ranking = Ranking::new(&results, first_plays.legal(cards, d_col));
            if let Some(best) = ranking.best {
                let doubt = if ranking.verdict == Verdict::Clear { "" } else { "?" };
                sheet.write_string(row, best_col, format!("{}{doubt}", ACTION_NAMES[best]))?;
            }
            sheet.write_string(row, best_col + 1, match ranking.verdict {
                Verdict::Clear => "Yes",
                Verdict::Overlap => "No: intervals overlap",
                Verdict::FewSamples => "No: few samples",
            })?;
            for (i, play) in first_plays.plays(cards, d_col).into_iter().enumerate() {
                let Some(play) = play else { continue };
                sheet.write_string(row, best_col + 2 + i as u16, match ranking.agrees_with(play) {
                    Some(true) => "Yes",
                    Some(false) => "No",
                    None => "Unclear",
                })?;
            }
            row += 1;
        }
    }

    for c in 0..headers.len() as u16 {
        sheet.set_column_width(c, 14)?;
    }
    sheet.set_column_width(best_col + 1, 30)?;

    Ok(())
}

/// Count_buckets sheet: return per initial bet, and the bets, by integer
/// true-count bucket, and where seats may sit out how often they did. [FR-IO-013]
/// [FR-IO-021] [FR-BET-016]
fn write_count_buckets_sheet(
    workbook: &mut Workbook,
    excel_accumulators: &[ExcelAccumulator],
    manifest: &Manifest,
) -> Result<(), IoError> {
    let sit_out = allows_sitting_out(manifest);
    let columns = 4 + sit_out as usize; // per seat
    let sheet = workbook.add_worksheet();
    sheet.set_name("Count_buckets")?;

    let d6 = dec6_fmt();
    let hdr = header_fmt();

    // Collect all unique TC buckets across all seats.
    let mut all_buckets: Vec<i16> = excel_accumulators
        .iter()
        .flat_map(|ea| ea.count_buckets.keys().chain(ea.count_sat_out.keys()).copied())
        .collect();
    all_buckets.sort();
    all_buckets.dedup();

    // Header
    sheet.write_string_with_format(0, 0, "TC Bucket", &hdr)?;
    for (i, ms) in manifest.seats.iter().enumerate() {
        let mean_col = (1 + i * columns) as u16;
        let ci_col = (2 + i * columns) as u16;
        let n_col = (3 + i * columns) as u16;
        sheet.write_string_with_format(
            0,
            mean_col,
            format!("S{} {} Mean", i, ms.strategy_id),
            &hdr,
        )?;
        sheet.write_string_with_format(
            0,
            ci_col,
            format!("S{} CI±", i),
            &hdr,
        )?;
        sheet.write_string_with_format(0, n_col, format!("S{} N", i), &hdr)?;
        sheet.write_string_with_format(0, n_col + 1, format!("S{} Mean Bet", i), &hdr)?;
        if sit_out {
            sheet.write_string_with_format(0, n_col + 2, format!("S{} N Sat Out", i), &hdr)?;
        }
    }

    for (r, &bucket) in all_buckets.iter().enumerate() {
        let row = (r + 1) as u32;
        sheet.write_number(row, 0, bucket as f64)?;

        for (i, ea) in excel_accumulators.iter().enumerate() {
            let mean_col = (1 + i * columns) as u16;
            let ci_col = (2 + i * columns) as u16;
            let n_col = (3 + i * columns) as u16;

            if let Some(acc) = ea.count_buckets.get(&bucket) {
                if acc.count > 0 {
                    sheet.write_number_with_format(row, mean_col, acc.mean, &d6)?;
                    sheet.write_number_with_format(row, ci_col, acc.ci_95_half(), &d6)?;
                    sheet.write_number(row, n_col, acc.count as f64)?;
                    sheet.write_number_with_format(row, n_col + 1, ea.count_bets[&bucket].mean, &d6)?;
                }
            }
            if sit_out {
                let rounds = ea.count_sat_out.get(&bucket).copied().unwrap_or(0);
                sheet.write_number(row, n_col + 2, rounds as f64)?;
            }
        }
    }

    // Set column widths
    sheet.set_column_width(0, 12)?;
    for i in 0..manifest.seats.len() {
        for offset in 0..columns {
            sheet.set_column_width((1 + i * columns + offset) as u16, 16)?;
        }
    }

    Ok(())
}

/// One sweep point's row group on the Sweep sheet. [FR-IO-015]
pub struct SweepSheetPoint<'a> {
    pub config_id: u32,
    /// (key, display value) for each swept key, in `keys` order.
    pub params: &'a [(String, String)],
    pub strategy_ids: &'a [String],
    pub seats: &'a [SeatAccumulator],
    /// The table lets seats sit out. [FR-BET-016]
    pub sit_out: bool,
}

/// Write the workbook for a whole sweep: `Sweep` and `Config`. [FR-IO-015]
///
/// The per-situation sheets are per run; a sweep's points each have a
/// manifest and rows of their own for that level of detail.
pub fn write_sweep_summary(
    path: &Path,
    keys: &[String],
    points: &[SweepSheetPoint],
    config_toml: &str,
) -> Result<(), IoError> {
    let mut workbook = Workbook::new();
    write_sweep_sheet(&mut workbook, keys, points)?;
    write_config_sheet(&mut workbook, None, config_toml)?;
    workbook.save(path)?;
    Ok(())
}

/// Sweep sheet: one row per (sweep point, seat). [FR-IO-015]
fn write_sweep_sheet(
    workbook: &mut Workbook,
    keys: &[String],
    points: &[SweepSheetPoint],
) -> Result<(), IoError> {
    let sheet = workbook.add_worksheet();
    sheet.set_name("Sweep")?;

    let mut headers: Vec<&str> = vec!["Config ID"];
    headers.extend(keys.iter().map(String::as_str));
    let metrics = [
        "Seat",
        "Strategy",
        "Rounds",
        "Return/Initial Bet",
        "Return/Unit Wagered",
        "Std Dev",
        "95% CI Lower",
        "95% CI Upper",
        "Significant",
        "Mean Initial Bet",
        "SCORE",
        "Risk of Ruin",
        "Mean Drawdown",
    ];
    headers.extend(metrics);
    let first_metric = 1 + keys.len() as u16;
    let sit_out = points.iter().any(|p| p.sit_out);
    if sit_out {
        headers.push("Rounds Sat Out");
    }
    write_header_row(sheet, 0, &headers)?;
    if sit_out {
        note_table_rounds(sheet, &[first_metric + 2, first_metric + 5, first_metric + 10])?;
    }

    let d6 = dec6_fmt();
    let mut row = 1u32;
    for p in points {
        for (seat, acc) in p.seats.iter().enumerate() {
            sheet.write_number(row, 0, p.config_id as f64)?;
            for (k, (_, v)) in p.params.iter().enumerate() {
                let col = 1 + k as u16;
                match v.parse::<f64>() {
                    Ok(n) => sheet.write_number(row, col, n)?,
                    Err(_) => sheet.write_string(row, col, v)?,
                };
            }
            let c = first_metric;
            // `None` for a seat that sat out every round. [FR-BET-016]
            let per_wagered =
                (acc.total_rounds > 0).then(|| acc.net.mean * acc.total_rounds as f64 / acc.total_wagered);
            let value = |e: Option<Estimate>| e.map(|e| e.value);
            sheet.write_number(row, c, seat as f64)?;
            sheet.write_string(row, c + 1, &p.strategy_ids[seat])?;
            sheet.write_number(row, c + 2, acc.table_rounds() as f64)?;
            sheet.write_number_with_format(row, c + 5, acc.table_net().std_dev(), &d6)?;
            if sit_out {
                sheet.write_number(row, c + 13, acc.rounds_sat_out as f64)?;
            }
            // The interval counts the spread of the bets as well as of the nets.
            // [FR-IO-021]
            let ret = acc.return_per_initial_bet();
            if let Some(ret) = ret {
                sheet.write_string(row, c + 8, if excludes_zero(ret) { "yes" } else { "not significant" })?;
            }
            for (col, number) in [
                (3, value(ret)),
                (4, per_wagered),
                (6, ret.and_then(|e| e.ci_95_lower)),
                (7, ret.and_then(|e| e.ci_95_upper)),
                (9, ret.map(|_| acc.mean_initial_bet())),
                (10, value(acc.score())),
                (11, value(acc.sessions.risk_of_ruin())),
                (12, value(acc.sessions.mean_drawdown())),
            ] {
                if let Some(number) = number {
                    sheet.write_number_with_format(row, c + col, number, &d6)?;
                }
            }
            row += 1;
        }
    }

    for c in 0..headers.len() as u16 {
        sheet.set_column_width(c, 18)?;
    }
    sheet.set_freeze_panes(1, 0)?;
    Ok(())
}

/// Config sheet: manifest JSON + config TOML dump. [FR-IO-014]
fn write_config_sheet(
    workbook: &mut Workbook,
    manifest: Option<&Manifest>,
    config_toml: &str,
) -> Result<(), IoError> {
    let sheet = workbook.add_worksheet();
    sheet.set_name("Config")?;

    let hdr = header_fmt();

    let mut toml_start = 0u32;
    if let Some(manifest) = manifest {
        sheet.write_string_with_format(0, 0, "Manifest JSON", &hdr)?;
        let manifest_json = manifest.to_json();
        for (i, line) in manifest_json.lines().enumerate() {
            sheet.write_string((i + 1) as u32, 0, line)?;
        }
        toml_start = manifest_json.lines().count() as u32 + 3;
    }
    sheet.write_string_with_format(toml_start, 0, "Config TOML", &hdr)?;
    for (i, line) in config_toml.lines().enumerate() {
        sheet.write_string(toml_start + 1 + i as u32, 0, line)?;
    }
    // [FR-IO-025]
    if let Some(resolved) = manifest.and_then(|m| m.resolved_config.as_ref()) {
        let start = toml_start + config_toml.lines().count() as u32 + 2;
        sheet.write_string_with_format(start, 0, "Resolved config TOML", &hdr)?;
        for (i, line) in resolved.to_string().lines().enumerate() {
            sheet.write_string(start + 1 + i as u32, 0, line)?;
        }
    }

    sheet.set_column_width(0, 80)?;

    Ok(())
}
