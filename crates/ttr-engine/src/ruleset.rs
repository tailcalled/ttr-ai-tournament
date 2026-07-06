//! Configurable rules. Only the locomotive draw rule (the house rule under
//! study) is configurable; everything else is hard-coded at official values.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ruleset {
    pub loco_draw: LocoDrawRule,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LocoDrawRule {
    /// A face-up loco is your entire draw; never legal as the second card.
    #[default]
    Official,
    /// Locos are ordinary cards; two face-up locos allowed.
    Unrestricted,
    /// After a face-up loco as the first card, the second draw must be blind.
    /// A face-up loco as the second card is legal (only taking one *first*
    /// costs you the choice).
    SecondMustBeBlind,
}
