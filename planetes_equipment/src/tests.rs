//! Pure charge-math tests, then headless `App` tests of the pipeline with real avian ray
//! casts, BEI action mocks for the input path, and a real key press for the pull block.
//!
//! The example tool behaviors here ([`example_tools`]) are what a game registers: the
//! scanner pays for every pulse, the cutter only when it hits something.

use core::time::Duration;

use avian3d::prelude::{Collider, PhysicsPlugins, RigidBody};
use bevy::{
    asset::AssetPlugin, input::InputPlugin, mesh::MeshPlugin, prelude::*, scene::ScenePlugin,
    time::TimeUpdateStrategy,
};
use bevy_ahoy::{camera::CharacterControllerCameraOf, input::PullObject, pickup::prelude::Holding};
use bevy_enhanced_input::prelude::{
    ActionMock, ActionOf, Binding, BindingOf, EnhancedInputPlugin, InputContextAppExt, MockSpan,
    TriggerState,
};
use planetes_character::PlayerInput;
use planetes_items::{ItemCatalog, ItemUid, ToolKind, ToolParams};

use crate::*;

const EPS: f32 = 1e-4;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < EPS
}

// --- Pure rules ---------------------------------------------------------------------------

fn tool(kind: ToolKind, max_charge: f32, use_cost: f32, consumed_when_empty: bool) -> ToolParams {
    ToolParams {
        kind,
        max_charge,
        use_cost,
        consumed_when_empty,
    }
}

#[test]
fn cost_per_press_and_per_second() {
    let cutter = tool(ToolKind::Cutter, 100.0, 5.0, false);
    assert!(close(use_cost(&cutter, UseMode::Press, 0.5), 5.0));
    assert!(close(use_cost(&cutter, UseMode::Hold, 0.5), 2.5));
    assert!(close(use_cost(&cutter, UseMode::Hold, -1.0), 0.0));
}

#[test]
fn press_needs_the_whole_cost_hold_only_some() {
    assert!(can_afford(1.0, 1.0, UseMode::Press));
    assert!(can_afford(1.0 - CHARGE_EPSILON / 2.0, 1.0, UseMode::Press));
    assert!(!can_afford(0.5, 1.0, UseMode::Press));
    // A hold's last frame may cost more than is left; it burns down to 0.
    assert!(can_afford(0.01, 0.08, UseMode::Hold));
    assert!(!can_afford(0.0, 0.08, UseMode::Hold));
    // Free uses always pass.
    assert!(can_afford(0.0, 0.0, UseMode::Press));
}

#[test]
fn spend_clamps_and_snaps_to_empty() {
    assert!(close(spend(5.0, 1.0), 4.0));
    assert!(close(spend(0.01, 0.08), 0.0));
    let mut charge = 0.3;
    for _ in 0..3 {
        charge = spend(charge, 0.1);
    }
    assert_eq!(charge, 0.0);
}

#[test]
fn hands_rule_comes_before_charge() {
    let scanner = tool(ToolKind::Scanner, 5.0, 1.0, false);
    assert_eq!(
        decide_use(&scanner, 0.0, UseMode::Press, true, 0.1),
        Err(BlockReason::HandsFull)
    );
    assert_eq!(
        decide_use(&scanner, 0.0, UseMode::Press, false, 0.1),
        Err(BlockReason::NoCharge)
    );
    assert_eq!(
        decide_use(&scanner, 2.0, UseMode::Press, false, 0.1),
        Ok(1.0)
    );
}

#[test]
fn settings_default_cutter_holds() {
    let settings = EquipmentSettings::default();
    assert_eq!(settings.mode(ToolKind::Cutter), UseMode::Hold);
    assert_eq!(settings.mode(ToolKind::Scanner), UseMode::Press);
    assert!(close(settings.range(ToolKind::Scanner), settings.range));
    let ron = ron::to_string(&settings).expect("settings serialize");
    let back: EquipmentSettings = ron::from_str(&ron).expect("settings deserialize");
    assert_eq!(back, settings);
}

