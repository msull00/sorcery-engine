//! Typed continuous effects. A power predicate can schedule control after power,
//! but cannot feed a power grant back into its own calculation.
use crate::cards::{CardId, CardType};
use crate::ecs::geometry;
use crate::grid::{GRID_H, Region};
use crate::state::{GameState, Unit};

/// Minion subtype unions. A match is a single nonempty intersection.
#[allow(non_upper_case_globals)]
pub mod tribes {
    use crate::generated_cards::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
    pub struct Tribes(pub(crate) u32);

    impl Tribes {
        /// Constant-expression equivalent of `self | other`.
        pub const fn or(self, other: Self) -> Self {
            Self(self.0 | other.0)
        }
    }

    impl std::ops::BitOr for Tribes {
        type Output = Self;

        fn bitor(self, other: Self) -> Self {
            self.or(other)
        }
    }

    /// A group is a union. An intersection requires a hit in each group.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
    pub enum Filter {
        Any(Tribes),
        Both(Tribes, Tribes),
        Neither(Tribes),
    }

    impl Filter {
        pub(crate) const fn accepts(self, mask: u32) -> bool {
            match self {
                Self::Any(a) => mask & a.0 != 0,
                Self::Both(a, b) => mask & a.0 != 0 && mask & b.0 != 0,
                Self::Neither(a) => mask & a.0 == 0,
            }
        }
    }

    impl From<Tribes> for Filter {
        fn from(types: Tribes) -> Self { Self::Any(types) }
    }

    impl std::ops::BitAnd for Tribes {
        type Output = Filter;
        fn bitand(self, rhs: Self) -> Filter { Filter::Both(self, rhs) }
    }

    impl std::ops::Not for Tribes {
        type Output = Filter;
        fn not(self) -> Filter { Filter::Neither(self) }
    }

