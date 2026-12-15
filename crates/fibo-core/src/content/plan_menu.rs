//! Which Claude plan-confirmation menu is visible on screen: what option 1 would switch to
//! determines which start buttons a phone may offer safely.
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// Live-only classification of Claude's plan-confirmation menu on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlanMenu {
    #[default]
    None,
    /// Option 1 starts in auto mode (or 2.0 auto-accept edits), option 2 asks before edits,
    /// option 3 tells Claude what to change.
    AutoOrManual,
    /// Option 1 switches to bypass permissions, option 2 asks before edits, option 3 tells
    /// Claude what to change: phones must offer only option 2 and option 3, never option 1.
    ManualOnly,
}

impl PlanMenu {
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

impl Serialize for PlanMenu {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::None => serializer.serialize_bool(false),
            // Keep the old boolean wire shape for AutoOrManual so an older reader stays compatible.
            Self::AutoOrManual => serializer.serialize_bool(true),
            Self::ManualOnly => serializer.serialize_str("manual_only"),
        }
    }
}

impl<'de> Deserialize<'de> for PlanMenu {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl de::Visitor<'_> for Visitor {
            type Value = PlanMenu;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a boolean or plan menu variant string")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(if v {
                    PlanMenu::AutoOrManual
                } else {
                    PlanMenu::None
                })
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                match v {
                    "none" | "" => Ok(PlanMenu::None),
                    "auto_or_manual" => Ok(PlanMenu::AutoOrManual),
                    "manual_only" => Ok(PlanMenu::ManualOnly),
                    other => Err(E::unknown_variant(
                        other,
                        &["none", "auto_or_manual", "manual_only"],
                    )),
                }
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plan_menu_keeps_boolean_compatibility_and_distinguishes_manual_only() {
        assert_eq!(serde_json::to_value(PlanMenu::None).unwrap(), json!(false));
        assert_eq!(
            serde_json::to_value(PlanMenu::AutoOrManual).unwrap(),
            json!(true)
        );
        assert_eq!(
            serde_json::to_value(PlanMenu::ManualOnly).unwrap(),
            json!("manual_only")
        );

        assert_eq!(
            serde_json::from_value::<PlanMenu>(json!(false)).unwrap(),
            PlanMenu::None
        );
        assert_eq!(
            serde_json::from_value::<PlanMenu>(json!(true)).unwrap(),
            PlanMenu::AutoOrManual
        );
        assert_eq!(
            serde_json::from_value::<PlanMenu>(json!("auto_or_manual")).unwrap(),
            PlanMenu::AutoOrManual
        );
        assert_eq!(
            serde_json::from_value::<PlanMenu>(json!("manual_only")).unwrap(),
            PlanMenu::ManualOnly
        );
    }
}
