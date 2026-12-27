// [FR-STRAT-002]

use std::fmt;
use std::str::FromStr;

use bj_core::action::{Action, AllowedActions};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A cell code from a strategy chart TOML file. Serialized as it is written there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CellCode {
    /// Hit
    H,
    /// Stand
    S,
    /// Double if allowed, otherwise hit
    Dh,
    /// Double if allowed, otherwise stand
    Ds,
    /// Split
    P,
    /// Split if DAS allowed, otherwise hit
    Ph,
    /// Surrender if allowed, otherwise hit
    Rh,
    /// Surrender if allowed, otherwise stand
    Rs,
    /// Surrender if allowed, otherwise split
    Rp,
}

#[derive(Debug, Error)]
#[error("unknown cell code: {0:?}")]
pub struct ParseCellCodeError(String);

impl FromStr for CellCode {
    type Err = ParseCellCodeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "H" => Ok(CellCode::H),
            "S" => Ok(CellCode::S),
            "D" | "Dh" => Ok(CellCode::Dh),
            "Ds" => Ok(CellCode::Ds),
            "P" => Ok(CellCode::P),
            "Ph" => Ok(CellCode::Ph),
            "Rh" => Ok(CellCode::Rh),
            "Rs" => Ok(CellCode::Rs),
            "Rp" => Ok(CellCode::Rp),
            _ => Err(ParseCellCodeError(s.to_string())),
        }
    }
}

impl fmt::Display for CellCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // `pad` honors a width, which a chart grid asks for.
        f.pad(match self {
            CellCode::H => "H",
            CellCode::S => "S",
            CellCode::Dh => "Dh",
            CellCode::Ds => "Ds",
            CellCode::P => "P",
            CellCode::Ph => "Ph",
            CellCode::Rh => "Rh",
            CellCode::Rs => "Rs",
            CellCode::Rp => "Rp",
        })
    }
}

impl CellCode {
    /// Whether this code is a split code (P, Ph, or Rp).
    pub fn is_split(self) -> bool {
        matches!(self, CellCode::P | CellCode::Ph | CellCode::Rp)
    }

