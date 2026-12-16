//! The hub's market column: three tabs (SELL, VENDOR, MARKET), the click selection on the
//! stash grid and its highlight.
//!
//! The hub spawns an empty [`MarketPanelSlot`] as its right-hand column; `sync_panel`
//! fills it, and refills it whenever what it shows changes (the profile, the selection,
//! the quote, the tab). Every button and clickable line only writes a [`MarketAction`];
//! the market plugin applies them (see the [module docs](super)).
//!
//! - **SELL**: bulk storage as clickable lines (a grid item, which overflowed the stash or
//!   was bought with it full, also gets a `to stash` button: [`MarketAction::ToStash`]),
//!   then the selection's quote, one block per item kind: how many of how many are
//!   selected, the kind's price index against base (`v15%`: 15% under base), every unit's
//!   price in sale order (so the in-batch pressure shows: `12, 12, 11, 11, ...`), the
//!   subtotal, and `-` `+` `all` `x` to change it; then the total and the SELL button.
//! - **VENDOR**: the [`VendorStock`] lines with their price now, how many you own, and BUY.
//! - **MARKET**: every tracked item's index over the last [`HISTORY_POINTS`] market
//!   changes (`100 > 61 | 80 | 90`: `>` a sale, `|` a run passing), and the index now.
//!
//! [`HISTORY_POINTS`]: super::HISTORY_POINTS

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use planetes_items::{ItemCatalog, ItemUid};
use planetes_market::MarketSettings;

use super::sell::{Avail, KindLine, index_badge, kind_lines, price_run, sellable};
use super::{MarketAction, Selection, SellQuote, Source, VendorStock};
use crate::catalog::Catalog;
use crate::inventory::moves::Area;
use crate::inventory::screen::{DragState, HoveredBlock, handle_pointer};
use crate::inventory::view::ItemBlock;
use crate::profile::{MarketTuning, Profile};
use crate::run::RunState;
use planetes_ui as ui;

/// Width (px) of the market column.
pub const PANEL_WIDTH: f32 = 470.0;
/// Most unit prices a sell line lists before "...".
const MAX_PRICES: usize = 9;
/// Most bulk storage lines shown.
const MAX_BULK_LINES: usize = 8;
/// A press and release closer than this (px) is a click, not a drag.
const CLICK_SLOP: f32 = 6.0;

/// The market column's tabs.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HubTab {
    #[default]
    Sell,
    Vendor,
    Market,
}

impl HubTab {
    pub const ALL: [Self; 3] = [Self::Sell, Self::Vendor, Self::Market];

    pub fn title(self) -> &'static str {
        match self {
            Self::Sell => "SELL",
            Self::Vendor => "VENDOR",
            Self::Market => "MARKET",
        }
    }

    /// The tab after this one, wrapping.
    pub fn next(self) -> Self {
        match self {
            Self::Sell => Self::Vendor,
            Self::Vendor => Self::Market,
            Self::Market => Self::Sell,
        }
    }
}

/// The hub's market column, which `sync_panel` fills.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct MarketPanelSlot;

/// The highlight over a selected stash item.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct SelectionMark;

/// The panel, the stash click selection and its highlight; needs a window and the UI.
pub fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            (select_on_click.before(handle_pointer), cycle_tab_key).run_if(in_state(RunState::Hub)),
            // After the hub rebuilt itself (its commands applied), so the slot and the
            // stash blocks these fill are the live ones.
            (sync_panel, mark_selected)
                .after(super::refresh_quote)
                .after(crate::hub::sync_hub)
                .run_if(in_state(RunState::Hub)),
        ),
    );
}