#[test]
fn equipping_an_uncharged_instance_fills_it() {
    let catalog = ItemCatalog::default_catalog();
    let def = catalog.get("scanner").expect("scanner def");
    let mut instance = def.instance(ItemUid(1), 1);
    instance.state.charge = None;
    let item = EquippedItem::from_def(def, instance).expect("scanner is a tool");
    assert!(close(item.charge(), 5.0));
    assert!(close(item.charge_fraction(), 1.0));
    let wire = catalog.get("copper_wire").expect("wire def");
    assert!(EquippedItem::from_def(wire, wire.instance(ItemUid(2), 1)).is_none());
}

// --- App harness --------------------------------------------------------------------------

/// What the pipeline triggered, in order.
#[derive(Resource, Default)]
struct Log {
    uses: Vec<EquipmentUse>,
    blocked: Vec<UseBlocked>,
    depleted: Vec<EquipmentDepleted>,
}

/// The example tool behaviors: what a game registers. The scanner pays for every pulse;
/// the cutter (and the patch kit) only when the ray hits something, so a cutter aimed at
/// nothing burns no fuel. Except that [`PayAlways`] makes every tool pay, for the charge
/// tests that have nothing to aim at.
fn example_tools(mut use_: On<EquipmentUse>, always: Option<Res<PayAlways>>, mut log: ResMut<Log>) {
    let pays = always.is_some()
        || match use_.tool {
            ToolKind::Scanner => true,
            ToolKind::Cutter | ToolKind::PatchKit => use_.hit.is_some(),
        };
    if pays {
        use_.consume();
        // Idempotent: a second observer (or call) never pays twice.
        use_.consume();
    }
    log.uses.push(use_.event().clone());
}

#[derive(Resource)]
struct PayAlways;

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        InputPlugin,
        AssetPlugin::default(),
        MeshPlugin,
        ScenePlugin,
        PhysicsPlugins::default(),
        EnhancedInputPlugin,
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        1.0 / 60.0,
    )));
    app.add_input_context::<PlayerInput>();
    app.add_plugins(EquipmentPlugin);
    app.init_resource::<Log>()
        .add_observer(example_tools)
        .add_observer(|blocked: On<UseBlocked>, mut log: ResMut<Log>| {
            log.blocked.push(*blocked.event());
        })
        .add_observer(|depleted: On<EquipmentDepleted>, mut log: ResMut<Log>| {
            log.depleted.push(depleted.event().clone());
        });
    app.finish();
    app.cleanup();
    // Time starts ticking from the second update.
    app.update();
    app
}

/// A user at the origin looking down -Z, with `id` from the default catalog equipped.
fn user_with(app: &mut App, id: &str) -> Entity {
    let catalog = ItemCatalog::default_catalog();
    let def = catalog.get(id).expect("def in default catalog");
    let item = EquippedItem::from_def(def, def.instance(ItemUid(7), 1)).expect("a tool");
    app.world_mut()
        .spawn((
            Transform::default(),
            GlobalTransform::default(),
            Equipped(Some(item)),
        ))
        .id()
}

fn request(app: &mut App, user: Entity, pressed: bool) {
    app.world_mut().write_message(UseRequest {
        user,
        slot: UseSlot::Primary,
        pressed,
    });
}

fn charge(app: &App, user: Entity) -> Option<f32> {
    app.world()
        .get::<Equipped>(user)
        .expect("user has Equipped")
        .charge()
}

fn log(app: &App) -> &Log {
    app.world().resource::<Log>()
}

// --- Press and hold -----------------------------------------------------------------------

