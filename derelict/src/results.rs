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

    commands
        .spawn((
            ResultsScreen,
            DespawnOnExit(RunState::Results),
            ui::screen("Results", ui::PANEL_BACKGROUND),
        ))
        .with_children(|screen| {
            screen.spawn(ui::text(headline, ui::font::HEADLINE, color));
            screen.spawn(ui::text(subtitle, ui::font::EMPHASIS, ui::TEXT));
            screen.spawn(ui::text(
                format!(
                    "Run time {}    |    Seed {}",
                    ui::clock(report.duration_secs),
                    report.seed
                ),
                ui::font::BODY,
                ui::DIM,
            ));
            screen.spawn(ui::section(520.0)).with_children(|list| {
                report_lines(list, catalog, &report);
            });
            screen.spawn(ui::button("CONTINUE  [Enter]")).observe(
                |_: On<PointerClick>, mut next: ResMut<NextState<RunState>>| {
                    next.set(RunState::Hub);
                },
            );
        });
}

fn report_lines(list: &mut ChildSpawnerCommands, catalog: &ItemCatalog, report: &RunReport) {
    if report.lines.is_empty() {
        list.spawn(ui::text("No items.", ui::font::BODY, ui::DIM));
        return;
    }
    let (heading, color) = match report.outcome {
        RunOutcome::Extracted => ("BANKED", ui::GOOD),
        RunOutcome::Died(_) => ("LOST", ui::BAD),
    };
    list.spawn(ui::text(heading, ui::font::HEADING, color));
    for line in report.lines.iter().take(MAX_LINES) {
        list.spawn(ui::row()).with_children(|row| {
            // Loaners went back to the ship: dimmed, with no value (they count in neither
            // total). See "Loaners" in `profile`.
            if line.fate == ItemFate::Returned {
                row.spawn(ui::text(line_name(catalog, line), ui::font::BODY, ui::DIM));
                row.spawn(ui::text("returned to ship", ui::font::BODY, ui::DIM));
                return;
            }
            row.spawn(ui::text(line_name(catalog, line), ui::font::BODY, ui::TEXT));
            let fate = match line.fate {
                ItemFate::Stash => "stash",
                ItemFate::Bulk => "bulk",
                ItemFate::Lost => "lost",
                ItemFate::Returned => "returned",
            };
            row.spawn(ui::text(
                format!("{} cr  {fate}", catalog.value_of(&line.item)),
                ui::font::BODY,
                ui::ACCENT,
            ));
        });
    }
    if report.lines.len() > MAX_LINES {
        list.spawn(ui::text(
            format!("... and {} more", report.lines.len() - MAX_LINES),
            ui::font::LIST,
            ui::DIM,
        ));
    }
    let total = match report.outcome {
        RunOutcome::Extracted => {
            report.value(catalog, ItemFate::Stash) + report.value(catalog, ItemFate::Bulk)
        }
        RunOutcome::Died(_) => report.value(catalog, ItemFate::Lost),
    };
    list.spawn(ui::row()).with_children(|row| {
        row.spawn(ui::text("Total", ui::font::EMPHASIS, ui::TEXT));
        row.spawn(ui::text(format!("{total} cr"), ui::font::EMPHASIS, color));
    });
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