/// Click (press and release without moving) a stash item to toggle it, right click to
/// toggle its whole kind; SELL tab only. Runs before the drag code, which also sees the
/// press (and makes a no-op drag of it).
fn select_on_click(
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    hovered: Res<HoveredBlock>,
    blocks: Query<&ItemBlock>,
    drag: Res<DragState>,
    tab: Res<HubTab>,
    mut press: Local<Option<(ItemUid, Vec2)>>,
    mut actions: MessageWriter<MarketAction>,
) {
    if *tab != HubTab::Sell {
        *press = None;
        return;
    }
    let cursor = windows.iter().next().and_then(Window::cursor_position);
    let stash_block = hovered
        .0
        .and_then(|entity| blocks.get(entity).ok())
        .filter(|block| block.area == Area::Stash);
    if mouse.just_pressed(MouseButton::Left) {
        *press = stash_block.zip(cursor).map(|(block, at)| (block.uid, at));
    }
    if mouse.just_released(MouseButton::Left)
        && let Some((uid, at)) = press.take()
        && let (Some(block), Some(cursor)) = (stash_block, cursor)
        && block.uid == uid
        && cursor.distance(at) < CLICK_SLOP
    {
        actions.write(MarketAction::Toggle {
            source: Source::Stash,
            uid,
        });
    }
    if mouse.just_pressed(MouseButton::Right)
        && drag.0.is_none()
        && let Some(block) = stash_block
    {
        actions.write(MarketAction::ToggleKind {
            def: block.item.def.to_string(),
        });
    }
}

/// Tab shows the next tab.
fn cycle_tab_key(keys: Res<ButtonInput<KeyCode>>, mut tab: ResMut<HubTab>) {
    if keys.just_pressed(KeyCode::Tab) {
        *tab = tab.next();
    }
}

/// Outlines selected stash items (with `n/m` on a stack sold in part). Redone when the
/// selection changes or the stash grid is rebuilt.
fn mark_selected(
    selection: Res<Selection>,
    blocks: Query<(Entity, &ItemBlock)>,
    added: Query<(), Added<ItemBlock>>,
    marks: Query<Entity, With<SelectionMark>>,
    mut commands: Commands,
) {
    if !selection.is_changed() && added.is_empty() {
        return;
    }
    for mark in &marks {
        // Its block may have gone with a hub rebuild.
        commands.entity(mark).try_despawn();
    }
    for (entity, block) in &blocks {
        if block.area != Area::Stash {
            continue;
        }
        let Some(count) = selection.count(Source::Stash, block.uid) else {
            continue;
        };
        let label = if count < block.item.count {
            format!("{count}/{}", block.item.count)
        } else {
            String::new()
        };
        commands.spawn((
            SelectionMark,
            ChildOf(entity),
            ui::outline_overlay(ui::SELECTED_FILL, ui::ACCENT),
            children![ui::text(label, ui::font::TINY, ui::TEXT)],
        ));
    }
}

/// Fills the market column, again whenever what it shows changed.
#[allow(clippy::too_many_arguments)]
fn sync_panel(
    profile: Res<Profile>,
    catalog: Catalog,
    tuning: Res<MarketTuning>,
    selection: Res<Selection>,
    quote: Res<SellQuote>,
    stock: Res<VendorStock>,
    tab: Res<HubTab>,
    slots: Query<Entity, With<MarketPanelSlot>>,
    added: Query<(), Added<MarketPanelSlot>>,
    mut commands: Commands,
) {
    let changed = profile.is_changed()
        || selection.is_changed()
        || quote.is_changed()
        || stock.is_changed()
        || tab.is_changed()
        || !added.is_empty();
    if !changed {
        return;
    }
    let catalog = catalog.get();
    for slot in &slots {
        commands.entity(slot).despawn_related::<Children>();
        commands.entity(slot).with_children(|panel| {
            spawn_tabs(panel, *tab);
            match *tab {
                HubTab::Sell => spawn_sell(panel, catalog, &profile, &selection, &quote),
                HubTab::Vendor => spawn_vendor(panel, catalog, &tuning.0, &profile, &stock),
                HubTab::Market => spawn_market(panel, catalog, &profile),
            }
        });
    }
}

/// A small text button that writes `action` when clicked.
fn small_button(parent: &mut ChildSpawnerCommands, label: &str, action: MarketAction) {
    parent
        .spawn(ui::small_button(label, ui::TEXT))
        .observe(ui::write_on_click(action));
}