#[test]
fn press_tool_pays_use_cost_once_per_press() {
    let mut app = app();
    let user = user_with(&mut app, "scanner");
    request(&mut app, user, true);
    app.update();
    assert_eq!(charge(&app, user), Some(4.0));
    // The held frames of a press do nothing.
    request(&mut app, user, false);
    app.update();
    assert_eq!(charge(&app, user), Some(4.0));
    assert_eq!(log(&app).uses.len(), 1);
    let use_ = &log(&app).uses[0];
    assert_eq!(use_.tool, ToolKind::Scanner);
    assert_eq!(use_.mode, UseMode::Press);
    assert!(use_.is_consumed());
    assert!(close(use_.cost(), 1.0));
    assert!(close(use_.charge, 5.0));
}

#[test]
fn hold_tool_pays_cost_per_second_every_frame() {
    let mut app = app();
    app.insert_resource(PayAlways);
    let user = user_with(&mut app, "cutter");
    for pressed in [true, false, false] {
        request(&mut app, user, pressed);
        app.update();
    }
    let dt = app.world().resource::<Time>().delta_secs();
    assert!(dt > 0.0);
    let spent = 100.0 - charge(&app, user).expect("charged");
    assert!(close(spent, 3.0 * 5.0 * dt), "spent {spent}");
    let uses = &log(&app).uses;
    assert_eq!(uses.len(), 3);
    assert!(uses[0].pressed && !uses[1].pressed);
    assert!(
        uses.iter()
            .all(|u| u.mode == UseMode::Hold && close(u.dt, dt))
    );
}

#[test]
fn unconsumed_use_is_free() {
    let mut app = app();
    // The example cutter only pays when it hits something, and there is nothing here.
    let user = user_with(&mut app, "cutter");
    request(&mut app, user, true);
    app.update();
    assert_eq!(log(&app).uses.len(), 1);
    assert!(!log(&app).uses[0].is_consumed());
    assert_eq!(charge(&app, user), Some(100.0));
}

#[test]
fn nothing_equipped_does_nothing() {
    let mut app = app();
    let user = app
        .world_mut()
        .spawn((
            Transform::default(),
            GlobalTransform::default(),
            Equipped(None),
        ))
        .id();
    request(&mut app, user, true);
    app.update();
    assert!(log(&app).uses.is_empty());
    assert!(log(&app).blocked.is_empty());
}

// --- Blocks -------------------------------------------------------------------------------

/// Throwing a held prop with the cutter equipped and keeping the button down must not
/// light the torch: the press was refused (hands full), so its held frames stay refused
/// even once the hands are empty, until a fresh press.
#[test]
fn a_hold_refused_while_holding_needs_a_fresh_press() {
    let mut app = app();
    app.insert_resource(PayAlways);
    let user = user_with(&mut app, "cutter");
    let prop = app.world_mut().spawn_empty().id();
    let camera = app
        .world_mut()
        .spawn((
            CharacterControllerCameraOf::new(user),
            GlobalTransform::default(),
            Holding(prop),
        ))
        .id();
    request(&mut app, user, true);
    app.update();
    assert_eq!(log(&app).blocked.len(), 1);
    // The prop is thrown: hands empty, the button still down.
    app.world_mut().entity_mut(camera).remove::<Holding>();
    for _ in 0..3 {
        request(&mut app, user, false);
        app.update();
    }
    assert!(log(&app).uses.is_empty());
    assert_eq!(charge(&app, user), Some(100.0));
    // A fresh press in empty hands cuts, and its held frames keep cutting.
    request(&mut app, user, true);
    app.update();
    request(&mut app, user, false);
    app.update();
    assert_eq!(log(&app).uses.len(), 2);
    assert!(charge(&app, user).expect("charged") < 100.0);
}

#[test]
fn blocked_while_holding_a_prop() {
    let mut app = app();
    let user = user_with(&mut app, "scanner");
    let prop = app.world_mut().spawn_empty().id();
    // The pickup actor is the user's camera, which holds the prop.
    app.world_mut().spawn((
        CharacterControllerCameraOf::new(user),
        GlobalTransform::default(),
        Holding(prop),
    ));
    request(&mut app, user, true);
    app.update();
    // Held frames of the same press don't repeat the block.
    request(&mut app, user, false);
    app.update();
    assert!(log(&app).uses.is_empty());
    assert_eq!(
        log(&app).blocked,
        [UseBlocked {
            user,
            slot: UseSlot::Primary,
            reason: BlockReason::HandsFull,
        }]
    );
    assert_eq!(charge(&app, user), Some(5.0));
}

