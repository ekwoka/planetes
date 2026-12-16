//! The results screen after a run: extracted or failed, every item banked (to the stash
//! or bulk) or lost with its value, loaners (the free kit) dimmed as returned to the
//! ship, the run's time and seed, and **Continue** (or Enter) back to the hub.
//!
//! It shows the [`RunReport`] the run loop left behind; the profile was already updated
//! (and saved) as the state was entered.

use bevy::prelude::*;
use planetes_items::ItemCatalog;
use planetes_vitals::DamageKind;

use crate::catalog::Catalog;
use crate::profile::{ItemFate, ReportLine, RunOutcome, RunReport};
use crate::run::RunState;
use planetes_ui as ui;

/// Most item lines shown before "... and N more".
const MAX_LINES: usize = 16;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(RunState::Results), spawn_results)
        .add_systems(
            Update,
            continue_on_enter.run_if(in_state(RunState::Results)),
        );
}

/// The results screen's root node.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct ResultsScreen;

fn continue_on_enter(keys: Res<ButtonInput<KeyCode>>, mut next: ResMut<NextState<RunState>>) {
    if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter) {
        next.set(RunState::Hub);
    }
}

/// What a death was caused by, for the headline.
pub fn cause_text(cause: DamageKind) -> &'static str {
    match cause {
        DamageKind::Suffocation => "Suffocated",
        DamageKind::Electrical => "Electrocuted",
        DamageKind::Impact => "Crushed",
        DamageKind::Generic => "Killed",
    }
}

fn spawn_results(report: Option<Res<RunReport>>, catalog: Catalog, mut commands: Commands) {
    let catalog = catalog.get();
    let Some(report) = report else {
        // Nothing to show (shouldn't happen): straight back to the hub.
        commands.queue(|world: &mut World| {
            world
                .resource_mut::<NextState<RunState>>()
                .set(RunState::Hub);
        });
        return;
    };
    let (headline, color, subtitle) = match report.outcome {
        RunOutcome::Extracted => ("EXTRACTED", ui::GOOD, "The ship made it out.".to_owned()),
        RunOutcome::Died(cause) => (
            "RUN FAILED",
            ui::BAD,
            format!("{}. Your loadout and the hold are lost.", cause_text(cause)),
        ),
    };

    let run_line = format!(
        "Run time {}    |    Seed {}",
        ui::clock(report.duration_secs),
        report.seed
    );
    let lines = report_lines(catalog, &report);
    commands.spawn_scene(bsn! {
        ResultsScreen
        DespawnOnExit::<RunState>(RunState::Results)
        @ui::screen("Results", ui::PANEL_BACKGROUND)
        Children [
            @ui::screen_content()
            Children [
                @ui::text(headline, ui::font::HEADLINE, color)
                --
                @ui::text(subtitle, ui::font::EMPHASIS, ui::TEXT)
                --
                @ui::text(run_line, ui::font::BODY, ui::DIM)
                --
                @ui::section()
                Node { min_width: {px(520)} }
                Children [ {lines} ]
                --
                @ui::button("CONTINUE  [Enter]")
                on(|_: On<PointerClick>, mut next: ResMut<NextState<RunState>>| {
                    next.set(RunState::Hub);
                })
            ]
        ]
    });
}

/// The report's lines, for the results section: a heading, a row per item (up to
/// [`MAX_LINES`]) and the total.
fn report_lines(catalog: &ItemCatalog, report: &RunReport) -> Vec<Box<dyn Scene>> {
    if report.lines.is_empty() {
        return vec![Box::new(ui::text("No items.", ui::font::BODY, ui::DIM))];
    }
    let (heading, color) = match report.outcome {
        RunOutcome::Extracted => ("BANKED", ui::GOOD),
        RunOutcome::Died(_) => ("LOST", ui::BAD),
    };
    let mut lines: Vec<Box<dyn Scene>> =
        vec![Box::new(ui::text(heading, ui::font::HEADING, color))];
    for line in report.lines.iter().take(MAX_LINES) {
        let name = line_name(catalog, line);
        // Loaners went back to the ship: dimmed, with no value (they count in neither
        // total). See "Loaners" in `profile`.
        let (name_color, detail, detail_color) = if line.fate == ItemFate::Returned {
            (ui::DIM, "returned to ship".to_owned(), ui::DIM)
        } else {
            let fate = match line.fate {
                ItemFate::Stash => "stash",
                ItemFate::Bulk => "bulk",
                ItemFate::Lost => "lost",
                ItemFate::Returned => "returned",
            };
            (
                ui::TEXT,
                format!("{} cr  {fate}", catalog.value_of(&line.item)),
                ui::ACCENT,
            )
        };
        lines.push(Box::new(bsn! {
            @ui::row()
            Children [
                @ui::text(name, ui::font::BODY, name_color)
                --
                @ui::text(detail, ui::font::BODY, detail_color)
            ]
        }));
    }
    if report.lines.len() > MAX_LINES {
        lines.push(Box::new(ui::text(
            format!("... and {} more", report.lines.len() - MAX_LINES),
            ui::font::LIST,
            ui::DIM,
        )));
    }
    let total = match report.outcome {
        RunOutcome::Extracted => {
            report.value(catalog, ItemFate::Stash) + report.value(catalog, ItemFate::Bulk)
        }
        RunOutcome::Died(_) => report.value(catalog, ItemFate::Lost),
    };
    let total = format!("{total} cr");
    lines.push(Box::new(bsn! {
        @ui::row()
        Children [
            @ui::text("Total", ui::font::EMPHASIS, ui::TEXT)
            --
            @ui::text(total, ui::font::EMPHASIS, color)
        ]
    }));
    lines
}

fn line_name(catalog: &ItemCatalog, line: &ReportLine) -> String {
    let name = catalog
        .def_of(&line.item)
        .map_or_else(|| line.item.def.to_string(), |def| def.name.clone());
    if line.item.count > 1 {
        format!("{name} x {}", line.item.count)
    } else {
        name
    }
}
