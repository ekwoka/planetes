//! The grid and slot widgets the inventory screen and the hub draw loadouts and the stash
//! with, in plain `bevy_ui`.
//!
//! A grid is a box of `w × h` cells ([`DropTarget`]) with every item an absolutely placed
//! block over it ([`ItemBlock`]): `w × h` cells of its footprint (turned if it is), filled
//! with its rarity's color, its name abbreviated to fit ([`abbreviate`]) and its count (or
//! a tool's charge) in the corner. A slot (hands, belt, back) is a fixed box with a caption,
//! holding one block. The pointer code ([`screen`](super::screen)) finds what is under the
//! cursor through these components, so the widgets carry everything it needs (area, uid,
//! cell size) and hold no state of their own: they are rebuilt whenever what they show
//! changes.

use bevy::prelude::*;
use planetes_inventory::{Grid, Loadout};
use planetes_items::{ItemCatalog, ItemInstance, ItemUid, Rarity};

use super::moves::Area;
use planetes_ui as ui;

/// Cell size (px) of the inventory screen during a run.
pub const RUN_CELL: f32 = 44.0;
/// Cell size (px) in the hub, where the 10 × 20 stash has to fit next to the loadout.
pub const HUB_CELL: f32 = 25.0;
/// Size (cells) of the hands and back slots.
pub const BIG_SLOT: UVec2 = UVec2::new(3, 2);
/// Size (cells) of a tool belt slot.
pub const BELT_SLOT: UVec2 = UVec2::new(2, 2);

/// Where an item can be dropped: a grid (`cells` is its size) or a slot (`cells` is one).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropTarget {
    pub area: Area,
    pub cells: UVec2,
    pub is_grid: bool,
}

/// An item drawn in a grid or slot.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct ItemBlock {
    pub area: Area,
    pub uid: ItemUid,
    pub item: ItemInstance,
    /// Its top-left cell in a grid (zero in a slot).
    pub pos: UVec2,
    /// Cells it covers as drawn: its turned footprint in a grid, one cell in a slot (where
    /// it is grabbed anywhere as a whole).
    pub cells: UVec2,
    pub rotated: bool,
    /// Pixels per cell of the widget it is drawn in.
    pub cell_px: f32,
    /// Its fill, so it can be dimmed while dragged.
    pub color: Color,
}

/// A panel of the inventory: releasing a drag over it but off any target cancels the drag
/// rather than dropping the item in the world.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct InventoryPanel;

/// The fill color of an item block of `rarity`.
pub fn rarity_color(rarity: Rarity) -> Color {
    match rarity {
        Rarity::Common => Color::srgb(0.30, 0.33, 0.37),
        Rarity::Uncommon => Color::srgb(0.16, 0.40, 0.22),
        Rarity::Rare => Color::srgb(0.16, 0.30, 0.55),
        Rarity::Exotic => Color::srgb(0.45, 0.20, 0.55),
    }
}

/// `name` in at most `max` characters: whole if it fits; else the start of each word
/// (as evenly as the room allows, the first words getting any extra); else cut.
///
/// "Copper Wire" in 6 is "CopWir", in 2 "CW"; "Scanner" in 4 is "Scan".
pub fn abbreviate(name: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if name.chars().count() <= max {
        return name.to_owned();
    }
    let words: Vec<&str> = name.split_whitespace().collect();
    if words.len() < 2 || max < words.len() {
        let source = if max < words.len() {
            words.iter().filter_map(|w| w.chars().next()).collect()
        } else {
            name.to_owned()
        };
        return source.chars().take(max).collect();
    }
    let each = max / words.len();
    let extra = max % words.len();
    words
        .iter()
        .enumerate()
        .flat_map(|(i, word)| word.chars().take(each + usize::from(i < extra)))
        .collect()
}

/// The corner text of a block: the count of a stack, or the charge of a tool that isn't
/// full, in percent (a full one shows nothing, which keeps one-cell blocks readable).
pub fn corner_text(catalog: &ItemCatalog, item: &ItemInstance) -> String {
    if item.count > 1 {
        return format!("x{}", item.count);
    }
    match (
        catalog.def_of(item).and_then(|def| def.tool),
        item.state.charge,
    ) {
        (Some(tool), Some(charge)) if tool.max_charge > 0.0 && charge < tool.max_charge => {
            format!(
                "{:.0}%",
                (charge / tool.max_charge * 100.0).clamp(0.0, 100.0)
            )
        }
        _ => String::new(),
    }
}