#[test]
fn blocked_with_no_charge() {
    let mut app = app();
    let user = user_with(&mut app, "scanner");
    app.world_mut()
        .get_mut::<Equipped>(user)
        .and_then(|mut equipped| {
            equipped
                .0
                .as_mut()
                .map(|item| item.instance.state.charge = Some(0.5))
        })
        .expect("scanner equipped");
    request(&mut app, user, true);
    app.update();
    assert!(log(&app).uses.is_empty());
    assert_eq!(log(&app).blocked.len(), 1);
    assert_eq!(log(&app).blocked[0].reason, BlockReason::NoCharge);
    assert_eq!(charge(&app, user), Some(0.5));
}

// --- Depletion ----------------------------------------------------------------------------

#[test]
fn depleted_and_consumed_clears_equipped() {
    let mut app = app();
    app.insert_resource(PayAlways);
    // 3 patches, 1 per use, consumed when empty.
    let user = user_with(&mut app, "patch_kit");
    for _ in 0..3 {
        request(&mut app, user, true);
        app.update();
    }
    assert!(
        app.world()
            .get::<Equipped>(user)
            .expect("Equipped")
            .is_empty()
    );
    let depleted = &log(&app).depleted;
    assert_eq!(depleted.len(), 1);
    assert!(depleted[0].removed);
    assert_eq!(depleted[0].tool, ToolKind::PatchKit);
    assert_eq!(depleted[0].item.state.charge, Some(0.0));
    // With the kit gone, a press does nothing.
    request(&mut app, user, true);
    app.update();
    assert_eq!(log(&app).uses.len(), 3);
    assert!(log(&app).blocked.is_empty());
}

#[test]
fn depleted_tool_that_is_not_consumed_stays_equipped() {
    let mut app = app();
    let user = user_with(&mut app, "scanner");
    for _ in 0..6 {
        request(&mut app, user, true);
        app.update();
    }
    assert_eq!(charge(&app, user), Some(0.0));
    let depleted = &log(&app).depleted;
    assert_eq!(depleted.len(), 1);
    assert!(!depleted[0].removed);
    // The sixth press found it empty.
    assert_eq!(log(&app).uses.len(), 5);
    assert_eq!(log(&app).blocked.len(), 1);
    assert_eq!(log(&app).blocked[0].reason, BlockReason::NoCharge);
}

// --- Ray ----------------------------------------------------------------------------------

/// A 1 m static cube centred 2 m in front of the origin (down -Z).
fn wall(app: &mut App) -> Entity {
    let wall = app
        .world_mut()
        .spawn((
            RigidBody::Static,
            Collider::cuboid(1.0, 1.0, 1.0),
            Transform::from_xyz(0.0, 0.0, -2.0),
        ))
        .id();
    // Let physics put it in the spatial query pipeline.
    for _ in 0..3 {
        app.update();
    }
    wall
}

#[test]
fn ray_hits_what_the_camera_looks_at() {
    let mut app = app();
    let wall = wall(&mut app);
    let user = user_with(&mut app, "cutter");
    request(&mut app, user, true);
    app.update();
    let use_ = &log(&app).uses[0];
    let hit = use_.hit.expect("the wall is in range");
    assert_eq!(hit.entity, wall);
    assert_eq!(hit.body, Some(wall));
    assert!(close(hit.distance, 1.5), "distance {}", hit.distance);
    assert!(hit.point.abs_diff_eq(Vec3::new(0.0, 0.0, -1.5), EPS));
    assert!(hit.normal.abs_diff_eq(Vec3::Z, EPS));
    // The example cutter pays because it hit something.
    assert!(use_.is_consumed());
    assert!(charge(&app, user).expect("charged") < 100.0);
}

