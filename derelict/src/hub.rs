//! The hub: between runs, the stash, the next run's loadout and the Deploy button.
//!
//! Gray-box: credits and run counts; the **stash** grid (10 × 20) and the **next run**'s
//! loadout ([`Profile::next_loadout`]) side by side, drawn with the inventory screen's
//! widgets and edited with the same drag and drop (see
//! [`inventory::screen`](crate::inventory::screen)): moving gear (bags, cutters,
//! consumables) into the loadout takes it out of the stash and along on the next deploy,
//! on top of the free kit; the **market column** (D6, see [`market`](crate::market)): bulk
//! storage, quick-sell, the vendor and the market view, in tabs; and **Deploy** (or
//! Enter). The screen is rebuilt whenever the profile changes, which every successful
//! move, sale and purchase does (and saves). The market column fills itself in
//! ([`market::panel`](crate::market::panel)), so it can also follow the selection.
//!
//! # What's behind it
//!
//! The hub is a UI-only screen: a nearly opaque panel over whatever the world shows. The
//! world isn't torn down between runs. The last run's player (or, at startup, a fresh one
//! on the pad) stays where it is with input off (the cursor is free outside a run, see
//! [`run`](crate::run)), and its camera draws the panel. That is the simplest robust
//! choice: there is always exactly one camera, the station and ship don't need hiding, and
//! Deploy replaces the player anyway. A 3D hub scene can come later.

use bevy::prelude::*;

use crate::catalog::Catalog;
use crate::inventory::moves::Area;
use crate::inventory::screen::NoticeLine;
use crate::inventory::view::{self, HUB_CELL, InventoryPanel};
use crate::loadout::{KIT_OXYGEN, KIT_SCANNER};
use crate::market::panel::{self, MarketPanelSlot};
use crate::profile::Profile;
use crate::run::RunState;
use planetes_ui as ui;

/// Shows the hub while [`RunState::Hub`], and handles Deploy.
pub fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (sync_hub, deploy_on_enter).run_if(in_state(RunState::Hub)),
    );
}

/// The hub's root node.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct HubScreen;

/// (Re)builds the hub when it isn't there yet or the profile changed under it. Public so
/// the market column can fill the rebuilt hub after it (see [`market::panel`]).
///
/// [`market::panel`]: crate::market::panel
pub fn sync_hub(
    profile: Res<Profile>,
    catalog: Catalog,
    screens: Query<Entity, With<HubScreen>>,
    mut commands: Commands,
) {
    if !screens.is_empty() && !profile.is_changed() {
        return;
    }
    for screen in &screens {
        commands.entity(screen).despawn();
    }
    spawn_hub(&mut commands, &profile, catalog.get());
}

fn deploy_on_enter(keys: Res<ButtonInput<KeyCode>>, mut next: ResMut<NextState<RunState>>) {
    if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter) {
        next.set(RunState::Deploying);
    }
}

fn spawn_hub(commands: &mut Commands, profile: &Profile, catalog: &planetes_items::ItemCatalog) {
    let (used, cells) = profile.stash_fill(catalog);
    let extracted = profile.runs_completed.saturating_sub(profile.deaths);
    let kit = |id: &str| {
        catalog
            .get(id)
            .map_or(id.to_owned(), |def| def.name.clone())
    };

    let stats = format!(
        "Credits {}    |    Runs {}    |    Extracted {}    |    Deaths {}",
        profile.credits, profile.runs_completed, extracted, profile.deaths
    );
    let stash_heading = format!(
        "STASH   {used}/{cells} cells   {} cr",
        profile.stash.value(catalog)
    );
    let mut stash: Vec<Box<dyn Scene>> = vec![Box::new(ui::text(
        stash_heading,
        ui::font::EMPHASIS,
        ui::GOOD,
    ))];
    if profile.stash.grid.is_empty() {
        stash.push(Box::new(ui::text(
            "Empty. Deploy, loot, and get back to the ship.",
            ui::font::SMALL,
            ui::DIM,
        )));
    }
    stash.push(Box::new(view::grid(
        catalog,
        &profile.stash.grid,
        Area::Stash,
        HUB_CELL,
    )));
    let next_heading = format!(
        "NEXT RUN   {}   {} cr",
        ui::kg(profile.next_loadout.total_mass(catalog)),
        profile.next_loadout.total_value(catalog)
    );
    let loadout = view::loadout(catalog, &profile.next_loadout, HUB_CELL);
    let free_kit = format!(
        "+ free kit at deploy: {} (belt), 1 {}\n  (on loan: back to the ship at extraction, not for sale)",
        kit(KIT_SCANNER),
        kit(KIT_OXYGEN)
    );

    commands.spawn_scene(bsn! {
        HubScreen
        DespawnOnExit::<RunState>(RunState::Hub)
        @ui::screen("Hub", ui::PANEL_BACKGROUND)
        Children [
            @ui::screen_content()
            Children [
                @ui::text("DERELICT", ui::font::DISPLAY, ui::TEXT)
                --
                @ui::text(stats, ui::font::EMPHASIS, ui::DIM)
                --
                @ui::cluster(20.0)
                Node {
                    align_items: AlignItems::FlexStart,
                    margin: {UiRect::top(px(10))},
                }
                Children [
                    // The stash.
                    InventoryPanel
                    @inventory_section()
                    Children [ {stash} ]
                    --
                    // The next run's loadout.
                    InventoryPanel
                    @inventory_section()
                    Children [
                        @ui::text(next_heading, ui::font::EMPHASIS, ui::ACCENT)
                        --
                        @ui::text(
                            "Taken along at Deploy: lost if you die, banked if you get out.",
                            ui::font::SMALL,
                            ui::DIM,
                        )
                        --
                        @{loadout}
                        --
                        @ui::text(free_kit, ui::font::SMALL, ui::DIM)
                    ]
                    --
                    // Bulk storage, quick-sell, the vendor and the market view (D6).
                    Name("Market Panel")
                    MarketPanelSlot
                    InventoryPanel
                    @panel::panel()
                ]
                --
                @ui::text(
                    "Drag between the stash and NEXT RUN  |  [R] turn while dragging  |  \
                     Shift+drag: half a stack  |  [H] split  |  [E] equip\n\
                     Click: select to sell  |  Right click: all of a kind  |  [Tab] next tab",
                    ui::font::SMALL,
                    ui::DIM,
                )
                --
                NoticeLine
                @ui::text("", ui::font::BODY, ui::ACCENT)
                --
                @ui::button("DEPLOY  [Enter]")
                on(|_: On<PointerClick>, mut next: ResMut<NextState<RunState>>| {
                    next.set(RunState::Deploying);
                })
            ]
        ]
    });
}

/// A stash or next-run column: a section box as narrow as its contents allow.
fn inventory_section() -> impl Scene {
    bsn! {
        @ui::section()
        Node { min_width: {px(0)} }
    }
}