    pub const Angel: Tribes = Tribes(ANGEL_MINION_TYPE);
    pub const Beast: Tribes = Tribes(BEAST_MINION_TYPE);
    pub const Demon: Tribes = Tribes(DEMON_MINION_TYPE);
    pub const Dragon: Tribes = Tribes(DRAGON_MINION_TYPE);
    pub const Faerie: Tribes = Tribes(FAERIE_MINION_TYPE);
    pub const Giant: Tribes = Tribes(GIANT_MINION_TYPE);
    pub const Monster: Tribes = Tribes(MONSTER_MINION_TYPE);
    pub const Mortal: Tribes = Tribes(MORTAL_MINION_TYPE);
    pub const Spirit: Tribes = Tribes(SPIRIT_MINION_TYPE);
    pub const Undead: Tribes = Tribes(UNDEAD_MINION_TYPE);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub enum Area {
    Realm,
    Nearby,
    OuterRowSites,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub struct Selector {
    pub area: Area,
    pub allied: bool,
    pub other: bool,
    pub minions: bool,
    pub subtype: Option<tribes::Filter>,
}

pub const fn units() -> Selector {
    Selector {
        area: Area::Realm,
        allied: false,
        other: false,
        minions: false,
        subtype: None,
    }
}

pub const fn minions() -> Selector {
    units().minions()
}
pub const fn nearby() -> Selector {
    Selector {
        area: Area::Nearby,
        ..units()
    }
}
pub const fn outer_row_sites() -> Selector {
    Selector {
        area: Area::OuterRowSites,
        ..units()
    }
}

impl Selector {
    pub const fn allies(self) -> Self {
        Self {
            allied: true,
            ..self
        }
    }
    pub const fn other(self) -> Self {
        Self {
            other: true,
            ..self
        }
    }
    pub const fn minions(self) -> Self {
        Self {
            minions: true,
            ..self
        }
    }
    /// In play this reads the effective types, including ongoing changes.
    pub fn matching(self, types: impl Into<tribes::Filter>) -> Self {
        self.filtered(types.into())
    }

    pub const fn filtered(self, filter: tribes::Filter) -> Self {
        Self { subtype: Some(filter), minions: true, ..self }
    }

    pub const fn of_type(self, subtype: u32) -> Self {
        if subtype == 0 { return Self { subtype: None, ..self.minions() }; }
        self.filtered(tribes::Filter::Any(tribes::Tribes(subtype)))
    }
    /// Apply a signed power modifier to every matching unit.
    pub const fn gain_power(self, amount: i16) -> Grant {
        Grant::Power(self, amount)
    }
    pub const fn control(self) -> Grant {
        Grant::Control(self, None)
    }
    pub const fn power_at_most(self, limit: i16) -> PowerFilter {
        PowerFilter(self, limit)
    }

    /// Candidate filtering only. Position, allegiance and changed types need a board.
    pub fn accepts_printed(self, card: CardId) -> bool {
        let kind = card.def().cast_type();
        (kind == CardType::Minion || (!self.minions && kind == CardType::Avatar))
            && self.subtype.is_none_or(|filter| {
                filter.accepts(crate::generated_cards::MINION_TYPES[card.0 as usize])
            })
    }

    pub(crate) fn matches(self, state: &GameState, source: &Unit, target: &Unit) -> bool {
        if (self.other && source.id == target.id)
            || (self.minions && target.is_avatar)
            || (self.allied
                && source.before_conditional_control() != target.before_conditional_control())
            || self.subtype.is_some_and(|filter| !filter.accepts(state.effective_minion_types(target)))
        {
            return false;
        }
        match self.area {
            Area::Realm => true,
            Area::Nearby => geometry::in_proximity(state, source, target, true),
            Area::OuterRowSites => {
                target.region != Region::Void
                    && geometry::locations(state, target).any(|at| {
                        let row = crate::grid::xy_of(at.sq).1;
                        at.region != Region::Void
                            && (row == 0 || row == GRID_H - 1)
                            && state.sites[usize::from(at.sq)].is_some()
                    })
            }
        }
    }
}

pub struct PowerFilter(Selector, i16);
impl PowerFilter {
    pub const fn control(self) -> Grant {
        Grant::Control(self.0, Some(self.1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grant {
    Power(Selector, i16),
    Control(Selector, Option<i16>),
}

#[cfg(test)]
mod tests {
    use super::{minions, tribes::{Beast, Mortal, Undead}};
    use crate::{
        cards::card_by_name,
        effects::summon_token_at,
        engine::{DeckSpec, create_game_with_first},
        grid::Region,
        state::Site,
    };

    #[test]
    fn printed_minion_filters_check_kind_before_negation() {
        // No printed dual Beast/Undead in this catalogue.
        let dual = (Undead | Beast).0;
        assert!((Undead & Beast).accepts(dual));
        assert!((!(Undead | Beast)).accepts(0));
        assert!(!(!(Undead | Beast)).accepts(dual));
        let predicates = [minions().matching(Undead | Beast), minions().matching(Undead & Beast),
            minions().matching(!(Undead | Beast))];
        for (name, expected) in [
            ("Lightning Bolt", [false, false, false]),
            ("Sorcerer", [false, false, false]),
            ("Foot Soldier", [false, false, true]),
            ("Skeleton", [true, false, false]),
            ("Black Cat", [true, false, false]),
            ("Azuridge Caravan", [false, false, true]), // NO_TRIBE printing correction
        ] {
            let card = card_by_name(name).unwrap();
            assert_eq!(predicates.map(|f| f.accepts_printed(card)), expected, "{name}");
        }
    }

    #[test]
    fn subtype_predicates_use_live_types_and_exclude_avatars() {
        let card = |name| card_by_name(name).unwrap();
        let deck = DeckSpec {
            avatar: card("Sorcerer"),
            atlas: vec![card("Valley"); 10],
            spellbook: vec![card("Foot Soldier"); 10],
            collection: vec![],
        };
        let mut state = create_game_with_first([deck.clone(), deck], 1, 0);
        state.sites[7] = Some(Site::played(card("Valley"), 0, 7));
        let id = summon_token_at(&mut state, "Foot Soldier", 0, 7, Region::Surface).unwrap();
        let soldier = state.units[state.unit_index(id).unwrap()];
        let avatar = *state.avatar_of(0).unwrap();
        let non_mortal = minions().matching(!Mortal);
        let beast = minions().matching(Undead | Beast);
        assert!(!non_mortal.matches(&state, &avatar, &avatar));
        assert!(!non_mortal.matches(&state, &avatar, &soldier));
        assert!(!beast.matches(&state, &avatar, &soldier));
        state.sites[9] = Some(Site::played(card("Bower of Bliss"), 0, 9));
        assert!(non_mortal.matches(&state, &avatar, &soldier));
        assert!(beast.matches(&state, &avatar, &soldier));
        assert!(!beast.accepts_printed(soldier.card));
        assert!(!non_mortal.accepts_printed(soldier.card));
    }
}
