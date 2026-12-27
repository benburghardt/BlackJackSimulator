//! Excel summary workbook writer. [FR-IO-008]
//!
//! Produces `summary.xlsx` with the seven sheets defined in SPEC §9.4.

use std::path::Path;

use rust_xlsxwriter::{
    ConditionalFormat3ColorScale, ConditionalFormatType, Format, Workbook, Worksheet,
};

use bj_sim::aggregator::{SeatAccumulator, WelfordAccumulator};
use bj_sim::excel_aggregator::{
    dealer_up_label, index_to_class, ExcelAccumulator, NUM_CLASSES,
    NUM_DEALER_UP,
};
use bj_sim::manifest::Manifest;

use crate::error::IoError;

/// Write the summary workbook with all §9.4 sheets. [FR-IO-008]
pub fn write_summary(
    path: &Path,
    manifest: &Manifest,
    seat_accumulators: &[SeatAccumulator],
    excel_accumulators: &[ExcelAccumulator],
    config_toml: &str,
) -> Result<(), IoError> {
    let mut workbook = Workbook::new();

    write_overview_sheet(&mut workbook, manifest, seat_accumulators)?;
    write_compare_sheet(&mut workbook, seat_accumulators, &manifest.seats)?;

    // One EV_by_situation sheet per seat. [FR-IO-011]
    for (i, ea) in excel_accumulators.iter().enumerate() {
        let strategy_id = &manifest.seats[i].strategy_id;
        write_ev_by_situation_sheet(&mut workbook, ea, strategy_id, i)?;
    }

    // Action_EV only for explore seats. [FR-IO-012]
    for (i, ea) in excel_accumulators.iter().enumerate() {
        if ea.action_ev.is_some() {
            let strategy_id = &manifest.seats[i].strategy_id;
            write_action_ev_sheet(&mut workbook, ea, strategy_id, i)?;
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

    let pct = pct_fmt();
    let d6 = dec6_fmt();

    for (i, acc) in seats.iter().enumerate() {
        let row = (i + 1) as u32;
        let ms = &manifest.seats[i];
        let total_hands = acc.total_hands.max(1) as f64;

        sheet.write_number(row, 0, i as f64)?;
        sheet.write_string(row, 1, &ms.strategy_id)?;
        sheet.write_number(row, 2, acc.total_rounds as f64)?;
        sheet.write_number(row, 3, acc.total_hands as f64)?;
        sheet.write_number_with_format(row, 4, acc.total_wagered, &dec4_fmt())?;
        sheet.write_number_with_format(row, 5, acc.net.mean, &d6)?;

        // Return/initial bet: total net / total initial bets [FR-BET-008]
        let return_per_bet = acc.net.mean / acc.mean_initial_bet();
        sheet.write_number_with_format(row, 6, return_per_bet, &d6)?;

        // Return/unit wagered
        let return_per_wagered = if acc.total_wagered > 0.0 {
            (acc.net.mean * acc.total_rounds as f64) / acc.total_wagered
        } else {
            0.0
        };
        sheet.write_number_with_format(row, 7, return_per_wagered, &d6)?;

        sheet.write_number_with_format(row, 8, acc.net.std_dev(), &d6)?;
        let ci_half = acc.mean_net_ci_half();
        sheet.write_number_with_format(row, 9, acc.net.mean - ci_half, &d6)?;
        sheet.write_number_with_format(row, 10, acc.net.mean + ci_half, &d6)?;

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

/// Compare sheet: pairwise return differences with CIs. [FR-IO-010]
fn write_compare_sheet(
    workbook: &mut Workbook,
    seats: &[SeatAccumulator],
    manifest_seats: &[bj_sim::manifest::ManifestSeat],
) -> Result<(), IoError> {
    let sheet = workbook.add_worksheet();
    sheet.set_name("Compare")?;

    let headers = [
        "Seat A",
        "Strategy A",
        "Seat B",
        "Strategy B",
        "Mean Diff (A−B)",
        "CI Lower",
        "CI Upper",
        "Significant?",
    ];
    write_header_row(sheet, 0, &headers)?;

    let d6 = dec6_fmt();
    let mut row = 1u32;

    for i in 0..seats.len() {
        for j in (i + 1)..seats.len() {
            let diff = seats[i].net.mean - seats[j].net.mean;

            // Approximate CI for difference of means:
            // SE(diff) = sqrt(var_i/n_i + var_j/n_j)
            let se_diff = {
                let var_i = if seats[i].net.count >= 2 {
                    seats[i].net.sample_variance() / seats[i].net.count as f64
                } else {
                    0.0
                };
                let var_j = if seats[j].net.count >= 2 {
                    seats[j].net.sample_variance() / seats[j].net.count as f64
                } else {
                    0.0
                };
                (var_i + var_j).sqrt()
            };

            let ci_half = 1.96 * se_diff;
            let ci_lower = diff - ci_half;
            let ci_upper = diff + ci_half;
            let significant = ci_lower > 0.0 || ci_upper < 0.0;

            sheet.write_number(row, 0, i as f64)?;
            sheet.write_string(row, 1, &manifest_seats[i].strategy_id)?;
            sheet.write_number(row, 2, j as f64)?;
            sheet.write_string(row, 3, &manifest_seats[j].strategy_id)?;
            sheet.write_number_with_format(row, 4, diff, &d6)?;
            sheet.write_number_with_format(row, 5, ci_lower, &d6)?;
            sheet.write_number_with_format(row, 6, ci_upper, &d6)?;
            sheet.write_string(
                row,
                7,
                if significant {
                    "Yes"
                } else {
                    "Not significant"
                },
            )?;

            row += 1;
        }
    }

    for c in 0..headers.len() as u16 {
        sheet.set_column_width(c, 16)?;
    }

    Ok(())
}

/// EV_by_situation sheet: grid of mean net by (start_class × dealer_up). [FR-IO-011]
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
    sheet.write_string_with_format(0, 0, "Start Class", &hdr)?;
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

/// Action_EV sheet for explore seats: mean net per (situation, action). [FR-IO-012]
fn write_action_ev_sheet(
    workbook: &mut Workbook,
    ea: &ExcelAccumulator,
    strategy_id: &str,
    seat_idx: usize,
) -> Result<(), IoError> {
    let aev = match &ea.action_ev {
        Some(a) => a,
        None => return Ok(()),
    };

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

    // Header
    let headers_row = [
        "Start Class",
        "Dealer Up",
        "Hit EV",
        "Hit N",
        "Stand EV",
        "Stand N",
        "Double EV",
        "Double N",
        "Split EV",
        "Split N",
        "Surrender EV",
        "Surrender N",
    ];
    for (c, h) in headers_row.iter().enumerate() {
        sheet.write_string_with_format(0, c as u16, *h, &hdr)?;
    }

    let mut row = 1u32;
    for class_idx in 0..NUM_CLASSES {
        for (d_col, cell) in aev[class_idx].iter().enumerate() {
            // Only write rows that have data
            let has_data = cell.iter().any(|acc| acc.count > 0);
            if !has_data {
                continue;
            }

            sheet.write_string(row, 0, index_to_class(class_idx))?;
            sheet.write_string(row, 1, dealer_up_label(d_col))?;

            for (a, acc) in cell.iter().enumerate() {
                let ev_col = (2 + a * 2) as u16;
                let n_col = (3 + a * 2) as u16;
                if acc.count > 0 {
                    sheet.write_number_with_format(row, ev_col, acc.mean, &d6)?;
                    sheet.write_number(row, n_col, acc.count as f64)?;
                }
            }
            row += 1;
        }
    }

    for c in 0..headers_row.len() as u16 {
        sheet.set_column_width(c, 14)?;
    }

    Ok(())
}

/// Count_buckets sheet: return by integer true-count bucket. [FR-IO-013]
fn write_count_buckets_sheet(
    workbook: &mut Workbook,
    excel_accumulators: &[ExcelAccumulator],
    manifest: &Manifest,
) -> Result<(), IoError> {
    let sheet = workbook.add_worksheet();
    sheet.set_name("Count_buckets")?;

    let d6 = dec6_fmt();
    let hdr = header_fmt();

    // Collect all unique TC buckets across all seats.
    let mut all_buckets: Vec<i16> = excel_accumulators
        .iter()
        .flat_map(|ea| ea.count_buckets.keys().copied())
        .collect();
    all_buckets.sort();
    all_buckets.dedup();

    // Header
    sheet.write_string_with_format(0, 0, "TC Bucket", &hdr)?;
    for (i, ms) in manifest.seats.iter().enumerate() {
        let mean_col = (1 + i * 3) as u16;
        let ci_col = (2 + i * 3) as u16;
        let n_col = (3 + i * 3) as u16;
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
    }

    for (r, &bucket) in all_buckets.iter().enumerate() {
        let row = (r + 1) as u32;
        sheet.write_number(row, 0, bucket as f64)?;

        for (i, ea) in excel_accumulators.iter().enumerate() {
            let mean_col = (1 + i * 3) as u16;
            let ci_col = (2 + i * 3) as u16;
            let n_col = (3 + i * 3) as u16;

            if let Some(acc) = ea.count_buckets.get(&bucket) {
                if acc.count > 0 {
                    sheet.write_number_with_format(row, mean_col, acc.mean, &d6)?;
                    sheet.write_number_with_format(row, ci_col, acc.ci_95_half(), &d6)?;
                    sheet.write_number(row, n_col, acc.count as f64)?;
                }
            }
        }
    }

    // Set column widths
    sheet.set_column_width(0, 12)?;
    for i in 0..manifest.seats.len() {
        for offset in 0..3 {
            sheet.set_column_width((1 + i * 3 + offset) as u16, 16)?;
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
    ];
    headers.extend(metrics);
    write_header_row(sheet, 0, &headers)?;

    let d6 = dec6_fmt();
    let first_metric = 1 + keys.len() as u16;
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
            let ci = acc.mean_net_ci_half();
            // The return and its CI are per initial bet. The CI takes the mean bet
            // as given, which is exact for flat bets only. [FR-BET-008]
            let bet = acc.mean_initial_bet();
            let per_wagered = if acc.total_wagered > 0.0 {
                acc.net.mean * acc.total_rounds as f64 / acc.total_wagered
            } else {
                0.0
            };
            sheet.write_number(row, c, seat as f64)?;
            sheet.write_string(row, c + 1, &p.strategy_ids[seat])?;
            sheet.write_number(row, c + 2, acc.total_rounds as f64)?;
            sheet.write_number_with_format(row, c + 3, acc.net.mean / bet, &d6)?;
            sheet.write_number_with_format(row, c + 4, per_wagered, &d6)?;
            sheet.write_number_with_format(row, c + 5, acc.net.std_dev(), &d6)?;
            sheet.write_number_with_format(row, c + 6, (acc.net.mean - ci) / bet, &d6)?;
            sheet.write_number_with_format(row, c + 7, (acc.net.mean + ci) / bet, &d6)?;
            // Whether the CI on the return excludes 0.
            let sig = acc.net.mean - ci > 0.0 || acc.net.mean + ci < 0.0;
            sheet.write_string(row, c + 8, if sig { "yes" } else { "not significant" })?;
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

    sheet.set_column_width(0, 80)?;

    Ok(())
}