#[test]
fn ray_starts_at_the_camera_and_respects_range() {
    let mut app = app();
    wall(&mut app);
    // The user stands far off to the side; its camera is where the ray starts.
    let user = user_with(&mut app, "scanner");
    app.world_mut()
        .entity_mut(user)
        .insert(GlobalTransform::from_xyz(50.0, 0.0, 0.0));
    app.world_mut().spawn((
        CharacterControllerCameraOf::new(user),
        GlobalTransform::IDENTITY,
    ));
    app.world_mut().resource_mut::<EquipmentSettings>().range = 1.0;
    request(&mut app, user, true);
    app.update();
    assert!(
        log(&app).uses[0].hit.is_none(),
        "1.5 m is out of a 1 m range"
    );
    app.world_mut().resource_mut::<EquipmentSettings>().range = 3.0;
    request(&mut app, user, true);
    app.update();
    let use_ = &log(&app).uses[1];
    assert!(use_.origin.abs_diff_eq(Vec3::ZERO, EPS));
    assert!(use_.hit.is_some());
}

// --- Input --------------------------------------------------------------------------------

/// A player with mocked, always-down `UseEquipped` and `AltUseEquipped` actions.
fn mocked_player(app: &mut App, id: &str) -> Entity {
    let player = user_with(app, id);
    app.world_mut().entity_mut(player).insert(PlayerInput);
    let mock = ActionMock::new(TriggerState::Fired, true, MockSpan::Manual);
    app.world_mut().spawn((
        Action::<UseEquipped>::new(),
        ActionOf::<PlayerInput>::new(player),
        mock,
    ));
    player
}

#[test]
fn input_presses_once_and_holds_every_frame() {
    let mut app = app();
    app.insert_resource(PayAlways);
    let scanner = mocked_player(&mut app, "scanner");
    let cutter = mocked_player(&mut app, "cutter");
    for _ in 0..4 {
        app.update();
    }
    let uses = &log(&app).uses;
    let of = |user| uses.iter().filter(|u| u.user == user).count();
    assert_eq!(of(scanner), 1, "a held press tool fires once");
    assert!(of(cutter) >= 3, "a hold tool fires every frame");
    assert_eq!(charge(&app, scanner), Some(4.0));
}

#[test]
fn pull_is_blocked_while_equipped() {
    let mut app = app();
    let player = app.world_mut().spawn(PlayerInput).id();
    assert!(
        app.world().get::<Equipped>(player).is_some(),
        "Equipped is required by PlayerInput"
    );
    let pull = app
        .world_mut()
        .spawn((
            Action::<PullObject>::new(),
            ActionOf::<PlayerInput>::new(player),
        ))
        .id();
    app.world_mut()
        .spawn((Binding::from(KeyCode::KeyE), BindingOf(pull)));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::KeyE);
    let state = |app: &App| *app.world().get::<TriggerState>(pull).expect("action state");

    app.update();
    assert_eq!(state(&app), TriggerState::Fired, "empty hands pull");

    let catalog = ItemCatalog::default_catalog();
    let def = catalog.get("scanner").expect("scanner def");
    app.world_mut()
        .get_mut::<Equipped>(player)
        .expect("Equipped")
        .equip(EquippedItem::from_def(def, def.instance(ItemUid(1), 1)).expect("a tool"));
    app.update();
    assert_eq!(state(&app), TriggerState::None, "tool hands don't pull");
    assert!(
        app.world()
            .get::<BlockedWhileEquipped>(pull)
            .expect("required by Action<PullObject>")
            .is_blocking()
    );

    app.world_mut()
        .get_mut::<Equipped>(player)
        .expect("Equipped")
        .unequip();
    app.update();
    assert_eq!(state(&app), TriggerState::Fired, "pulls again once stowed");
}
