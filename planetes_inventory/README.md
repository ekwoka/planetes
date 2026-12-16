# planetes_inventory

Grid inventories over `planetes_items`: Tarkov-style rotatable footprints, stacks, bags, a player loadout and the hub stash.

- `Grid`: placements with bounds/overlap/stack checks, `place`, `remove`, `move_item`, `auto_place` (top up stacks, then first fit row by row, unrotated before rotated; all or nothing), `merge_stack`, `split_stack`, `mass`, `value`.
- `Bag`: a container item plus its grid. Only an empty bag can go into another grid.
- `Loadout`: 4x2 suit pockets, an optional bag on the back, a 3-slot tool belt and the hands. `stow` tops up stacks, then fills the bag before the pockets. It returns `Ok(Stowed::All)`, `Ok(Stowed::Partial(rest))` when only some fit, or `Err` when nothing changed. No uid can be in the loadout twice.
- `Stash`: a 10x20 grid with `bank`, which auto-places a batch (largest first) and returns the overflow.

```rust
use planetes_inventory::{Bag, Loadout, Stowed};
use planetes_items::{ItemCatalog, ItemUidSource};

let catalog = ItemCatalog::default_catalog();
let mut uids = ItemUidSource::new(1);
let mut loadout = Loadout::new();
let backpack = catalog.instance("backpack", uids.next_uid(), 1).unwrap();
loadout.equip_back(Bag::new(&catalog, backpack).unwrap()).unwrap();
let wire = catalog.instance("copper_wire", uids.next_uid(), 4).unwrap();
assert_eq!(loadout.stow(&catalog, wire).unwrap(), Stowed::All);
```

Pure and deterministic, with no Bevy dependency beyond `bevy_math`. Everything is serde data, for saves.