    /// Resolve this cell code to a concrete action given what's allowed.
    ///
    /// `das`: whether double-after-split is allowed (affects Ph resolution).
    pub fn resolve(self, allowed: AllowedActions, das: bool) -> Action {
        match self {
            CellCode::H => Action::Hit,
            CellCode::S => Action::Stand,
            CellCode::Dh => {
                if allowed.is_allowed(Action::Double) {
                    Action::Double
                } else {
                    Action::Hit
                }
            }
            CellCode::Ds => {
                if allowed.is_allowed(Action::Double) {
                    Action::Double
                } else {
                    Action::Stand
                }
            }
            CellCode::P => {
                if allowed.is_allowed(Action::Split) {
                    Action::Split
                } else {
                    // Unreachable from a chart: `CompiledChart::lookup` plays a
                    // pair that can't split by its total.
                    Action::Hit
                }
            }
            CellCode::Ph => {
                if das && allowed.is_allowed(Action::Split) {
                    Action::Split
                } else {
                    Action::Hit
                }
            }
            CellCode::Rh => {
                if allowed.is_allowed(Action::Surrender) {
                    Action::Surrender
                } else {
                    Action::Hit
                }
            }
            CellCode::Rs => {
                if allowed.is_allowed(Action::Surrender) {
                    Action::Surrender
                } else {
                    Action::Stand
                }
            }
            CellCode::Rp => {
                if allowed.is_allowed(Action::Surrender) {
                    Action::Surrender
                } else if allowed.is_allowed(Action::Split) {
                    Action::Split
                } else {
                    Action::Hit
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_all_codes() {
        let cases = [
            ("H", CellCode::H),
            ("S", CellCode::S),
            ("D", CellCode::Dh),
            ("Dh", CellCode::Dh),
            ("Ds", CellCode::Ds),
            ("P", CellCode::P),
            ("Ph", CellCode::Ph),
            ("Rh", CellCode::Rh),
            ("Rs", CellCode::Rs),
            ("Rp", CellCode::Rp),
        ];
        for (s, expected) in cases {
            assert_eq!(s.parse::<CellCode>().unwrap(), expected, "parsing {s:?}");
        }
    }

    #[test]
    fn parse_invalid() {
        assert!("X".parse::<CellCode>().is_err());
        assert!("".parse::<CellCode>().is_err());
    }

    #[test]
    fn round_trip_display() {
        let codes = [
            CellCode::H,
            CellCode::S,
            CellCode::Dh,
            CellCode::Ds,
            CellCode::P,
            CellCode::Ph,
            CellCode::Rh,
            CellCode::Rs,
            CellCode::Rp,
        ];
        for code in codes {
            let s = code.to_string();
            assert_eq!(s.parse::<CellCode>().unwrap(), code, "round-trip {code:?}");
        }
    }

    #[test]
    fn resolve_dh_allowed() {
        let allowed = AllowedActions::new(
            AllowedActions::HIT | AllowedActions::STAND | AllowedActions::DOUBLE,
        );
        assert_eq!(CellCode::Dh.resolve(allowed, true), Action::Double);
    }

    #[test]
    fn resolve_dh_not_allowed() {
        let allowed = AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND);
        assert_eq!(CellCode::Dh.resolve(allowed, true), Action::Hit);
    }

    #[test]
    fn resolve_ds_not_allowed() {
        let allowed = AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND);
        assert_eq!(CellCode::Ds.resolve(allowed, true), Action::Stand);
    }

    #[test]
    fn resolve_p_allowed() {
        let allowed = AllowedActions::new(
            AllowedActions::HIT | AllowedActions::STAND | AllowedActions::SPLIT,
        );
        assert_eq!(CellCode::P.resolve(allowed, true), Action::Split);
    }

    #[test]
    fn resolve_p_not_allowed() {
        let allowed = AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND);
        assert_eq!(CellCode::P.resolve(allowed, true), Action::Hit);
    }

    #[test]
    fn resolve_ph_with_das() {
        let allowed = AllowedActions::new(
            AllowedActions::HIT | AllowedActions::STAND | AllowedActions::SPLIT,
        );
        assert_eq!(CellCode::Ph.resolve(allowed, true), Action::Split);
    }

    #[test]
    fn resolve_ph_without_das() {
        let allowed = AllowedActions::new(
            AllowedActions::HIT | AllowedActions::STAND | AllowedActions::SPLIT,
        );
        assert_eq!(CellCode::Ph.resolve(allowed, false), Action::Hit);
    }

    #[test]
    fn resolve_rh_allowed() {
        let allowed = AllowedActions::new(
            AllowedActions::HIT | AllowedActions::STAND | AllowedActions::SURRENDER,
        );
        assert_eq!(CellCode::Rh.resolve(allowed, true), Action::Surrender);
    }

    #[test]
    fn resolve_rh_not_allowed() {
        let allowed = AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND);
        assert_eq!(CellCode::Rh.resolve(allowed, true), Action::Hit);
    }

    #[test]
    fn resolve_rp_surrender() {
        let allowed = AllowedActions::new(
            AllowedActions::HIT
                | AllowedActions::STAND
                | AllowedActions::SPLIT
                | AllowedActions::SURRENDER,
        );
        assert_eq!(CellCode::Rp.resolve(allowed, true), Action::Surrender);
    }

    #[test]
    fn resolve_rp_split() {
        let allowed = AllowedActions::new(
            AllowedActions::HIT | AllowedActions::STAND | AllowedActions::SPLIT,
        );
        assert_eq!(CellCode::Rp.resolve(allowed, true), Action::Split);
    }

    #[test]
    fn resolve_rp_hit() {
        let allowed = AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND);
        assert_eq!(CellCode::Rp.resolve(allowed, true), Action::Hit);
    }
}