/// The `to stash` button on a bulk line: [`MarketAction::ToStash`]. It works on every
/// click, whatever is selected, and doesn't pass the click on to its line (which would
/// toggle the line's sale selection too).
fn to_stash_button(parent: &mut ChildSpawnerCommands, uid: ItemUid) {
    parent
        .spawn(ui::small_button("to stash", ui::GOOD))
        .observe(
            move |mut click: On<PointerClick>, mut actions: MessageWriter<MarketAction>| {
                click.propagate(false);
                if click.button == PointerButton::Primary {
                    actions.write(MarketAction::ToStash { uid });
                }
            },
        );
}

fn spawn_tabs(panel: &mut ChildSpawnerCommands, active: HubTab) {
    panel
        .spawn(Node {
            margin: UiRect::bottom(px(6)),
            ..ui::cluster(6.0)
        })
        .with_children(|tabs| {
            for tab in HubTab::ALL {
                tabs.spawn(ui::tab(tab.title(), tab == active))
                    .observe(ui::write_on_click(MarketAction::Tab(tab)));
            }
        });
}

fn name_of(catalog: &ItemCatalog, id: &str) -> String {
    catalog
        .get(id)
        .map_or_else(|| id.to_owned(), |def| def.name.clone())
}

fn badge_color(index: f32) -> Color {
    match index_badge(index).chars().next() {
        Some('v') => ui::BAD,
        Some('^') => ui::GOOD,
        _ => ui::DIM,
    }
}

fn spawn_sell(
    panel: &mut ChildSpawnerCommands,
    catalog: &ItemCatalog,
    profile: &Profile,
    selection: &Selection,
    quote: &SellQuote,
) {
    let available = sellable(profile, catalog);

    // Bulk storage, clickable.
    let bulk_value: u64 = profile.bulk.iter().map(|i| catalog.value_of(i)).sum();
    panel.spawn(ui::text(
        format!("BULK STORAGE   {bulk_value} cr"),
        ui::font::BODY,
        ui::ACCENT,
    ));
    if profile.bulk.is_empty() {
        panel.spawn(ui::text(
            "Empty. Hand-carry loot and stash overflow land here.",
            ui::font::SMALL,
            ui::DIM,
        ));
    }
    for item in profile.bulk.iter().take(MAX_BULK_LINES) {
        let def = catalog.def_of(item);
        let name = def.map_or_else(|| item.def.to_string(), |def| def.name.clone());
        let overflow = def.is_some_and(|def| def.size.is_some());
        let selected = selection.count(Source::Bulk, item.uid);
        let label = match selected {
            Some(n) if n < item.count => format!("[{n}/{}] {name}", item.count),
            Some(_) => format!("[x] {name} x {}", item.count),
            None => format!("[ ] {name} x {}", item.count),
        };
        let fill = if selected.is_some() {
            ui::SELECTED_LINE
        } else {
            Color::NONE
        };
        let def_id = item.def.to_string();
        let uid = item.uid;
        let sellable_here = available
            .iter()
            .any(|a| a.source == Source::Bulk && a.item.uid == uid);
        let mut line = panel.spawn((
            Name::new(format!("Bulk line {name}")),
            ui::surface(
                Node {
                    align_items: AlignItems::Center,
                    ..ui::row()
                },
                fill,
            ),
        ));
        line.with_children(|line| {
            line.spawn(ui::text(label, ui::font::LIST, ui::TEXT));
            line.spawn(ui::cluster(8.0)).with_children(|right| {
                right.spawn(ui::text(
                    format!("{} cr", catalog.value_of(item)),
                    ui::font::LIST,
                    ui::ACCENT,
                ));
                // Grid items (overflow, or bought with a full stash) can go back into
                // the stash; hand-carry items only ever live here.
                if overflow {
                    to_stash_button(right, uid);
                }
            });
        });
        if sellable_here {
            line.observe(
                move |click: On<PointerClick>, mut actions: MessageWriter<MarketAction>| {
                    actions.write(match click.button {
                        PointerButton::Secondary => MarketAction::ToggleKind {
                            def: def_id.clone(),
                        },
                        _ => MarketAction::Toggle {
                            source: Source::Bulk,
                            uid,
                        },
                    });
                },
            );
        }
    }
    if profile.bulk.len() > MAX_BULK_LINES {
        panel.spawn(ui::text(
            format!("... and {} more", profile.bulk.len() - MAX_BULK_LINES),
            ui::font::SMALL,
            ui::DIM,
        ));
    }

    // The quote.
    panel
        .spawn(Node {
            margin: UiRect::top(px(10)),
            ..ui::row()
        })
        .with_children(|title| {
            title.spawn(ui::text("QUICK-SELL", ui::font::BODY, ui::GOOD));
            if !selection.is_empty() {
                small_button(title, "clear", MarketAction::Clear);
            }
        });
    let Some(sale) = quote.0.as_ref() else {
        panel.spawn(ui::text(
            "Click stash items or bulk lines to select them.\n\
             Right click: every unit of that kind.",
            ui::font::SMALL,
            ui::DIM,
        ));
        return;
    };
    for kind in kind_lines(&sale.quote) {
        spawn_kind_line(panel, catalog, selection, &available, &kind);
    }
    panel.spawn((
        Node {
            margin: UiRect::top(px(6)),
            ..ui::row()
        },
        children![
            ui::text("TOTAL", ui::font::EMPHASIS, ui::TEXT),
            ui::text(
                format!("{} cr", sale.quote.total),
                ui::font::EMPHASIS,
                ui::ACCENT
            ),
        ],
    ));
    let units: u32 = sale.picks.iter().map(|p| u32::from(p.item.count)).sum();
    panel
        .spawn(ui::button(format!(
            "SELL {units} FOR {} CR",
            sale.quote.total
        )))
        .observe(ui::write_on_click(MarketAction::Sell));
    panel.spawn(ui::text(
        "Each unit sold pushes its price down (that's the falling\n\
         prices above); prices recover a little every run.",
        ui::font::CAPTION,
        ui::DIM,
    ));
}

