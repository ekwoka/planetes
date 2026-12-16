//! [`EquipmentSettings`]: reach and per-tool use modes, as one serde resource.

use std::collections::HashMap;

use bevy_ecs::resource::Resource;
use planetes_items::ToolKind;
use serde::{Deserialize, Serialize};

/// How a tool reacts to its use button.
///
/// The item catalog says what a use *costs* ([`ToolParams::use_cost`]); this says whether
/// that cost is per press or per second, which is a question of feel rather than item
/// data, so it lives in the settings and not in the catalog.
///
/// [`ToolParams::use_cost`]: planetes_items::ToolParams::use_cost
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UseMode {
    /// One use per press of the button (scanner pulse, patch). Costs `use_cost`.
    #[default]
    Press,
    /// Used every frame while the button is held (cutter torch). Costs `use_cost` per
    /// second, i.e. `use_cost × dt` per frame.
    Hold,
}

/// Per-[`ToolKind`] overrides of [`EquipmentSettings`]'s defaults.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolUseConfig {
    /// Press or hold to use.
    pub mode: UseMode,
    /// Reach of this tool's ray, in m. `None` uses [`EquipmentSettings::range`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<f32>,
}

/// Tuning for the use pipeline. Loaded from RON/JSON by the game or left at its defaults.
///
/// All fields have serde defaults, so a settings file only needs the values it changes.
#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EquipmentSettings {
    /// How far (in m) the use ray reaches from the camera, for tools without their own
    /// [`ToolUseConfig::range`]. Beyond it a use still happens, with no hit.
    ///
    /// The default `3.0` is arm's length plus a tool: a little past the pull reach, so a
    /// tool can touch anything the player could grab.
    pub range: f32,
    /// Use mode for tools not listed in [`tools`](Self::tools).
    pub default_mode: UseMode,
    /// Per-tool overrides. The default makes the [`Cutter`](ToolKind::Cutter) a hold
    /// tool (it burns fuel while the torch is lit); every other tool is a press.
    pub tools: HashMap<ToolKind, ToolUseConfig>,
}

impl Default for EquipmentSettings {
    fn default() -> Self {
        Self {
            range: 3.0,
            default_mode: UseMode::Press,
            tools: HashMap::from([(
                ToolKind::Cutter,
                ToolUseConfig {
                    mode: UseMode::Hold,
                    range: None,
                },
            )]),
        }
    }
}

impl EquipmentSettings {
    /// The use mode of `kind`.
    pub fn mode(&self, kind: ToolKind) -> UseMode {
        self.tools
            .get(&kind)
            .map_or(self.default_mode, |config| config.mode)
    }

    /// The ray reach of `kind`, in m.
    pub fn range(&self, kind: ToolKind) -> f32 {
        self.tools
            .get(&kind)
            .and_then(|config| config.range)
            .unwrap_or(self.range)
    }
}
