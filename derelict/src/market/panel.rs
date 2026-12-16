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

use super::sell::{KindLine, index_badge, kind_lines, price_run, sellable};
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
        commands
            .spawn_scene(bsn! {
                SelectionMark
                @ui::outline_overlay(ui::SELECTED_FILL, ui::ACCENT)
                Children [ @ui::text(label, ui::font::TINY, ui::TEXT) ]
            })
            .insert(ChildOf(entity));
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
        let mut parts: Vec<Part> = vec![Box::new(tab_row(*tab))];
        match *tab {
            HubTab::Sell => sell_parts(&mut parts, catalog, &profile, &selection, &quote),
            HubTab::Vendor => vendor_parts(&mut parts, catalog, &tuning.0, &profile, &stock),
            HubTab::Market => market_parts(&mut parts, catalog, &profile),
        }
        // One scene per child, in order, so they land under the slot in that order.
        for part in parts {
            commands.spawn_scene(part).insert(ChildOf(slot));
        }
    }
}

/// One child of the market column.
type Part = Box<dyn Scene>;

/// A text line, boxed as a [`Part`].
fn text_part(value: impl Into<String>, size: f32, color: Color) -> Part {
    Box::new(ui::text(value, size, color))
}

/// A text line `top` px below the previous one.
fn text_below(value: &'static str, size: f32, color: Color, top: f32) -> impl Scene {
    bsn! {
        @ui::text(value, size, color)
        Node { margin: {UiRect::top(px(top))} }
    }
}

/// A small text button that writes `action` when clicked.
fn small_button(label: &'static str, action: MarketAction) -> impl Scene {
    bsn! {
        @ui::small_button(label, ui::TEXT)
        on(ui::write_on_click(action))
    }
}

/// The `to stash` button on a bulk line: [`MarketAction::ToStash`]. It works on every
/// click, whatever is selected, and doesn't pass the click on to its line (which would
/// toggle the line's sale selection too).
fn to_stash_button(uid: ItemUid) -> impl Scene {
    bsn! {
        @ui::small_button("to stash", ui::GOOD)
        on(move |mut click: On<PointerClick>, mut actions: MessageWriter<MarketAction>| {
            click.propagate(false);
            if click.button == PointerButton::Primary {
                actions.write(MarketAction::ToStash { uid });
            }
        })
    }
}