/// One item kind of the quote: `10/16 x Copper Wire   v15%   -  +  all  x` over
/// `12, 12, 11, ..., 9 = 103 cr`.
fn spawn_kind_line(
    panel: &mut ChildSpawnerCommands,
    catalog: &ItemCatalog,
    selection: &Selection,
    available: &[Avail<'_>],
    kind: &KindLine,
) {
    let (selected, total) = selection.units_of(available, &kind.def);
    let name = name_of(catalog, &kind.def);
    let count = if selected < total {
        format!("{selected}/{total}")
    } else {
        selected.to_string()
    };
    panel
        .spawn(ui::card(Node {
            flex_direction: FlexDirection::Column,
            ..ui::card_node()
        }))
        .with_children(|block| {
            block.spawn(ui::row()).with_children(|row| {
                row.spawn(ui::cluster(10.0)).with_children(|left| {
                    left.spawn(ui::text(
                        format!("{count} x {name}"),
                        ui::font::LIST,
                        ui::TEXT,
                    ));
                    left.spawn(ui::text(
                        format!("{:.0}% {}", kind.index * 100.0, index_badge(kind.index)),
                        ui::font::SMALL,
                        badge_color(kind.index),
                    ));
                });
                row.spawn(ui::cluster(3.0)).with_children(|buttons| {
                    let def = kind.def.clone();
                    small_button(
                        buttons,
                        "-",
                        MarketAction::Adjust {
                            def: def.clone(),
                            delta: -1,
                        },
                    );
                    small_button(
                        buttons,
                        "+",
                        MarketAction::Adjust {
                            def: def.clone(),
                            delta: 1,
                        },
                    );
                    if selected < total {
                        small_button(
                            buttons,
                            "all",
                            MarketAction::ToggleKind { def: def.clone() },
                        );
                    }
                    small_button(buttons, "x", MarketAction::Deselect { def });
                });
            });
            block.spawn(ui::text(
                format!(
                    "{} = {} cr",
                    price_run(&kind.unit_prices, MAX_PRICES),
                    kind.subtotal
                ),
                ui::font::SMALL,
                ui::ACCENT,
            ));
        });
}

fn spawn_vendor(
    panel: &mut ChildSpawnerCommands,
    catalog: &ItemCatalog,
    settings: &MarketSettings,
    profile: &Profile,
    stock: &VendorStock,
) {
    panel.spawn(ui::text(
        format!("VENDOR   you have {} cr", profile.credits),
        ui::font::BODY,
        ui::ACCENT,
    ));
    panel.spawn(ui::text(
        "Gear for the next run. Prices follow the market up, not\n\
         down, and stay above anything you could sell it for.",
        ui::font::SMALL,
        ui::DIM,
    ));
    for (index, line) in stock.items.iter().enumerate() {
        let Some(price) = profile.vendor_price(catalog, settings, line) else {
            continue;
        };
        let owned: u32 = profile
            .stash
            .grid
            .items()
            .chain(&profile.bulk)
            .chain(profile.next_loadout.items())
            .filter(|item| item.def == line.id.as_str())
            .map(|item| u32::from(item.count))
            .sum();
        let affordable = price <= profile.credits;
        panel
            .spawn(ui::card(Node {
                margin: UiRect::top(px(6)),
                padding: UiRect::axes(px(6), px(4)),
                align_items: AlignItems::Center,
                ..ui::card_node()
            }))
            .with_children(|row| {
                row.spawn(ui::column(0.0)).with_children(|left| {
                    left.spawn(ui::text(
                        name_of(catalog, &line.id),
                        ui::font::BODY,
                        ui::TEXT,
                    ));
                    left.spawn(ui::text(
                        format!("you own {owned}"),
                        ui::font::CAPTION,
                        ui::DIM,
                    ));
                });
                row.spawn(ui::cluster(12.0)).with_children(|right| {
                    right.spawn(ui::text(
                        format!("{price} cr"),
                        ui::font::BODY,
                        if affordable { ui::ACCENT } else { ui::BAD },
                    ));
                    small_button(right, "BUY", MarketAction::Buy { index });
                });
            });
    }
    panel.spawn((
        ui::text(
            "Bought items go to the stash (bulk storage if it is full).",
            ui::font::CAPTION,
            ui::DIM,
        ),
        ui::gap_above(8.0),
    ));
}

fn spawn_market(panel: &mut ChildSpawnerCommands, catalog: &ItemCatalog, profile: &Profile) {
    panel.spawn(ui::text(
        "MARKET   price index, 100 = base",
        ui::font::BODY,
        ui::ACCENT,
    ));
    panel.spawn(ui::text(
        "Oldest to now:  >  a sale,  |  a run passing.",
        ui::font::CAPTION,
        ui::DIM,
    ));
    let mut ids: Vec<&String> = profile.market.items.keys().collect();
    ids.sort_by_key(|id| name_of(catalog, id));
    if ids.is_empty() {
        panel.spawn(ui::text(
            "Nothing sold yet: every price is at base.",
            ui::font::SMALL,
            ui::DIM,
        ));
    }
    for id in ids {
        let now = profile.market.items[id];
        let series = profile.market_history.series(id);
        let trend = series
            .iter()
            .enumerate()
            .map(|(i, (index, ticked))| {
                let sep = match (i, ticked) {
                    (0, _) => "",
                    (_, true) => " | ",
                    (_, false) => " > ",
                };
                format!("{sep}{:.0}", index * 100.0)
            })
            .collect::<String>();
        panel
            .spawn(Node {
                margin: UiRect::top(px(4)),
                ..ui::column(0.0)
            })
            .with_children(|block| {
                block.spawn(ui::row()).with_children(|row| {
                    row.spawn(ui::text(name_of(catalog, id), ui::font::LIST, ui::TEXT));
                    row.spawn(ui::text(
                        format!("{:.0}% {}", now * 100.0, index_badge(now)),
                        ui::font::LIST,
                        badge_color(now),
                    ));
                });
                block.spawn(ui::text(trend, ui::font::CAPTION, ui::DIM));
            });
    }
    panel.spawn((
        ui::text(
            "Selling pushes an item's price down (and, a little, items\n\
             like it). Each run, prices recover half the way to base.",
            ui::font::CAPTION,
            ui::DIM,
        ),
        ui::gap_above(8.0),
    ));
}

/// The market column: a section box of [`PANEL_WIDTH`], so long lines wrap.
pub fn panel_node() -> impl Bundle {
    ui::surface(
        Node {
            width: px(PANEL_WIDTH),
            ..ui::section_node()
        },
        ui::SECTION_BACKGROUND,
    )
}