/// A grid widget for `grid` in `area`: its cells, then its items' blocks over them.
pub fn grid(catalog: &ItemCatalog, grid: &Grid, area: Area, cell_px: f32) -> impl Scene + use<> {
    let size = grid.size();
    let name = Name::new(format!("Grid {area:?}"));
    let target = DropTarget {
        area,
        cells: size,
        is_grid: true,
    };
    let mut children: Vec<Box<dyn Scene>> = Vec::new();
    for y in 0..size.y {
        for x in 0..size.x {
            children.push(Box::new(grid_cell(UVec2::new(x, y), cell_px)));
        }
    }
    for placement in grid.iter() {
        let cells_covered = placement.footprint(catalog);
        children.push(Box::new(item_block(
            catalog,
            ItemBlockSpec {
                area,
                item: &placement.item,
                pos: placement.pos,
                cells: cells_covered,
                draw_cells: cells_covered,
                rotated: placement.rotated,
                cell_px,
            },
        )));
    }
    bsn! {
        name
        target
        Node {
            width: {px(size.x as f32 * cell_px)},
            height: {px(size.y as f32 * cell_px)},
        }
        BackgroundColor({ui::INSET_BACKGROUND})
        Children [ {children} ]
    }
}

/// One outlined cell of a grid, at `cell`.
fn grid_cell(cell: UVec2, cell_px: f32) -> impl Scene {
    bsn! {
        Node {
            position_type: PositionType::Absolute,
            left: {px(cell.x as f32 * cell_px)},
            top: {px(cell.y as f32 * cell_px)},
            width: {px(cell_px)},
            height: {px(cell_px)},
            border: {UiRect::all(px(1))},
        }
        ~{BorderColor::all(ui::GRID_LINE)}
        ~{Pickable::IGNORE}
    }
}

struct ItemBlockSpec<'a> {
    area: Area,
    item: &'a ItemInstance,
    pos: UVec2,
    /// Cells for grabbing (see [`ItemBlock::cells`]).
    cells: UVec2,
    /// Cells drawn.
    draw_cells: UVec2,
    rotated: bool,
    cell_px: f32,
}

/// An item's block: its name (abbreviated to fit) over its corner text.
fn item_block(catalog: &ItemCatalog, spec: ItemBlockSpec) -> impl Scene + use<> {
    let def = catalog.def_of(spec.item);
    let color = rarity_color(def.map_or(Rarity::Common, |def| def.rarity));
    let name = def.map_or_else(|| spec.item.def.to_string(), |def| def.name.clone());
    let font = (spec.cell_px * 0.3).clamp(9.0, 14.0);
    // Roughly how many characters fit across the block.
    let chars = ((spec.draw_cells.x as f32 * spec.cell_px - 6.0) / (font * 0.6)).max(1.0) as usize;
    let label = abbreviate(&name, chars);
    let corner = corner_text(catalog, spec.item);
    let block = ItemBlock {
        area: spec.area,
        uid: spec.item.uid,
        item: spec.item.clone(),
        pos: spec.pos,
        cells: spec.cells,
        rotated: spec.rotated,
        cell_px: spec.cell_px,
        color,
    };
    let name = Name::new(format!("Item {name}"));
    let (pos, draw, cell_px) = (spec.pos.as_vec2(), spec.draw_cells.as_vec2(), spec.cell_px);
    bsn! {
        name
        block
        Node {
            position_type: PositionType::Absolute,
            left: {px(pos.x * cell_px + 1.0)},
            top: {px(pos.y * cell_px + 1.0)},
            width: {px(draw.x * cell_px - 2.0)},
            height: {px(draw.y * cell_px - 2.0)},
            border: {UiRect::all(px(1))},
            padding: {UiRect::axes(px(3), px(1))},
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            overflow: {Overflow::clip()},
        }
        BackgroundColor(color)
        ~{BorderColor::all(color.lighter(0.15))}
        Children [
            @ui::text(label, font, ui::TEXT)
            --
            @ui::text(corner, font, ui::ACCENT)
            Node { align_self: AlignSelf::FlexEnd }
        ]
    }
}

