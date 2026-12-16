//! Extended FX (`FXCAT_EXT = 15`, fw v1.3.61): sub-model 0 is Dynamic EQ (`dyneq.h`,
//! contributed by @ikaridubwarrior-prog, MIT).
//!
//!   p0 = Amount     0 .. 100 % of every band's dynamic Range
//!   p1 = Level      -12 .. +12 dB output trim (64 = 0.0 dB)
//!   p2 = Threshold  -12 .. +12 dB global threshold offset added to all 4 bands (64 = 0.0 dB)
//!   p3 = unused

use super::*;
use crate::catalog::{Fallback, Family, ModelSpec};

const PARAMS: [ParamSpec; 4] = [
    knob("Amount", "Amt"),
    p("Level", "Level", num(Curve::CenteredDb { range: 12.0 }, Unit::SignedDb)),
    p("Threshold", "Thr", num(Curve::CenteredDb { range: 12.0 }, Unit::SignedDb)),
    unused(),
];

const MODELS: [ModelSpec; 1] = [ModelSpec::new(
    Family::Ext,
    0,
    "ext.dyneq",
    "Dynamic EQ",
    "Dynamic EQ",
    "4-band dynamic EQ: cuts or boosts each band only when its level crosses threshold.",
    PARAMS,
)
.defaults([127, 64, 64, 0])];

pub(super) const FAMILY: FamilySpec =
    FamilySpec { family: Family::Ext, name: "Dynamic EQ", default_sub: 0, mix_param: None, fallback: Fallback::None, models: &MODELS };