/// SELL, VENDOR, MARKET, `active` underlined.
fn tab_row(active: HubTab) -> impl Scene {
    let tabs: Vec<_> = HubTab::ALL
        .into_iter()
        .map(|tab| {
            bsn! {
                @ui::tab(tab.title(), tab == active)
                on(ui::write_on_click(MarketAction::Tab(tab)))
            }
        })
        .collect();
    bsn! {
        @ui::cluster(6.0)
        Node { margin: {UiRect::bottom(px(6))} }
        Children [ {tabs} ]
    }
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

fn sell_parts(
    parts: &mut Vec<Part>,
    catalog: &ItemCatalog,
    profile: &Profile,
    selection: &Selection,
    quote: &SellQuote,
) {
    let available = sellable(profile, catalog);

    // Bulk storage, clickable.
    let bulk_value: u64 = profile.bulk.iter().map(|i| catalog.value_of(i)).sum();
    parts.push(text_part(
        format!("BULK STORAGE   {bulk_value} cr"),
        ui::font::BODY,
        ui::ACCENT,
    ));
    if profile.bulk.is_empty() {
        parts.push(text_part(
            "Empty. Hand-carry loot and stash overflow land here.",
            ui::font::SMALL,
            ui::DIM,
        ));
    }
    for item in profile.bulk.iter().take(MAX_BULK_LINES) {
        let def = catalog.def_of(item);
        let name = def.map_or_else(|| item.def.to_string(), |def| def.name.clone());
        let selected = selection.count(Source::Bulk, item.uid);
        let label = match selected {
            Some(n) if n < item.count => format!("[{n}/{}] {name}", item.count),
            Some(_) => format!("[x] {name} x {}", item.count),
            None => format!("[ ] {name} x {}", item.count),
        };
        let uid = item.uid;
        let sellable_here = available
            .iter()
            .any(|a| a.source == Source::Bulk && a.item.uid == uid);
        parts.push(Box::new(bulk_line(BulkLine {
            name,
            label,
            value: catalog.value_of(item),
            selected: selected.is_some(),
            // Grid items (overflow, or bought with a full stash) can go back into the
            // stash; hand-carry items only ever live here.
            overflow: def.is_some_and(|def| def.size.is_some()),
            toggle: sellable_here.then(|| (item.def.to_string(), uid)),
            uid,
        })));
    }
    if profile.bulk.len() > MAX_BULK_LINES {
        parts.push(text_part(
            format!("... and {} more", profile.bulk.len() - MAX_BULK_LINES),
            ui::font::SMALL,
            ui::DIM,
        ));
    }

    // The quote.
    parts.push(Box::new(quote_title(!selection.is_empty())));
    let Some(sale) = quote.0.as_ref() else {
        parts.push(text_part(
            "Click stash items or bulk lines to select them.\n\
             Right click: every unit of that kind.",
            ui::font::SMALL,
            ui::DIM,
        ));
        return;
    };
    for kind in kind_lines(&sale.quote) {
        let (selected, total) = selection.units_of(&available, &kind.def);
        parts.push(Box::new(quote_card(
            &kind,
            name_of(catalog, &kind.def),
            selected,
            total,
        )));
    }
    parts.push(Box::new(total_row(sale.quote.total)));
    let units: u32 = sale.picks.iter().map(|p| u32::from(p.item.count)).sum();
    parts.push(Box::new(sell_button(units, sale.quote.total)));
    parts.push(text_part(
        "Each unit sold pushes its price down (that's the falling\n\
         prices above); prices recover a little every run.",
        ui::font::CAPTION,
        ui::DIM,
    ));
}

/// What a bulk storage line shows and does.
struct BulkLine {
    name: String,
    label: String,
    value: u64,
    selected: bool,
    /// A grid item, which gets a `to stash` button.
    overflow: bool,
    /// The item's kind and uid, when clicking the line selects it for sale.
    toggle: Option<(String, ItemUid)>,
    uid: ItemUid,
}

/// A bulk storage line: `[x] Copper Wire x 3` ... `36 cr  to stash`. Click toggles it
/// (right click: its whole kind) when it can be sold here.
fn bulk_line(line: BulkLine) -> impl Scene {
    let name = Name::new(format!("Bulk line {}", line.name));
    let fill = if line.selected {
        ui::SELECTED_LINE
    } else {
        Color::NONE
    };
    let label = line.label;
    let value = format!("{} cr", line.value);
    let to_stash: Vec<_> = line
        .overflow
        .then(|| to_stash_button(line.uid))
        .into_iter()
        .collect();
    let toggle = line.toggle.map(|(def, uid)| {
        on(
            move |click: On<PointerClick>, mut actions: MessageWriter<MarketAction>| {
                actions.write(match click.button {
                    PointerButton::Secondary => MarketAction::ToggleKind { def: def.clone() },
                    _ => MarketAction::Toggle {
                        source: Source::Bulk,
                        uid,
                    },
                });
            },
        )
    });
    bsn! {
        name
        @ui::row()
        Node { align_items: AlignItems::Center }
        BackgroundColor(fill)
        @{toggle}
        Children [
            @ui::text(label, ui::font::LIST, ui::TEXT)
            --
            @ui::cluster(8.0)
            Children [
                @ui::text(value, ui::font::LIST, ui::ACCENT)
                --
                {to_stash}
            ]
        ]
    }
}

/// `QUICK-SELL`, and `clear` while something is selected.
fn quote_title(clearable: bool) -> impl Scene {
    let clear: Vec<_> = clearable
        .then(|| small_button("clear", MarketAction::Clear))
        .into_iter()
        .collect();
    bsn! {
        @ui::row()
        Node { margin: {UiRect::top(px(10))} }
        Children [
            @ui::text("QUICK-SELL", ui::font::BODY, ui::GOOD)
            --
            {clear}
        ]
    }
}

/// One item kind of the quote: `10/16 x Copper Wire   v15%   -  +  all  x` over
/// `12, 12, 11, ..., 9 = 103 cr`.
fn quote_card(kind: &KindLine, name: String, selected: u32, total: u32) -> impl Scene {
    let count = if selected < total {
        format!("{selected}/{total}")
    } else {
        selected.to_string()
    };
    let title = format!("{count} x {name}");
    let badge = format!("{:.0}% {}", kind.index * 100.0, index_badge(kind.index));
    let badge_color = badge_color(kind.index);
    let prices = format!(
        "{} = {} cr",
        price_run(&kind.unit_prices, MAX_PRICES),
        kind.subtotal
    );
    let def = kind.def.clone();
    let mut buttons = vec![
        small_button(
            "-",
            MarketAction::Adjust {
                def: def.clone(),
                delta: -1,
            },
        ),
        small_button(
            "+",
            MarketAction::Adjust {
                def: def.clone(),
                delta: 1,
            },
        ),
    ];
    if selected < total {
        buttons.push(small_button(
            "all",
            MarketAction::ToggleKind { def: def.clone() },
        ));
    }
    buttons.push(small_button("x", MarketAction::Deselect { def }));
    bsn! {
        @ui::card()
        Node { flex_direction: FlexDirection::Column }
        Children [
            @ui::row()
            Children [
                @ui::cluster(10.0)
                Children [
                    @ui::text(title, ui::font::LIST, ui::TEXT)
                    --
                    @ui::text(badge, ui::font::SMALL, badge_color)
                ]
                --
                @ui::cluster(3.0)
                Children [ {buttons} ]
            ]
            --
            @ui::text(prices, ui::font::SMALL, ui::ACCENT)
        ]
    }
}

/// `TOTAL ... 103 cr`.
fn total_row(total: u64) -> impl Scene {
    let total = format!("{total} cr");
    bsn! {
        @ui::row()
        Node { margin: {UiRect::top(px(6))} }
        Children [
            @ui::text("TOTAL", ui::font::EMPHASIS, ui::TEXT)
            --
            @ui::text(total, ui::font::EMPHASIS, ui::ACCENT)
        ]
    }
}

/// `SELL 10 FOR 103 CR`: [`MarketAction::Sell`].
fn sell_button(units: u32, total: u64) -> impl Scene {
    let label = format!("SELL {units} FOR {total} CR");
    bsn! {
        @ui::button(label)
        on(ui::write_on_click(MarketAction::Sell))
    }
}

fn vendor_parts(
    parts: &mut Vec<Part>,
    catalog: &ItemCatalog,
    settings: &MarketSettings,
    profile: &Profile,
    stock: &VendorStock,
) {
    parts.push(text_part(
        format!("VENDOR   you have {} cr", profile.credits),
        ui::font::BODY,
        ui::ACCENT,
    ));
    parts.push(text_part(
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
        parts.push(Box::new(offer_card(
            name_of(catalog, &line.id),
            owned,
            price,
            price <= profile.credits,
            index,
        )));
    }
    parts.push(Box::new(text_below(
        "Bought items go to the stash (bulk storage if it is full).",
        ui::font::CAPTION,
        ui::DIM,
        8.0,
    )));
}

/// A vendor line: the item and how many you own, its price (red if you can't afford it)
/// and BUY: [`MarketAction::Buy`] of stock line `index`.
fn offer_card(name: String, owned: u32, price: u64, affordable: bool, index: usize) -> impl Scene {
    let owned = format!("you own {owned}");
    let price = format!("{price} cr");
    let price_color = if affordable { ui::ACCENT } else { ui::BAD };
    bsn! {
        @ui::card()
        Node {
            margin: {UiRect::top(px(6))},
            padding: {UiRect::axes(px(6), px(4))},
            align_items: AlignItems::Center,
        }
        Children [
            @ui::column(0.0)
            Children [
                @ui::text(name, ui::font::BODY, ui::TEXT)
                --
                @ui::text(owned, ui::font::CAPTION, ui::DIM)
            ]
            --
            @ui::cluster(12.0)
            Children [
                @ui::text(price, ui::font::BODY, price_color)
                --
                @small_button("BUY", MarketAction::Buy { index })
            ]
        ]
    }
}

fn market_parts(parts: &mut Vec<Part>, catalog: &ItemCatalog, profile: &Profile) {
    parts.push(text_part(
        "MARKET   price index, 100 = base",
        ui::font::BODY,
        ui::ACCENT,
    ));
    parts.push(text_part(
        "Oldest to now:  >  a sale,  |  a run passing.",
        ui::font::CAPTION,
        ui::DIM,
    ));
    let mut ids: Vec<&String> = profile.market.items.keys().collect();
    ids.sort_by_key(|id| name_of(catalog, id));
    if ids.is_empty() {
        parts.push(text_part(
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
        parts.push(Box::new(market_line(name_of(catalog, id), now, trend)));
    }
    parts.push(Box::new(text_below(
        "Selling pushes an item's price down (and, a little, items\n\
         like it). Each run, prices recover half the way to base.",
        ui::font::CAPTION,
        ui::DIM,
        8.0,
    )));
}

/// An item's price index now (`61% v`) over its `trend`.
fn market_line(name: String, now: f32, trend: String) -> impl Scene {
    let index = format!("{:.0}% {}", now * 100.0, index_badge(now));
    let index_color = badge_color(now);
    bsn! {
        @ui::column(0.0)
        Node { margin: {UiRect::top(px(4))} }
        Children [
            @ui::row()
            Children [
                @ui::text(name, ui::font::LIST, ui::TEXT)
                --
                @ui::text(index, ui::font::LIST, index_color)
            ]
            --
            @ui::text(trend, ui::font::CAPTION, ui::DIM)
        ]
    }
}

/// The market column as a scene: a [`ui::section`] of [`PANEL_WIDTH`].
pub fn panel() -> impl Scene {
    bsn! {
        @ui::section()
        Node { width: {px(PANEL_WIDTH)} }
    }
}