/// A slot widget: `caption` over a box of `size` cells holding `item`.
fn slot(
    catalog: &ItemCatalog,
    caption: &str,
    item: Option<&ItemInstance>,
    area: Area,
    size: UVec2,
    cell_px: f32,
) -> impl Scene + use<> {
    let caption = caption.to_owned();
    let name = Name::new(format!("Slot {area:?}"));
    let target = DropTarget {
        area,
        cells: UVec2::ONE,
        is_grid: false,
    };
    let content: Vec<_> = item
        .map(|item| {
            item_block(
                catalog,
                ItemBlockSpec {
                    area,
                    item,
                    pos: UVec2::ZERO,
                    cells: UVec2::ONE,
                    draw_cells: size,
                    rotated: false,
                    cell_px,
                },
            )
        })
        .into_iter()
        .collect();
    bsn! {
        @ui::column(2.0)
        Children [
            @ui::text(caption, ui::font::CAPTION, ui::DIM)
            --
            name
            target
            Node {
                width: {px(size.x as f32 * cell_px)},
                height: {px(size.y as f32 * cell_px)},
                border: {UiRect::all(px(1))},
            }
            ~{BorderColor::all(ui::SLOT_BORDER)}
            BackgroundColor({ui::INSET_BACKGROUND})
            Children [ {content} ]
        ]
    }
}

/// A caption over a grid (or in place of a missing one), `gap` px below what is above.
fn caption(value: String, gap: f32) -> impl Scene {
    bsn! {
        @ui::text(value, ui::font::CAPTION, ui::DIM)
        Node { margin: {UiRect::top(px(gap))} }
    }
}

/// A whole loadout: hands, belt and back slots on the left, the pockets and the bag's
/// grid on the right.
pub fn loadout(catalog: &ItemCatalog, loadout: &Loadout, cell_px: f32) -> impl Scene + use<> {
    let hands = slot(
        catalog,
        "HANDS",
        loadout.hands.as_ref(),
        Area::Hands,
        BIG_SLOT,
        cell_px,
    );
    let belt: Vec<_> = loadout
        .tool_belt
        .iter()
        .enumerate()
        .map(|(index, item)| {
            slot(
                catalog,
                &format!("BELT {}", index + 1),
                item.as_ref(),
                Area::Belt(index),
                BELT_SLOT,
                cell_px,
            )
        })
        .collect();
    let back = slot(
        catalog,
        "BACK",
        loadout.back.as_ref().map(|bag| bag.item()),
        Area::Back,
        BIG_SLOT,
        cell_px,
    );
    let pockets_size = loadout.pockets.size();
    let pockets_caption = format!("POCKETS  {}x{}", pockets_size.x, pockets_size.y);
    let pockets = grid(catalog, &loadout.pockets, Area::Pockets, cell_px);
    let bag: Vec<Box<dyn Scene>> = match &loadout.back {
        Some(bag) => {
            let size = bag.grid().size();
            let name = catalog
                .def_of(bag.item())
                .map_or_else(|| bag.item().def.to_string(), |d| d.name.to_uppercase());
            vec![
                Box::new(caption(format!("{name}  {}x{}", size.x, size.y), 6.0)),
                Box::new(grid(catalog, bag.grid(), Area::Bag, cell_px)),
            ]
        }
        None => vec![Box::new(caption(
            "No bag: drag one onto BACK to equip it".to_owned(),
            6.0,
        ))],
    };
    bsn! {
        @ui::cluster(cell_px * 0.8)
        Node { align_items: AlignItems::FlexStart }
        Children [
            @ui::column(8.0)
            Children [
                @{hands}
                --
                @ui::cluster(4.0)
                Node { align_items: AlignItems::FlexStart }
                Children [ {belt} ]
                --
                @{back}
            ]
            --
            @ui::column(4.0)
            Children [
                @ui::text(pockets_caption, ui::font::CAPTION, ui::DIM)
                --
                @{pockets}
                --
                {bag}
            ]
        ]
    }
}
