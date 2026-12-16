use crate::*;

fn tags(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| (*s).to_owned()).collect()
}

fn line<'a>(id: &'a str, base_value: u32, tags: &'a [String], count: u32) -> SaleLine<'a> {
    SaleLine {
        item: MarketItem {
            id,
            base_value,
            tags,
        },
        count,
    }
}

/// Settings without drift, for exact checks.
fn calm() -> MarketSettings {
    MarketSettings {
        drift: 0.0,
        ..Default::default()
    }
}

fn sell(state: &mut MarketState, settings: &MarketSettings, lines: &[SaleLine<'_>]) -> u64 {
    let q = quote(state, settings, lines);
    commit(state, &q).expect("fresh quote");
    q.total
}

#[test]
fn fresh_market_sells_at_base_value() {
    let t = tags(&["metal"]);
    let q = quote(
        &MarketState::default(),
        &MarketSettings::default(),
        &[line("wire", 40, &t, 1)],
    );
    assert_eq!(q.lines[0].unit_prices, vec![40]);
    assert_eq!(q.total, 40);
}

#[test]
fn batch_pressure_is_monotone_non_increasing() {
    let t = tags(&["metal"]);
    for settings in [
        MarketSettings::default(),
        MarketSettings {
            pressure_per_unit: 0.3,
            ..Default::default()
        },
        MarketSettings {
            pressure_per_unit: 0.0,
            ..Default::default()
        },
    ] {
        for base in [1, 7, 40, 1000] {
            let q = quote(
                &MarketState::default(),
                &settings,
                &[line("wire", base, &t, 50), line("wire", base, &t, 10)],
            );
            let all: Vec<u64> = q.lines.iter().flat_map(|l| l.unit_prices.clone()).collect();
            assert_eq!(all.len(), 60);
            assert!(all.windows(2).all(|w| w[1] <= w[0]), "{all:?}");
            assert!(all.iter().all(|&p| p >= 1));
            assert_eq!(q.total, all.iter().sum::<u64>());
        }
    }
    // With pressure, the 10th unit is strictly cheaper than the 1st.
    let q = quote(
        &MarketState::default(),
        &MarketSettings::default(),
        &[line("wire", 100, &t, 10)],
    );
    assert!(q.lines[0].unit_prices[9] < q.lines[0].unit_prices[0]);
}

#[test]
fn lines_of_the_same_item_share_pressure() {
    let t = tags(&[]);
    let s = MarketSettings::default();
    let split = quote(
        &MarketState::default(),
        &s,
        &[line("a", 100, &t, 5), line("a", 100, &t, 5)],
    );
    let whole = quote(&MarketState::default(), &s, &[line("a", 100, &t, 10)]);
    assert_eq!(split.total, whole.total);
    // A different item is unaffected.
    let other = quote(
        &MarketState::default(),
        &s,
        &[line("a", 100, &t, 10), line("b", 100, &t, 1)],
    );
    assert_eq!(other.lines[1].unit_prices, vec![100]);
}

#[test]
fn commit_lowers_future_prices() {
    let t = tags(&["metal"]);
    let s = calm();
    let mut m = MarketState::default();
    let first = sell(&mut m, &s, &[line("wire", 100, &t, 5)]);
    let again = quote(&m, &s, &[line("wire", 100, &t, 5)]);
    assert!(again.total < first);
    assert!(m.items["wire"] < 1.0);
    assert!(m.tags["metal"] < 1.0 && m.tags["metal"] > m.items["wire"]);
}

#[test]
fn stale_quotes_are_refused() {
    let t = tags(&[]);
    let s = calm();
    let mut m = MarketState::default();
    let q1 = quote(&m, &s, &[line("a", 10, &t, 3)]);
    let q2 = quote(&m, &s, &[line("a", 10, &t, 3)]);
    commit(&mut m, &q1).expect("fresh");
    let before = m.clone();
    assert!(commit(&mut m, &q2).is_err());
    assert_eq!(m, before);
    let q3 = quote(&m, &s, &[line("a", 10, &t, 1)]);
    tick(&mut m, &s, 1);
    assert!(commit(&mut m, &q3).is_err());
}

#[test]
fn dumping_twenty_pays_less_than_five_per_run() {
    let t = tags(&["metal", "conductor"]);
    let s = MarketSettings::default();
    for seed in 0..50u64 {
        let mut dump = MarketState::default();
        let dumped = sell(&mut dump, &s, &[line("copper_wire", 40, &t, 20)]);

        let mut spread = MarketState::default();
        let mut spread_total = 0;
        for run in 0..4 {
            spread_total += sell(&mut spread, &s, &[line("copper_wire", 40, &t, 5)]);
            tick(&mut spread, &s, seed.wrapping_mul(31) + run);
        }
        // Noticeably worse, not just by a rounding error.
        assert!(
            (dumped as f32) < spread_total as f32 * 0.9,
            "seed {seed}: dump {dumped} vs spread {spread_total}"
        );
    }
}

#[test]
fn recovery_converges_toward_one() {
    let s = calm();
    let mut m = MarketState::default();
    m.items.insert("low".into(), 0.25);
    m.items.insert("high".into(), 2.0);
    m.tags.insert("metal".into(), 0.5);
    let mut prev = f32::INFINITY;
    for i in 0..20 {
        tick(&mut m, &s, i);
        let err = m
            .items
            .values()
            .chain(m.tags.values())
            .map(|v| (v - 1.0).abs())
            .fold(0.0, f32::max);
        assert!(err < prev, "tick {i}: {err} >= {prev}");
        prev = err;
    }
    assert!(prev < 1e-3);

    // With drift, indices stay within the drift's reach of 1.0.
    let s = MarketSettings::default();
    let mut m = MarketState::default();
    m.items.insert("low".into(), 0.25);
    for i in 0..30 {
        tick(&mut m, &s, i);
    }
    // Stationary bound: |x| <= drift / recovery_rate.
    let bound = s.drift / s.recovery_rate + 1e-4;
    assert!((m.items["low"] - 1.0).abs() <= bound, "{}", m.items["low"]);
    assert_eq!(m.ticks, 30);
}

#[test]
fn ticks_are_deterministic_per_seed() {
    let s = MarketSettings::default();
    let start = {
        let t = tags(&["metal"]);
        let mut m = MarketState::default();
        sell(
            &mut m,
            &s,
            &[line("wire", 40, &t, 7), line("plate", 90, &t, 2)],
        );
        m.track_tag("data");
        m
    };
    let run = |seeds: &[u64]| {
        let mut m = start.clone();
        for &seed in seeds {
            tick(&mut m, &s, seed);
        }
        m
    };
    assert_eq!(run(&[1, 2, 3]), run(&[1, 2, 3]));
    assert_ne!(run(&[1, 2, 3]), run(&[1, 2, 4]));
    // The same seed every run still drifts differently per tick (ticks are folded in).
    let mut m = MarketState::default();
    m.track_tag("data");
    let mut seen = Vec::new();
    for _ in 0..5 {
        tick(
            &mut m,
            &MarketSettings {
                recovery_rate: 1.0,
                ..s.clone()
            },
            7,
        );
        seen.push(m.tags["data"]);
    }
    seen.dedup();
    assert!(seen.len() > 1, "{seen:?}");
    // Drift is per key: two keys don't move in lockstep.
    let mut m = MarketState::default();
    m.track_tag("a");
    m.track_tag("b");
    tick(&mut m, &s, 7);
    assert_ne!(m.tags["a"], m.tags["b"]);
}

#[test]
fn unknown_items_fall_back_to_their_tags() {
    let s = calm();
    let mut m = MarketState::default();
    m.tags.insert("metal".into(), 0.5);
    m.tags.insert("rare".into(), 1.5);

    let metal = tags(&["metal"]);
    let both = tags(&["metal", "rare", "unknown_tag"]);
    let none = tags(&["unknown_tag"]);
    let price = |l: SaleLine<'_>| quote(&m, &s, &[l]).lines[0].unit_prices[0];
    assert_eq!(price(line("new_plate", 100, &metal, 1)), 50);
    // Mean of 0.5 and 1.5; the unknown tag is ignored.
    assert_eq!(price(line("new_alloy", 100, &both, 1)), 100);
    assert_eq!(price(line("new_thing", 100, &none, 1)), 100);

    // An item's own index wins over its tags.
    m.items.insert("new_plate".into(), 1.2);
    let q = quote(&m, &s, &[line("new_plate", 100, &metal, 1)]);
    assert_eq!(q.lines[0].unit_prices, vec![120]);

    // Selling one metal item lowers the fallback of another never-sold metal item, also
    // later in the same batch.
    let mut m = MarketState::default();
    let q = quote(
        &m,
        &s,
        &[line("scrap", 10, &metal, 20), line("bolt", 100, &metal, 1)],
    );
    assert!(q.lines[1].unit_prices[0] < 100);
    commit(&mut m, &q).expect("fresh");
    let later = quote(&m, &s, &[line("gear", 100, &metal, 1)]);
    // The bolt itself pressed "metal" once more.
    assert!(later.lines[0].unit_prices[0] <= q.lines[1].unit_prices[0]);
    assert!(m.items.contains_key("bolt"));
}

#[test]
fn indices_are_clamped() {
    let s = calm();
    let t = tags(&["metal"]);
    let mut m = MarketState::default();
    // Dump far past the floor.
    let q = quote(&m, &s, &[line("wire", 100, &t, 500)]);
    let last = *q.lines[0].unit_prices.last().expect("units");
    assert_eq!(last, (100.0 * s.floor).round() as u64);
    commit(&mut m, &q).expect("fresh");
    assert_eq!(m.items["wire"], s.floor);
    assert!(m.tags["metal"] >= s.floor);

    // External pressure past the ceiling, and drift can't escape the bounds either.
    let wild = MarketSettings {
        drift: 5.0,
        ..calm()
    };
    let mut m = MarketState::default();
    m.track_tag("metal");
    tick_with(
        &mut m,
        &wild,
        3,
        &[
            PricePressure {
                key: PriceKey::Item("wire".into()),
                factor: 100.0,
            },
            PricePressure {
                key: PriceKey::Tag("glass".into()),
                factor: 0.0,
            },
        ],
    );
    assert_eq!(m.items["wire"], s.ceiling);
    assert_eq!(m.tags["glass"], s.floor);
    for i in 0..50 {
        tick(&mut m, &wild, i);
        for v in m.items.values().chain(m.tags.values()) {
            assert!((s.floor..=s.ceiling).contains(v), "{v}");
        }
    }

    // Hand-edited out-of-range or NaN indices are clamped when quoted.
    let mut m = MarketState::default();
    m.items.insert("x".into(), 50.0);
    m.items.insert("y".into(), f32::NAN);
    let q = quote(&m, &s, &[line("x", 10, &t, 1), line("y", 10, &t, 1)]);
    assert_eq!(q.lines[0].unit_prices, vec![20]);
    assert_eq!(q.lines[1].unit_prices, vec![10]);
}

#[test]
fn zero_counts_and_values() {
    let t = tags(&["metal"]);
    let s = MarketSettings::default();
    let mut m = MarketState::default();
    let q = quote(&m, &s, &[line("a", 10, &t, 0), line("b", 0, &t, 3)]);
    assert!(q.lines[0].unit_prices.is_empty());
    assert_eq!(q.lines[1].unit_prices, vec![0, 0, 0]);
    assert_eq!(q.total, 0);
    commit(&mut m, &q).expect("fresh");
    assert!(!m.items.contains_key("a"));
    assert!(quote(&m, &s, &[]).lines.is_empty());
}

#[test]
fn priced_trait_works_for_game_types() {
    struct Def {
        id: String,
        value: u32,
        tags: Vec<String>,
    }
    impl Priced for Def {
        fn market_id(&self) -> &str {
            &self.id
        }
        fn base_value(&self) -> u32 {
            self.value
        }
        fn market_tags(&self) -> &[String] {
            &self.tags
        }
    }
    let def = Def {
        id: "servo".into(),
        value: 75,
        tags: tags(&["component"]),
    };
    let q = quote(
        &MarketState::default(),
        &MarketSettings::default(),
        &[SaleLine::new(&def, 2)],
    );
    assert_eq!(q.lines[0].id, "servo");
    assert_eq!(q.lines[0].unit_prices[0], 75);
}

#[test]
fn state_round_trips_through_ron() {
    let s = MarketSettings::default();
    let t = tags(&["metal"]);
    let mut m = MarketState::default();
    sell(&mut m, &s, &[line("wire", 40, &t, 7)]);
    tick(&mut m, &s, 9);
    let text = ron::to_string(&m).expect("serialize");
    let back: MarketState = ron::from_str(&text).expect("deserialize");
    assert_eq!(back, m);
    // Every field is optional, so old or partial saves load.
    let empty: MarketState = ron::from_str("()").expect("empty");
    assert_eq!(empty, MarketState::default());
    let settings: MarketSettings = ron::from_str("(drift: 0.1)").expect("settings");
    assert_eq!(settings.drift, 0.1);
    assert_eq!(settings.floor, s.floor);
}

// ---------------------------------------------------------------- `items` feature

#[cfg(feature = "items")]
mod items {
    use planetes_items::{ItemCatalog, ItemInstance, ItemUidSource};

    use super::{calm, sell};

    use crate::*;

    fn fixture() -> (ItemCatalog, ItemUidSource) {
        (ItemCatalog::default_catalog(), ItemUidSource::new(3))
    }

    #[test]
    fn item_defs_are_priced_by_id_and_tags() {
        let (catalog, _) = fixture();
        let wire = catalog.get("copper_wire").unwrap();
        assert_eq!(wire.market_id(), "copper_wire");
        assert_eq!(Priced::base_value(wire), wire.base_value);
        assert_eq!(wire.market_tags(), wire.tags.as_slice());

        // `SaleLine::new` takes a def directly.
        let settings = calm();
        let q = quote(
            &MarketState::default(),
            &settings,
            &[SaleLine::new(wire, 2)],
        );
        assert_eq!(q.lines[0].id, "copper_wire");
        assert_eq!(q.lines[0].unit_prices[0], u64::from(wire.base_value));

        // Pressure on copper wire's tags moves the fallback of a never-sold item sharing
        // them ("metal": scrap metal).
        let mut state = MarketState::default();
        sell(&mut state, &settings, &[SaleLine::new(wire, 10)]);
        let scrap = catalog.get("scrap_metal").unwrap();
        assert!(state.index_of(&scrap.market_item()) < 1.0);
    }

    #[test]
    fn charge_scales_value() {
        let (catalog, mut uids) = fixture();
        let def = catalog.get("cutter").unwrap(); // 220, max_charge 100
        let mut cutter = def.instance(uids.next_uid(), 1);
        assert_eq!(charge_factor(def, &cutter), 1.0);
        assert_eq!(unit_value(def, &cutter), 220);
        cutter.state.charge = Some(50.0);
        assert_eq!(charge_factor(def, &cutter), 0.75);
        assert_eq!(unit_value(def, &cutter), 165);
        cutter.state.charge = Some(0.0);
        assert_eq!(unit_value(def, &cutter), 110);
        // Out-of-range charge is clamped; no charge recorded counts as full.
        cutter.state.charge = Some(250.0);
        assert_eq!(unit_value(def, &cutter), 220);
        cutter.state.charge = Some(-3.0);
        assert_eq!(unit_value(def, &cutter), 110);
        cutter.state.charge = None;
        assert_eq!(unit_value(def, &cutter), 220);

        // Items without charge are unaffected.
        let wire_def = catalog.get("copper_wire").unwrap();
        let wire = wire_def.instance(uids.next_uid(), 3);
        assert_eq!(charge_factor(wire_def, &wire), 1.0);
        assert_eq!(unit_value(wire_def, &wire), wire_def.base_value);

        // A patch kit with 1 of 3 patches left: 40 * (0.5 + 0.5 / 3) = 26.67 -> 27.
        let kit_def = catalog.get("patch_kit").unwrap();
        let mut kit = kit_def.instance(uids.next_uid(), 1);
        kit.state.charge = Some(1.0);
        assert_eq!(unit_value(kit_def, &kit), 27);
    }

    #[test]
    fn sale_lines_follow_instances() {
        let (catalog, mut uids) = fixture();
        let settings = calm();
        let full = catalog.instance("cutter", uids.next_uid(), 1).unwrap();
        let mut empty = full.clone();
        empty.uid = uids.next_uid();
        empty.state.charge = Some(0.0);
        let wire = catalog.instance("copper_wire", uids.next_uid(), 4).unwrap();
        let items = vec![full, wire, empty];

        let lines = sale_lines(&catalog, &items).unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines.iter().map(|l| l.count).collect::<Vec<_>>(), [1, 4, 1]);
        assert_eq!(lines[0].item.base_value, 220);
        assert_eq!(lines[2].item.base_value, 110);
        assert_eq!(lines[2].item.id, "cutter");

        // One quote line per instance, in order. Both cutters share sale pressure: the
        // empty one, sold second, is half price at the already-lowered cutter index.
        let q = quote(&MarketState::default(), &settings, &lines);
        assert_eq!(q.lines.len(), 3);
        assert_eq!(q.lines[0].unit_prices, vec![220]);
        assert_eq!(q.lines[2].start_index, q.lines[0].end_index);
        let expected = (110.0 * f64::from(q.lines[2].start_index)).round() as u64;
        assert_eq!(q.lines[2].unit_prices, vec![expected]);
        assert!(expected < 110);

        // An unknown def is reported with its position.
        let mut ghost = ItemInstance::new(catalog.get("ball").unwrap(), uids.next_uid(), 1);
        ghost.def = "ghost".into();
        let err = sale_lines(&catalog, &[items[1].clone(), ghost]).unwrap_err();
        assert_eq!(err.index, 1);
        assert_eq!(err.to_string(), "item 1 to sell has unknown def \"ghost\"");
    }
}
