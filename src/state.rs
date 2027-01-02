//! Compact, cache-friendly GameState designed for ultra-fast cloning in beam/MCTS search.

use crate::generated_rule_permissions::WallRule;
use crate::cards::{CardId, CardType, Element, Keywords, Thresholds};
use crate::collection::CollectionPrompt;
use crate::combat::Battle;
use crate::engine::DeckChoice;
use crate::generated_effects::{CARD_IR, affinity_bonus};
use crate::grid::{ALL_SQUARES_MASK, BorderMask, Loc, Region, TerrainMasks, bit, reachable_masks_with_rules, sq_of};
use crate::ecs::world::Realm;
use smallvec::SmallVec;

/// Paired with a live unit ID to identify one application across delayed choices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct SleepId(u32);

#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct SleepState {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    asleep: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "SleepId::initial"))]
    sleep_id: SleepId,
}

impl SleepId {
    #[cfg(feature = "serde")]
    fn initial(&self) -> bool { self.0 == 0 }
}

/// Raw seat index, 0 or 1, used by engine state and action operands.
/// Hosts name players with [crate::ecs::world::Player].
pub type PlayerId = u8;
/// Cards stored in place. The realm holds any number, and more than this use the heap.
pub(crate) const INLINE_UNITS: usize = 40;
pub(crate) const INLINE_ARTIFACTS: usize = 16;
pub(crate) const INLINE_AURAS: usize = 8;
/// A list with about one entry for each unit or artifact in the realm.
pub(crate) type PerUnit<T> = smallvec::SmallVec<[T; INLINE_UNITS]>;
pub(crate) type PerArtifact<T> = smallvec::SmallVec<[T; INLINE_ARTIFACTS]>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum GameFormat {
    #[default]
    Constructed,
    Limited,
    Casual,
}

/// Optional Codex event rules, independent of the deck construction format.
/// The default preserves the standard opening and simultaneous death-blow draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct TournamentRules {
    /// After both mulligans the second player may inspect one deck's top card
    /// and may place it on the bottom of that deck.
    pub second_player_look: bool,
    /// Ignore a pair of simultaneous death blows and continue playing.
    pub ignore_simultaneous_death_blows: bool,
}

#[cfg(feature = "serde")]
impl TournamentRules {
    pub(crate) fn is_standard(&self) -> bool { *self == Self::default() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum Phase {
    Mulligan = 0,
    Start = 1,
    Main = 2,
    Over = 3,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Site {
    pub card: CardId,
    /// The real card of a face-down trap. While hidden, card is its basic-site disguise.
    pub face_down: Option<CardId>,
    /// The physical card was publicly revealed before this face-down play.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub trap_revealed: bool,
    /// Printed card of a site that entered as a copy.
    pub copy_card: Option<CardId>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub foundation: Option<Foundation>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub entered_turn: Option<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub pre_deed: Option<PlayerId>,
    /// Nobody controlled this Rubble before the loan that `pre_deed` undoes.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub pre_deed_neutral: bool,
    pub entered_at: u32,
    /// Last entity before this Bower entered, on the passive ability clock.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub bower_after: Option<u16>,
    /// None outside a cycle. Within one, true once the Bower has applied.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub ordered_bower: Option<bool>,
    pub vault_claimed: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub successfully_attacked: bool,
    pub owner: PlayerId,
    pub controller: PlayerId,
    pub sq: u8,
    /// No player controls this site. A transformation preserves that state even
    /// when Rubble becomes another site. Use `is_rubble_token` for card identity.
    pub is_rubble: bool,
    pub flooded_at: Option<u32>,
    pub temporary_flood_at: Option<u32>,
    pub standing_wave_at: [Option<std::num::NonZeroU32>; 2],
    /// Usage follows the site through shifts, swaps and changes of control.
    #[cfg_attr(feature = "serde", serde(rename = "floodplain_used"))]
    pub activated_this_turn: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub triggered_this_turn: bool,
    /// The first qualifying entry is spent for this site's entire lifetime.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub first_entry_spent: bool,
    #[cfg_attr(feature = "serde", serde(rename = "cloud_city_flew_turn", skip_serializing_if = "Option::is_none"))]
    pub flight_turn: Option<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub combat_turn: Option<u16>,
    pub tapped: bool,
    pub silenced: bool,
    pub ward: bool,
    pub temporary_affinity: Thresholds,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub chosen_affinity: Option<Element>,
}

/// Mirror sites inherit the characteristics but own no additional physical card.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature="serde",derive(serde::Serialize))]
pub struct Foundation {
    pub printed: CardId,
    pub physical: Option<(CardId,PlayerId)>,
}

impl Site {
    pub(crate) fn rubble(owner: PlayerId, sq: u8) -> Self {
        Self {
            is_rubble: true,
            ..Self::played(crate::generated_rule_permissions::RUBBLE_SITE, owner, sq)
        }
    }

    pub fn name(&self) -> &'static str {
        if self.foundation.is_some() { "The Tower of Babel" } else { self.card.def().name }
    }
    pub fn has_rarity(&self, rarity: crate::cards::Rarity) -> bool {
        self.card.def().rarity == rarity || self.foundation.is_some_and(|base|base.printed.def().rarity==rarity)
    }
    pub fn played(card: CardId, controller: PlayerId, sq: u8) -> Self {
        let disguise = crate::generated_cards::trap_disguise(card);
        Self {
            face_down: disguise.map(|_| card),
            ..Self::entering_as(disguise.unwrap_or(card), controller, sq)
        }
    }

    /// Entry rules see the effective site, including a copied site or a
    /// face-down trap's basic-site disguise. The physical owner is unchanged.
    pub(crate) fn entering_as(visible: CardId, controller: PlayerId, sq: u8) -> Self {
        Self {
            card: visible,
            face_down: None,
            trap_revealed: false,
            copy_card: None,
            foundation: None,
            entered_turn: None,
            pre_deed: None,
            pre_deed_neutral: false,
            entered_at: 0,
            bower_after: None,
            ordered_bower: None,
            vault_claimed: false,
            successfully_attacked: false,
            owner: controller,
            controller: if matches!(visible.terrain_policy(), Some(crate::generated_rule_permissions::TerrainPolicy::EnterUnderOpponent)) {
                1 - controller
            } else {
                controller
            },
            sq,
            is_rubble: false,
            flooded_at: None,
            temporary_flood_at: None,
            standing_wave_at: [None; 2],
            activated_this_turn: false,
            triggered_this_turn: false,
            first_entry_spent: false,
            flight_turn: None,
            combat_turn: None,
            tapped: false,
            silenced: false,
            ward: visible.def().keywords.has(Keywords::WARD),
            temporary_affinity: Thresholds::default(),
            chosen_affinity: None,
        }
    }

    pub fn physical_card(&self) -> CardId {
        self.copy_card.or(self.face_down).unwrap_or(self.card)
    }

    /// Gives control for as long as an ongoing effect says so.
    pub(crate) fn lend_to(&mut self, player: PlayerId) {
        if self.pre_deed.is_none() {
            self.pre_deed = Some(self.controller);
            self.pre_deed_neutral = self.is_rubble;
        }
        self.controller = player;
        self.is_rubble = false;
    }

    pub(crate) fn end_loan(&mut self) {
        if let Some(controller) = self.pre_deed.take() {
            self.controller = controller;
            self.is_rubble = std::mem::take(&mut self.pre_deed_neutral);
        }
    }

    pub(crate) fn give_to(&mut self, player: PlayerId) {
        self.pre_deed = None;
        self.pre_deed_neutral = false;
        self.controller = player;
        self.is_rubble = false;
    }

    /// The token itself, whoever controls it. A site that copies Rubble is still a card.
    pub(crate) fn is_rubble_token(&self) -> bool {
        self.physical_card() == crate::generated_rule_permissions::RUBBLE_SITE
    }

    pub(crate) fn replaceable_rubble(&self) -> bool {
        // A site transformed from Rubble may have no controller either, but it isn't Rubble.
        (self.is_rubble && self.is_rubble_token()) || self.card.replaceable_as_rubble()
    }

    pub(crate) fn affinity(&self) -> Thresholds {
        let mut affinity = self.card.def().thresholds;
        if let Some(base) = self.foundation { affinity.add(base.printed.def().thresholds); }
        if let Some(element) = self.chosen_affinity {
            element.add_affinity(&mut affinity);
        }
        affinity.add(self.temporary_affinity);
        affinity
    }

    pub(crate) fn latest_flood(&self) -> Option<u32> {
        self.flooded_at.max(self.temporary_flood_at)
            .max(self.standing_wave_at[0].map(std::num::NonZeroU32::get))
            .max(self.standing_wave_at[1].map(std::num::NonZeroU32::get))
    }

    pub(crate) fn blocks_three_power_entry(&self) -> bool {
        !self.is_rubble && matches!(self.card.terrain_policy(), Some(crate::generated_rule_permissions::TerrainPolicy::ForbidEntry { .. }))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum Mutation {
    Airborne,
    Ranged,
    Lethal,
    Power,
}

impl Mutation {
    pub(crate) const OPTIONS: [Self; 4] = [Self::Airborne, Self::Ranged, Self::Lethal, Self::Power];
}

/// Sparse checkpoints for derived control. Unit.controller is the published
/// result. Ownership never participates in restoring the input to the pass.
/// Packed into 1 byte: bits 0..2 = base (0=None, 1=Some(0), 2=Some(1)),
/// bits 2..4 = at_power (0=None, 1=Some(0), 2=Some(1)).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct ControlLayers(u8);

impl ControlLayers {
    #[inline(always)]
    fn decode(bits: u8) -> Option<PlayerId> {
        match bits & 0b11 {
            1 => Some(0),
            2 => Some(1),
            _ => None,
        }
    }

    #[inline(always)]
    fn encode(player: PlayerId) -> u8 {
        debug_assert!(player < 2);
        player + 1
    }

    #[inline(always)]
    fn base(self) -> Option<PlayerId> {
        Self::decode(self.0)
    }

    #[inline(always)]
    fn at_power(self) -> Option<PlayerId> {
        Self::decode(self.0 >> 2)
    }

    #[inline(always)]
    fn set_base(&mut self, player: PlayerId) {
        self.0 = (self.0 & !0b0011) | Self::encode(player);
    }

    #[inline(always)]
    fn set_at_power_if_none(&mut self, player: PlayerId) {
        if self.0 & 0b1100 == 0 {
            self.0 |= Self::encode(player) << 2;
        }
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for ControlLayers {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        if let Some(base) = self.base() {
            map.serialize_entry("pre_king", &base)?;
        }
        if let Some(at_power) = self.at_power() {
            map.serialize_entry("pre_piper", &at_power)?;
        }
        map.end()
    }
}

impl Unit {
    pub(crate) fn base_controller(&self) -> PlayerId {
        self.control.base().unwrap_or(self.before_conditional_control())
    }

    pub(crate) fn before_conditional_control(&self) -> PlayerId {
        self.control.at_power().unwrap_or(self.controller)
    }

    /// Pied Piper gave this unit to its current controller.
    pub(crate) fn conditionally_controlled(&self) -> bool {
        self.control.at_power().is_some()
    }

    pub(crate) fn reset_control(&mut self) {
        self.controller = self.base_controller();
        self.control = ControlLayers::default();
    }

    pub(crate) fn apply_control(&mut self, controller: PlayerId) {
        let base = self.base_controller();
        self.control.set_base(base);
        self.controller = controller;
    }

    pub(crate) fn apply_conditional_control(&mut self, controller: PlayerId) {
        self.control.set_at_power_if_none(self.controller);
        self.controller = controller;
    }

    #[inline(always)]
    pub(crate) fn disable_until_start_mask(&self) -> u8 {
        self.disable_until_start.map_or(0, std::num::NonZeroU8::get)
    }

    #[inline(always)]
    pub(crate) fn add_disable_until_start(&mut self, expiry_bits: u8) {
        let mask = self.disable_until_start_mask() | expiry_bits;
        self.disable_until_start = std::num::NonZeroU8::new(mask);
    }

    #[inline(always)]
    pub(crate) fn add_shrink_until(&mut self, expiry_bits: u8) {
        let mask = self.shrink_until.map_or(0, std::num::NonZeroU8::get) | expiry_bits;
        self.shrink_until = std::num::NonZeroU8::new(mask);
    }
}

/// Why a particular unit must enter the next death scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum DeathRequest {
    Destroy,
    Sacrifice,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Unit {
    pub id: u16,
    pub card: CardId,
    pub owner: PlayerId,
    pub controller: PlayerId,
    pub sq: u8,
    /// The region at `sq`. An oversized unit that is below says so here even when `sq` is a void.
    /// [`locations`](crate::ecs::geometry::locations) has the region of every part.
    pub region: Region,
    pub is_avatar: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub flipped: bool,
    pub tapped: bool,
    pub skip_untap: bool,
    pub damage: i16,
    pub life: i16,
    pub deaths_door: bool,
    pub door_turn: u16,
    pub entered_turn: u16,
    pub power_mod: i8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) animist_spirit_power: Option<i16>,
    pub temp_power: i8,
    pub extra_keywords: Keywords,
    pub temp_keywords: Keywords,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub mutation: Option<Mutation>,
    pub stealth: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) pending_stealth_loss: bool,
    pub ward: bool,
    pub silenced: bool,
    pub disabled: bool,
    pub(crate) court_disabled: bool,
    pub(crate) location_disabled: bool,
    /// It was disabled at Permafrost, which makes that last until it leaves.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) held_disabled: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) suppress_disables: bool,
    pub(crate) lives_spent: u8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) death_request: Option<DeathRequest>,
    /// Lethal damage landed since the last death scan. Its amount is only what was dealt.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) lethally_damaged: bool,
    pub(crate) marked_for_death: bool,
    pub(crate) defer_death_retry: bool,
    pub carried_by: Option<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) cage_prison: Option<std::num::NonZeroU16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) cage_disabled: bool,
    /// One bit per player whose next turn ends an applied disable.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) disable_until_start: Option<std::num::NonZeroU8>,
    pub(crate) turn_actions: u8,
    /// Element symbols on spells this occurrence has actually cast this turn.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "zero_elements"))]
    pub(crate) cast_elements: u8,
    /// Accepted casts by this Avatar occurrence, including effects that cast copies.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "zero_casts"))]
    pub(crate) spells_cast_this_turn: u16,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) footprint: Option<crate::ecs::geometry::Footprint>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) copied_from: Option<CardId>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) twin_of: Option<std::num::NonZeroU16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) constricted_by: Option<std::num::NonZeroU16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) inherited: Option<(std::num::NonZeroU16, CardId)>,
    #[cfg_attr(feature="serde",serde(skip_serializing_if="Option::is_none"))]
    pub(crate) cast_effect: Option<crate::summon::CastEffect>,
    // A continuous source can go away. Never erase an independent silence.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) ongoing_silence: bool,
    /// In a silence cycle, remember whether this animated Rain applied.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) ordered_rain: Option<bool>,
    /// Derived at the passive layer. Resolving grants during a terrain query
    /// would recurse through artifacts protected by a nearby site.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) granted_flood: bool,
    /// Like flooding, suppressing affinity can change the terrain used for protection.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) granted_suppresses_affinity: bool,
    /// Terrain may depend on The Empyrean before artifact protection can be queried.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) granted_angel: bool,
    /// Unit::is_disabled has no board to query for a borrowed Arctic Fox.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) granted_disable_immunity: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) killed_minion: bool,
    // Victims' controllers, by seat. The identity follows this unit only while in play.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "zero_elements"))]
    pub(crate) killed_for_this_turn: u8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "zero_elements"))]
    pub(crate) killed_for_last_turn: u8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "zero_elements"))]
    pub(crate) pilgrim_corners: u8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) mesmerism: Option<(PlayerId, u16)>,
    // Simultaneous entries may have a different passive order from their Genesis order.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) passive_timestamp: Option<std::num::NonZeroU16>,
    #[cfg_attr(feature = "serde", serde(flatten))]
    pub(crate) control: ControlLayers,
    // One expiry bit per casting player. Multiple Shrinks can overlap.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) shrink_until: Option<std::num::NonZeroU8>,
    pub(crate) burrowed_safely: bool,
    #[cfg_attr(feature = "serde", serde(flatten))]
    pub(crate) sleep: SleepState,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) max_life: Option<i16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) temp_silence: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) airborne_until_start: Option<std::num::NonZeroU8>,
    /// Each live sequence holds one contribution until its own cleanup.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) resolving_flights: Option<std::num::NonZeroU8>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "zero_i8"))]
    pub(crate) temp_movement: i8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    /// New controller this turn, with when the effect began.
    pub(crate) temp_control: Option<(PlayerId, u16)>,
}

#[cfg(feature = "serde")]
fn zero_i8(value: &i8) -> bool { *value == 0 }

#[cfg(feature = "serde")]
fn zero_elements(value: &u8) -> bool { *value == 0 }

#[cfg(feature = "serde")]
fn zero_casts(value: &u16) -> bool { *value == 0 }

impl Unit {
    /// Initial state shared by opening avatars and entering minions. The realm assigns the ID.
    pub(crate) fn new(card: CardId, owner: PlayerId, controller: PlayerId, dest: Loc) -> Self {
        Self {
            id: 0,
            card,
            owner,
            controller,
            sq: dest.sq,
            region: dest.region,
            is_avatar: false,
            flipped: false,
            tapped: false,
            skip_untap: false,
            damage: 0,
            life: 0,
            deaths_door: false,
            door_turn: 0,
            entered_turn: 0,
            power_mod: 0,
            animist_spirit_power: None,
            temp_power: 0,
            extra_keywords: Keywords::default(),
            temp_keywords: Keywords::default(),
            mutation: None,
            stealth: false,
            pending_stealth_loss: false,
            ward: false,
            silenced: false,
            disabled: false,
            court_disabled: false,
            location_disabled: false,
            held_disabled: false,
            suppress_disables: false,
            lives_spent: 0,
            death_request: None,
            lethally_damaged: false,
            marked_for_death: false,
            defer_death_retry: false,
            carried_by: None,
            cage_prison: None,
            cage_disabled: false,
            disable_until_start: None,
            turn_actions: 0,
            cast_elements: 0,
            spells_cast_this_turn: 0,
            ongoing_silence: false,
            ordered_rain: None,
            granted_flood: false,
            granted_suppresses_affinity: false,
            granted_angel: false,
            granted_disable_immunity: false,
            killed_minion: false,
            killed_for_this_turn: 0,
            killed_for_last_turn: 0,
            pilgrim_corners: 0,
            mesmerism: None,
            passive_timestamp: None,
            control: Default::default(),
            shrink_until: None,
            footprint: None,
            copied_from: None,
            twin_of: None,
            constricted_by: None,
            inherited: None,
            cast_effect: None,
            burrowed_safely: false,
            sleep: Default::default(),
            max_life: None,
            temp_silence: false,
            airborne_until_start: None,
            resolving_flights: None,
            temp_movement: 0,
            temp_control: None,
        }
    }

    pub fn physical_card(&self) -> CardId {
        self.copied_from.unwrap_or(self.card)
    }

    pub fn max_life(&self) -> i16 {
        self.max_life
            .unwrap_or_else(|| i16::from(self.card.def().life.unwrap_or(20)))
    }

    /// Player life survives both Avatar replacement and restoration of
    /// an archived board. Neither is a new arrival at Death's Door.
    pub(crate) fn retain_player_life(&mut self, live: &Self) {
        self.life = live.life;
        self.max_life = live.max_life;
        self.deaths_door = live.deaths_door;
        self.door_turn = live.door_turn;
    }

    /// "The Storyline isn't archived" (FAQ, Kairos the Archivist). A unit that returns to an earlier
    /// state is still dying, or about to lose Stealth, if what is resolving now says so. Nothing that
    /// was resolving when the archive was made comes back. `live` is this same unit, if it's here.
    pub(crate) fn retain_storyline(&mut self, live: Option<&Self>) {
        self.death_request = live.and_then(|unit| unit.death_request);
        self.lethally_damaged = live.is_some_and(|unit| unit.lethally_damaged);
        self.marked_for_death = live.is_some_and(|unit| unit.marked_for_death);
        self.defer_death_retry = live.is_some_and(|unit| unit.defer_death_retry);
        self.pending_stealth_loss = live.is_some_and(|unit| unit.pending_stealth_loss);
        self.resolving_flights = live.and_then(|unit| unit.resolving_flights);
    }

    /// Codex, Wounded. Avatars track lost life. Minions track damage
    /// marks, which are cleared at the end of the turn.
    pub fn is_wounded(&self) -> bool {
        if self.is_avatar { self.life < self.max_life() } else { self.damage > 0 }
    }

    pub fn lives_spent(&self) -> u8 {
        self.lives_spent
    }

    pub(crate) fn is_animist_spirit(&self) -> bool {
        self.animist_spirit_power.is_some()
    }

    pub(crate) fn printed_keywords(&self) -> Keywords {
        if self.is_animist_spirit() { Keywords::default() } else { self.card.def().keywords }
    }

    pub fn minion_types(&self) -> u32 {
        if self.cast_effect==Some(crate::summon::CastEffect::Undead) { return crate::generated_cards::UNDEAD_MINION_TYPE; }
        use crate::generated_cards::{ALL_MINION_TYPES, MINION_TYPES};
        if self.is_animist_spirit() {
            return crate::generated_cards::SPIRIT_MINION_TYPE;
        }
        if let Some(rule) = self.card.site_transform() {
            return rule.tribe.0;
        }
        if matches!(self.card.unit_trait(), Some(crate::generated_rule_permissions::UnitTrait::AllTypesAndElements { .. })) && !self.silenced && !self.independently_disabled() {
            // Types come before the effects that disable a minion where it stands.
            // Such an effect cannot undo itself by taking away the type it looked for.
            ALL_MINION_TYPES
        } else {
            MINION_TYPES[self.card.0 as usize]
        }
    }

    /// Intrinsic placement restriction, including forced moves, cargo and teleports.
    /// Terrain, keywords and entry effects can further restrict a destination.
    pub(crate) fn allows_region(&self, region: Region) -> bool {
        !self.is_avatar || region == Region::Surface
    }

    #[inline]
    pub fn is_alive(&self) -> bool {
        !self.marked_for_death && self.death_request.is_none()
    }

    pub(crate) fn request_destruction(&mut self) {
        // An additional destruction effect cannot undo a paid sacrifice.
        self.death_request.get_or_insert(DeathRequest::Destroy);
    }

    pub(crate) fn is_marked_for_destruction(&self) -> bool {
        self.death_request == Some(DeathRequest::Destroy)
    }

    pub(crate) fn request_sacrifice(&mut self) {
        self.death_request = Some(DeathRequest::Sacrifice);
    }

    pub fn is_asleep(&self) -> bool {
        self.sleep.asleep
    }

    /// End the current sleep without resetting its generation.
    pub fn wake(&mut self) {
        self.sleep.asleep = false;
    }

    pub(crate) fn fall_asleep(&mut self) -> SleepId {
        self.sleep.sleep_id.0 = self.sleep.sleep_id.0.checked_add(1).expect("sleep identity exhausted");
        self.sleep.asleep = true;
        self.sleep.sleep_id
    }

    pub(crate) fn still_asleep(&self, id: SleepId) -> bool {
        self.sleep.asleep && self.sleep.sleep_id == id && self.is_alive()
    }

    pub fn is_disabled(&self) -> bool {
        !self.suppress_disables
            && (self.location_disabled || self.has_disable_effect())
            && !crate::catalog::artifacts_avatars::cannot_be_disabled(self)
    }

    pub(crate) fn independently_disabled(&self) -> bool {
        !self.suppress_disables && self.has_disable_effect()
            && !crate::catalog::artifacts_avatars::cannot_be_disabled(self)
    }

    fn has_disable_effect(&self) -> bool {
        self.disabled
            || (self.constricted_by.is_some()
                && self.constricted_by.map(std::num::NonZeroU16::get) == self.carried_by)
            || self.court_disabled
            || self.cage_disabled
            || self.disable_until_start.is_some()
            || self.is_asleep()
    }

    pub fn cage(&self) -> Option<u16> {
        self.cage_prison.map(std::num::NonZeroU16::get)
    }

    /// Whatever carries this unit. An animated Cage of Sidrak is a unit, and
    /// its prisoners go where it goes.
    pub(crate) fn bearer(&self) -> Option<u16> {
        self.carried_by.or(self.cage())
    }

    /// Stop being carried, whether by a unit or by a Cage.
    pub(crate) fn put_down(&mut self) {
        self.carried_by = None;
        self.cage_prison = None;
        self.cage_disabled = false;
    }

    pub(crate) const PICKED_UP: u8 = 1;
    pub(crate) const DROPPED: u8 = 2;
    pub(crate) const INTERACTED: u8 = 4;
    pub(crate) const ACTIVATED: u8 = 8;
    pub(crate) const ATTACKED: u8 = 16;
    pub(crate) const FOUGHT: u8 = 32;
    /// A directional action has its own budget when a unit gains another ability.
    pub(crate) const AIMED: u8 = 64;
    pub(crate) const DISCARD_BLAST: u8 = 128;

    /// A special ability or cast spends the interaction now, but loses the
    /// existing Stealth mark only when the Storyline empties (Codex, Stealth).
    pub(crate) fn begin_interaction(&mut self) {
        self.turn_actions |= Self::INTERACTED;
        self.pending_stealth_loss |= self.stealth;
    }

    /// A cost, strike, or damage can consume that mark earlier.
    pub(crate) fn interact(&mut self) {
        self.turn_actions |= Self::INTERACTED;
        self.pending_stealth_loss = false;
        self.stealth = false;
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Artifact {
    pub id: u16,
    pub card: CardId,
    pub owner: PlayerId,
    /// Who conjured it. They control a Monument, or an artifact that becomes a minion.
    /// Whoever carries an artifact controls it instead, see `World::artifact_controller`.
    pub controller: PlayerId,
    pub sq: u8,
    pub region: Region,
    pub carried_by: Option<u16>,
    pub tapped: bool,
    pub facing: u8,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Aura {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub animation: Option<u8>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub copied_from: Option<CardId>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub mesmerism: Option<(PlayerId, u16)>,
    pub owner: PlayerId,
    pub id: u16,
    pub card: CardId,
    pub controller: PlayerId,
    pub sq_mask: u32,
    pub entered_turn: u16,
    pub entered_at: u32,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub border: Option<crate::grid::Border>,
}

impl Aura {
    pub(crate) fn unanimated_controller(&self) -> PlayerId {
        self.mesmerism.map_or(self.controller, |(controller, _)| controller)
    }
}

#[derive(Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct PlayerState {
    pub avatar_unit_id: u16,
    pub(crate) mana_spent: u16,
    pub(crate) mana_gained: u16,
    pub kept_hand: bool,
    pub hand: Vec<CardId>,
    pub spellbook: SmallVec<[CardId; 64]>,
    pub atlas: SmallVec<[CardId; 36]>,
    pub cemetery: SmallVec<[CardId; 64]>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) plundered_cemetery: Vec<usize>,
    /// Ordered physical slots deposited by deaths this turn, not by discard or mill.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "SmallVec::is_empty"))]
    pub(crate) died_this_turn: SmallVec<[usize; 1]>,
    pub banished: Vec<CardId>,
    pub collection: Vec<CardId>,
    // Card knowledge is projected per viewer rather than duplicated in the
    // privileged row archive. Public hand entries carry multiplicity, not slots.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) reveals: Option<Box<PublicReveals>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) visible_summons: (usize,bool),
}

#[derive(Clone, Debug, Default)]
struct KnownHand {
    faces: SmallVec<[CardId; 2]>,
    backs: HandBacks,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PublicReveals {
    public: KnownHand,
    // Only a private look needs an additional visibility record. A new
    // public reveal updates both records. A hidden draw updates neither.
    opponent: Option<Box<KnownHand>>,
    atlas_top: Option<CardId>,
    spellbook_top: Option<CardId>,
    known_spellbook: KnownDeckEnds,
    known_atlas: KnownDeckEnds,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct KnownDeckEnds {
    pub top: Option<CardId>,
    pub bottom: Option<CardId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CardBack {
    Avatar,
    Site,
    Spell,
}

impl CardBack {
    fn of(card: CardId) -> Self {
        match card.def().card_type {
            CardType::Avatar => Self::Avatar,
            CardType::Site => Self::Site,
            CardType::Minion | CardType::Magic | CardType::Artifact | CardType::Aura => Self::Spell,
        }
    }
}

/// Counts by printed back, without revealing positions or faces.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct HandBacks {
    pub avatar: usize,
    pub site: usize,
    pub spell: usize,
}

impl HandBacks {
    pub(crate) fn of(hand: &[CardId]) -> Self {
        let mut backs = Self::default();
        for &card in hand {
            *backs.count_mut(CardBack::of(card)) += 1;
        }
        backs
    }

    fn count_mut(&mut self, back: CardBack) -> &mut usize {
        match back {
            CardBack::Avatar => &mut self.avatar,
            CardBack::Site => &mut self.site,
            CardBack::Spell => &mut self.spell,
        }
    }

    fn forget_departure(&mut self, possible: impl Fn(CardBack) -> bool) {
        for back in [CardBack::Avatar, CardBack::Site, CardBack::Spell]
            .into_iter()
            .filter(|&back| possible(back))
        {
            let count = self.count_mut(back);
            *count = count.saturating_sub(1);
        }
    }
}

impl PublicReveals {
    fn hands_mut(&mut self) -> impl Iterator<Item = &mut KnownHand> {
        std::iter::once(&mut self.public).chain(self.opponent.as_deref_mut())
    }
}

impl PlayerState {
    pub(crate) fn reveal_into_hand(&mut self, card: CardId) {
        self.hand.push(card);
        self.reveal_hand_card(card);
    }

    /// Remember the faces at the time of a look. Public information is unchanged.
    pub(crate) fn show_hand_to_opponent(&mut self) {
        let reveals = self.reveals.get_or_insert_with(Default::default);
        let known = reveals.opponent.get_or_insert_with(Default::default);
        known.faces.clear();
        known.faces.extend_from_slice(&self.hand);
        known.backs = HandBacks::default();
    }

    pub(crate) fn private_hand_view(&self) -> Option<(&[CardId], HandBacks)> {
        let known = self.reveals.as_ref()?.opponent.as_ref()?;
        Some((&known.faces, known.backs))
    }

    /// Note that an already drawn card was revealed.
    pub(crate) fn receive_card(&mut self, card: CardId, revealed: bool) {
        if revealed {
            self.reveal_into_hand(card);
        } else {
            self.hand.push(card);
        }
    }

    pub(crate) fn reveal_hand_card(&mut self, card: CardId) {
        for hand in self.reveals.get_or_insert_with(Default::default).hands_mut() {
            hand.faces.push(card);
        }
    }

    /// Note that the whole hand was revealed.
    pub(crate) fn reveal_whole_hand(&mut self) {
        let reveals = self.reveals.get_or_insert_with(Default::default);
        reveals.public.faces = self.hand.iter().copied().collect();
        reveals.public.backs = HandBacks::default();
        reveals.opponent = None;
    }

    pub(crate) fn reveal_back_into_hand(&mut self, card: CardId) {
        self.hand.push(card);
        let reveals = self.reveals.get_or_insert_with(Default::default);
        for hand in reveals.hands_mut() {
            *hand.backs.count_mut(CardBack::of(card)) += 1;
        }
    }

    pub(crate) fn reveal_site_only_hand(&mut self) {
        if !self.hand.is_empty() {
            let reveals = self.reveals.get_or_insert_with(Default::default);
            for hand in reveals.hands_mut() {
                let known_sites = hand.faces.iter().filter(|&&card| CardBack::of(card) == CardBack::Site).count();
                hand.backs = HandBacks {
                    site: self.hand.len().saturating_sub(known_sites),
                    ..HandBacks::default()
                };
            }
        }
    }

    pub(crate) fn remove_cemetery_card(&mut self, index: usize, _: crate::access_fee::Fee) -> CardId {
        fn shift(slot: &mut usize, removed: usize) -> bool {
            if *slot == removed {
                return false;
            }
            *slot -= usize::from(*slot > removed);
            true
        }
        self.plundered_cemetery.retain_mut(|slot| shift(slot, index));
        self.died_this_turn.retain(|slot| shift(slot, index));
        self.cemetery.remove(index)
    }

    /// Take the first physical copy of `card` and keep the order of the rest.
    pub(crate) fn take_from_collection(&mut self, card: CardId, fee: crate::access_fee::Fee) -> Option<CardId> {
        let index = self.collection.iter().position(|&held| held == card)?;
        Some(self.remove_collection_card(index, fee))
    }

    pub(crate) fn remove_collection_card(&mut self, index: usize, _: crate::access_fee::Fee) -> CardId {
        self.collection.remove(index)
    }

    pub(crate) fn remove_hand_card(&mut self, index: usize) -> CardId {
        let card = self.hand.remove(index);
        // A public departure of a card name can consume any known copy of
        // that name. The observer cannot distinguish equal hidden copies.
        if let Some(reveals) = self.reveals.as_mut() {
            let back = CardBack::of(card);
            for hand in reveals.hands_mut() {
                if let Some(known) = hand.faces.iter().position(|&known| known == card) {
                    hand.faces.remove(known);
                }
                hand.backs.forget_departure(|possible| back == possible);
            }
        }
        card
    }

    pub(crate) fn remove_hidden_hand_card(
        &mut self,
        index: usize,
        possible_back: impl Fn(CardBack) -> bool,
        possible_name: impl Fn(CardId) -> bool,
    ) -> CardId {
        let card = self.hand.remove(index);
        if let Some(reveals) = self.reveals.as_mut() {
            for hand in reveals.hands_mut() {
                hand.faces.retain(|known| !possible_name(*known));
                hand.backs.forget_departure(&possible_back);
            }
        }
        card
    }

    pub(crate) fn take_atlas_top(&mut self) -> Option<(CardId, bool)> {
        let known = self.reveals.as_mut().and_then(|reveals| reveals.atlas_top.take());
        let card = self.atlas.pop()?;
        self.forget_popped_top(DeckChoice::Atlas, self.atlas.len());
        Some((card, known == Some(card)))
    }

    pub(crate) fn take_spellbook_top(&mut self) -> Option<CardId> {
        let card = self.spellbook.pop()?;
        self.forget_popped_top(DeckChoice::Spellbook, self.spellbook.len());
        Some(card)
    }

    fn forget_popped_top(&mut self, deck: DeckChoice, len: usize) {
        if let Some(reveals) = self.reveals.as_mut() {
            let ends = match deck {
                DeckChoice::Spellbook => {
                    reveals.spellbook_top = None;
                    &mut reveals.known_spellbook
                }
                DeckChoice::Atlas => &mut reveals.known_atlas,
            };
            ends.top = if len == 1 { ends.bottom } else { None };
            if len == 0 {
                ends.bottom = None;
            }
        }
    }

    pub(crate) fn forget_atlas_order(&mut self) {
        if let Some(reveals) = self.reveals.as_mut() {
            reveals.known_atlas = KnownDeckEnds::default();
        }
    }

    pub(crate) fn forget_spellbook_order(&mut self) {
        if let Some(reveals) = self.reveals.as_mut() {
            reveals.spellbook_top = None;
            reveals.known_spellbook = KnownDeckEnds::default();
        }
    }

    pub(crate) fn deck_top(&self, deck: DeckChoice) -> Option<CardId> {
        match deck {
            DeckChoice::Spellbook => self.spellbook.last().copied(),
            DeckChoice::Atlas => self.atlas.last().copied(),
        }
    }

    pub(crate) fn peek_deck_top(&mut self, deck: DeckChoice) -> Option<CardId> {
        let card = self.deck_top(deck)?;
        let (ends, len) = match deck {
            DeckChoice::Spellbook => (&mut self.reveals.get_or_insert_with(Default::default).known_spellbook, self.spellbook.len()),
            DeckChoice::Atlas => (&mut self.reveals.get_or_insert_with(Default::default).known_atlas, self.atlas.len()),
        };
        ends.top = Some(card);
        if len == 1 {
            ends.bottom = Some(card);
        }
        Some(card)
    }

    pub(crate) fn put_deck_top_on_bottom(&mut self, deck: DeckChoice) {
        let reveals = &mut self.reveals;
        let (pile, known) = match deck {
            DeckChoice::Spellbook => {
                let reveals = reveals.get_or_insert_with(Default::default);
                if self.spellbook.len() > 1 {
                    reveals.spellbook_top = None;
                }
                (self.spellbook.as_mut_slice(), &mut reveals.known_spellbook)
            }
            DeckChoice::Atlas => {
                let reveals = reveals.get_or_insert_with(Default::default);
                if self.atlas.len() > 1 {
                    reveals.atlas_top = None;
                }
                (self.atlas.as_mut_slice(), &mut reveals.known_atlas)
            }
        };
        known.top = match pile.len() {
            1 => known.top,
            2 => known.bottom,
            _ => None,
        };
        pile.rotate_right(1);
        known.bottom = pile.first().copied();
    }

    pub(crate) fn known_deck_ends(&self, deck: DeckChoice) -> Option<KnownDeckEnds> {
        let reveals = self.reveals.as_deref()?;
        let ends = match deck {
            DeckChoice::Spellbook => reveals.known_spellbook,
            DeckChoice::Atlas => reveals.known_atlas,
        };
        (ends != KnownDeckEnds::default()).then_some(ends)
    }

    pub(crate) fn note_private_deck_order(&mut self, deck: DeckChoice, ends: KnownDeckEnds) {
        let reveals = self.reveals.get_or_insert_with(Default::default);
        match deck {
            DeckChoice::Spellbook => {
                reveals.spellbook_top = None;
                reveals.known_spellbook = ends;
            }
            DeckChoice::Atlas => {
                reveals.atlas_top = None;
                reveals.known_atlas = ends;
            }
        }
    }

    pub(crate) fn reveal_spellbook_top(&mut self) -> Option<CardId> {
        let card = self.peek_deck_top(DeckChoice::Spellbook)?;
        self.reveals.get_or_insert_with(Default::default).spellbook_top = Some(card);
        Some(card)
    }

    pub(crate) fn revealed_spellbook_top(&self) -> Option<CardId> {
        self.reveals.as_ref()?.spellbook_top
    }

    pub(crate) fn reveal_atlas_top(&mut self) -> CardId {
        let card = *self.atlas.last().expect("validated atlas");
        self.reveals.get_or_insert_with(Default::default).atlas_top = Some(card);
        card
    }

    pub(crate) fn revealed_hand(&self) -> &[CardId] {
        self.reveals.as_ref().map_or(&[], |reveals| reveals.public.faces.as_slice())
    }

    pub(crate) fn revealed_hand_backs(&self) -> HandBacks {
        self.reveals.as_ref().map_or_else(HandBacks::default, |reveals| reveals.public.backs)
    }

    pub(crate) fn revealed_atlas_top(&self) -> Option<CardId> {
        self.reveals.as_ref()?.atlas_top
    }
}

impl Clone for PlayerState {
    #[inline]
    fn clone(&self) -> Self {
        let mut out = Self {
            avatar_unit_id: self.avatar_unit_id,
            mana_spent: self.mana_spent,
            mana_gained: self.mana_gained,
            kept_hand: self.kept_hand,
            hand: Vec::new(),
            spellbook: SmallVec::new(),
            atlas: SmallVec::new(),
            cemetery: SmallVec::new(),
            plundered_cemetery: Vec::new(),
            died_this_turn: SmallVec::new(),
            banished: Vec::new(),
            collection: Vec::new(),
            reveals: None,
            visible_summons: (0,false),
        };
        out.clone_from(self);
        out
    }

    #[inline]
    fn clone_from(&mut self, source: &Self) {
        self.avatar_unit_id = source.avatar_unit_id;
        self.mana_spent = source.mana_spent;
        self.mana_gained = source.mana_gained;
        self.kept_hand = source.kept_hand;
        self.hand.clone_from(&source.hand);
        self.spellbook.clone_from(&source.spellbook);
        self.atlas.clone_from(&source.atlas);
        self.cemetery.clone_from(&source.cemetery);
        self.plundered_cemetery.clone_from(&source.plundered_cemetery);
        self.died_this_turn.clone_from(&source.died_this_turn);
        self.banished.clone_from(&source.banished);
        self.collection.clone_from(&source.collection);
        self.reveals.clone_from(&source.reveals);
        self.visible_summons = source.visible_summons;
    }
}

#[cfg(feature = "serde")]
fn no_draws(counts: &[u16; 2]) -> bool { *counts == [0; 2] }

#[cfg(feature = "serde")]
fn no_non_fire_casts(casts: &[bool; 2]) -> bool { *casts == [false; 2] }

/// Shared empty sentinel for lazily-allocated cold state on [`GameState`].
pub(crate) trait StaticEmpty: Default + Send + Sync + 'static {
    const EMPTY: &'static Self;
}

#[cfg(feature = "serde")]
pub(crate) trait ReplayEmpty: StaticEmpty {
    fn is_empty(&self) -> bool;
}

/// Lazily heap-allocated cold state. Stays `None` (8 bytes, zero allocations,
/// single null-pointer check on clone) until mutated.
pub(crate) struct Cold<T: StaticEmpty>(Option<Box<T>>);

impl<T: StaticEmpty> Default for Cold<T> {
    #[inline(always)]
    fn default() -> Self {
        Self(None)
    }
}

impl<T: StaticEmpty + Clone> Clone for Cold<T> {
    #[inline]
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }

    #[inline]
    fn clone_from(&mut self, source: &Self) {
        match (&mut self.0, &source.0) {
            (Some(dst), Some(src)) => (**dst).clone_from(src),
            (dst, Some(src)) => *dst = Some(src.clone()),
            (dst, None) => *dst = None,
        }
    }
}

impl<T: StaticEmpty> std::ops::Deref for Cold<T> {
    type Target = T;

    #[inline(always)]
    fn deref(&self) -> &T {
        match &self.0 {
            Some(boxed) => boxed,
            None => T::EMPTY,
        }
    }
}

impl<T: StaticEmpty> std::ops::DerefMut for Cold<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut T {
        self.0.get_or_insert_with(|| Box::new(T::default()))
    }
}

impl<T: StaticEmpty + std::fmt::Debug> std::fmt::Debug for Cold<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

#[cfg(feature = "serde")]
impl<T: StaticEmpty + serde::Serialize> serde::Serialize for Cold<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (**self).serialize(serializer)
    }
}

impl<T: StaticEmpty> Cold<T> {
    #[inline(always)]
    pub(crate) fn is_allocated(&self) -> bool {
        self.0.is_some()
    }

    #[inline(always)]
    pub(crate) fn as_ref(&self) -> Option<&T> {
        self.0.as_deref()
    }

    #[inline(always)]
    pub(crate) fn as_mut(&mut self) -> Option<&mut T> {
        self.0.as_deref_mut()
    }

    #[cfg(feature = "serde")]
    #[inline(always)]
    pub(crate) fn is_empty(&self) -> bool
    where
        T: ReplayEmpty,
    {
        self.0.as_deref().is_none_or(ReplayEmpty::is_empty)
    }
}

macro_rules! impl_static_empty {
    ($($ty:ty),* $(,)?) => {
        $(
            impl StaticEmpty for $ty {
                const EMPTY: &'static Self = &<$ty>::EMPTY;
            }
        )*
    };
}

macro_rules! impl_replay_empty {
    ($($ty:ty),* $(,)?) => {
        $(
            #[cfg(feature = "serde")]
            impl ReplayEmpty for $ty {
                #[inline(always)]
                fn is_empty(&self) -> bool {
                    <$ty>::is_empty(self)
                }
            }
        )*
    };
}

impl_static_empty!(
    crate::catalog::witch::Curses,
    crate::catalog::site_modifiers::SiteModifiers,
    crate::catalog::minion_conditions::Effects,
    crate::catalog::immediate_magic::ImmediateMagic,
    crate::catalog::equipment_rules::Effects,
    crate::catalog::site_triggers::Effects,
    crate::catalog::collection_access::CollectionAccess,
    crate::catalog::minion_entry::Effects,
    crate::catalog::damage_allocation::DamageAllocation,
    crate::catalog::zone_choices::Effects,
    crate::catalog::forced_travel::Effects,
    crate::catalog::minion_turn_choices::Effects,
    crate::catalog::genesis_zones::Effects,
    crate::catalog::minion_triggers::Effects,
    crate::catalog::identity_control::Effects,
    crate::catalog::permanent_actions::Effects,
    crate::catalog::minion_drags::Effects,
    crate::abilities_layer::Effects,
    crate::catalog::borrowed_abilities::Effects,
    crate::catalog::area_effects::Effects,
    crate::catalog::minion_flights::Effects,
    crate::catalog::spell_sequences::Effects,
    crate::catalog::special_actions::SpecialActions,
    crate::casting::costs::CastCosts,
);

impl_replay_empty!(
    crate::catalog::site_modifiers::SiteModifiers,
    crate::catalog::minion_conditions::Effects,
    crate::catalog::immediate_magic::ImmediateMagic,
    crate::catalog::equipment_rules::Effects,
    crate::catalog::site_triggers::Effects,
    crate::catalog::collection_access::CollectionAccess,
    crate::catalog::minion_entry::Effects,
    crate::catalog::damage_allocation::DamageAllocation,
    crate::catalog::zone_choices::Effects,
    crate::catalog::forced_travel::Effects,
    crate::catalog::minion_turn_choices::Effects,
    crate::catalog::genesis_zones::Effects,
    crate::catalog::minion_triggers::Effects,
    crate::catalog::identity_control::Effects,
    crate::catalog::permanent_actions::Effects,
    crate::catalog::minion_drags::Effects,
    crate::abilities_layer::Effects,
    crate::catalog::borrowed_abilities::Effects,
    crate::catalog::area_effects::Effects,
    crate::catalog::minion_flights::Effects,
    crate::catalog::spell_sequences::Effects,
    crate::catalog::special_actions::SpecialActions,
    crate::casting::costs::CastCosts,
);

#[derive(Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct GameState {
    pub format: GameFormat,
    pub seed: u32,
    pub turn: u16,
    pub active_player: PlayerId,
    pub first_player: PlayerId,
    /// Event rules selected before the first mulligan.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "TournamentRules::is_standard"))]
    pub tournament: TournamentRules,
    pub phase: Phase,
    pub winner: Option<PlayerId>,
    pub decked_out: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "no_draws"))]
    pub(crate) drawn_this_turn: [u16; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "no_non_fire_casts"))]
    pub(crate) non_fire_casts: [bool; 2],
    pub(crate) battle: Option<Box<Battle>>,
    pub(crate) settling_deaths: bool,
    /// Kor Crematory was at work when the destruction still settling began.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) cremating: bool,
    /// What the minions destroyed together with a departed card would have triggered with it there.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) last_rites: Vec<crate::resolution::death::LastRites>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "crate::ecs::credit::Credit::is_empty"))]
    pub(crate) kill_credit: crate::ecs::credit::Credit,
    /// The ban expires when the declaring controller next begins a turn.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) prohibited_spells: Vec<(PlayerId, CardId)>,
    pub(crate) death_flow: Option<Box<crate::resolution::death::DeathFlow>>,
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) executing_death_wave: Option<Box<crate::resolution::death::ExecutingWave>>,
    #[cfg_attr(feature = "serde", serde(rename = "death_frame_ids"))]
    pub(crate) frame_ids: crate::ecs::driver::DriverIds,
    pub(crate) random_prompt: Option<crate::random::RandomPrompt>,
    pub(crate) draw_flow: Option<Box<crate::resolution::draw::PendingDraw>>,
    pub(crate) pending_search: Option<Box<crate::ecs::program::SearchDecision>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) program_damage: Option<Box<crate::ecs::program::DamageDecision>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) damage_redirect: Option<Box<crate::damage::redirect::Redirect>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) scripted_damage: Option<Box<crate::damage::scripted::ScriptedDamage>>,
    pub(crate) pact: Option<crate::catalog::pact::PactPrompt>,
    pub(crate) blink: Option<crate::catalog::blink::Blink>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) second_wind: Option<Box<crate::unit_magic::SecondWind>>,
    #[cfg_attr(feature = "serde", serde(flatten))]
    pub(crate) spell_prompts: crate::ecs::access::SpellPrompts,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) cage_genesis: Option<Box<crate::catalog::cage::Capture>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) depth_response: Option<Box<crate::movement::subsurface::DepthResponse>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "smallvec::SmallVec::is_empty"))]
    pub(crate) site_spellcasters: smallvec::SmallVec<[crate::casting::site_spellcaster::SiteSpellcasterGrant; 4]>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) maelstrom: Option<Box<crate::catalog::maelstrom::Maelstrom>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) earthquake: Option<crate::ecs::access::AccessPrompt<crate::catalog::earthquake::Earthquake>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) rack: Option<Box<crate::catalog::rack::Rack>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) swap_facing: Option<crate::ecs::access::AccessPrompt<crate::catalog::swap::SwapFacing>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) entry_copy: Option<crate::ecs::access::AccessPrompt<crate::ecs::identity::EntryCopy>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) aura_expiry: Option<crate::ecs::access::AccessPrompt<crate::aura_expiry::Choice>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) transform_location: Option<crate::ecs::identity::TransformDecision>,
    pub(crate) projectile: Option<crate::combat::projectile::Projectile>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) pursuit: Option<Box<crate::movement::pursuit::Pursuit>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) path_shot: Option<Box<crate::movement::shot::Shot>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) route_declaration: Option<Box<crate::movement::route::Declaration>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) loading: Option<Box<crate::loading::Loading>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) revelations: Vec<crate::revelation::Prompt>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) archive: Option<Box<crate::archive::Archive>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::collections::VecDeque::is_empty"))]
    pub(crate) stitching: std::collections::VecDeque<crate::catalog::stitch::Decision>,
    pub(crate) declared_draw: Option<Box<crate::resolution::declared_draw::DeclaredDraw>>,
    pub(crate) vault_order: Option<Box<crate::catalog::vaults::VaultOrderPrompt>>,
    pub(crate) declared_draw_queue: Vec<crate::resolution::declared_draw::DeclaredDraw>,
    pub(crate) skipped_turns: [u8; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "zero_elements"))]
    pub(crate) pending_control: u8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub turn_controlled: bool,
    pub(crate) pith_spells: Vec<crate::catalog::pith_imp::StolenSpell>,
    pub(crate) end_triggers: Option<Box<crate::turn::end::EndTriggers>>,
    pub(crate) start_triggers: Option<Box<crate::turn::start::StartTriggers>>,
    pub(crate) court_disables: SmallVec<[crate::courts::CourtDisable; 1]>,
    pub(crate) cemetery_prompt: Option<crate::ecs::access::AccessPrompt<crate::cemetery::CemeteryPrompt>>,
    pub(crate) summon_sites: Option<Box<crate::summon::SummonSitesChoice>>,
    pub(crate) collection_prompt: Option<crate::ecs::access::AccessPrompt<CollectionPrompt>>,
    /// Work that waits while something newer resolves.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "crate::storyline::Storyline::is_empty"))]
    pub(crate) storyline: crate::storyline::Storyline,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) site_affinity_choice: Option<crate::sites::play::AffinityChoice>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) site_genesis: Option<Box<crate::ecs::site_genesis::SiteGenesis>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) stealth_genesis: Option<Box<crate::summon::stealth_genesis::Prompt>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) nearby_protection: Vec<crate::ecs::site_genesis::NearbyProtection>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) destination_cast_grants: Vec<crate::casting::destination_grant::Grant>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) river_look: Option<Box<crate::sites::river_genesis::Look>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) trap_reactivation: Option<Box<crate::traps::reactivation::Reactivation>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) archimago: Option<Box<crate::catalog::archimago::Archimago>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) buried_magic: Vec<crate::casting::permanent::buried_magic::Genesis>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) chaoswish: Option<Box<crate::catalog::chaoswish::Chaoswish>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) terraform: Option<Box<crate::catalog::terraform::Terraform>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) overflow_choice: Option<Box<crate::sites::play::OverflowChoice>>,
    pub(crate) next_effect_timestamp: u32,
    pub(crate) realm_flooded_at: Option<u32>,
    pub(crate) flood_choice: Option<crate::sites::flood::FloodChoice>,
    pub magellan_wrap: bool,
    pub persecutor_used: bool,
    pub(crate) witch_curses: Cold<crate::catalog::witch::Curses>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) site_modifiers: Cold<crate::catalog::site_modifiers::SiteModifiers>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) minion_conditions: Cold<crate::catalog::minion_conditions::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) immediate_magic: Cold<crate::catalog::immediate_magic::ImmediateMagic>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) equipment_rules: Cold<crate::catalog::equipment_rules::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) site_triggers: Cold<crate::catalog::site_triggers::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) collection_access: Cold<crate::catalog::collection_access::CollectionAccess>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) minion_entry: Cold<crate::catalog::minion_entry::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) damage_allocation: Cold<crate::catalog::damage_allocation::DamageAllocation>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) zone_choices: Cold<crate::catalog::zone_choices::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) forced_travel: Cold<crate::catalog::forced_travel::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) minion_turn_choices: Cold<crate::catalog::minion_turn_choices::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) genesis_zones: Cold<crate::catalog::genesis_zones::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) minion_triggers: Cold<crate::catalog::minion_triggers::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) identity_control: Cold<crate::catalog::identity_control::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) permanent_actions: Cold<crate::catalog::permanent_actions::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) minion_drags: Cold<crate::catalog::minion_drags::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) abilities_layer: Cold<crate::abilities_layer::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) borrowed_abilities: Cold<crate::catalog::borrowed_abilities::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) area_effects: Cold<crate::catalog::area_effects::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) minion_flights: Cold<crate::catalog::minion_flights::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) spell_sequences: Cold<crate::catalog::spell_sequences::Effects>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) special_actions: Cold<crate::catalog::special_actions::SpecialActions>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Cold::is_empty"))]
    pub(crate) cast_costs: Cold<crate::casting::costs::CastCosts>,
    pub persecutor_brand: Option<u16>,
    pub harbinger_squares: [u32; 2],
    pub(crate) harbinger_used_turn: [Option<u16>; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "empty_turns"))]
    pub(crate) cemetery_copy_used_turn: [Option<u16>; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "empty_turns"))]
    pub(crate) templar_discount_used_turn: [Option<u16>; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "empty_counts"))]
    pub(crate) air_thresholds_cast_this_turn: [u8; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) artifact_used_turn: Vec<(u16, u16)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) mix_buffs: Vec<crate::catalog::artifacts_avatars::MixBuff>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) pending_entry_copy: Option<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) private_spells: Vec<crate::casting::permanent::PrivateSpell>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) flipped_cards: Vec<crate::ecs::observation::FlippedCard>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) warps: Vec<crate::catalog::warp::Effect>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) form_choice: Option<crate::ecs::access::AccessPrompt<crate::ecs::forms::Choice>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) cast_reactions: Option<Box<crate::casting::reactions::CastReactions>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) cast_reaction_parents: Vec<crate::casting::reactions::CastReactions>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) orbs_copied: Vec<(u16, u16)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) entry_order: Option<crate::ecs::access::AccessPrompt<crate::resolution::entry_order::Order>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) summon_site_order: Option<Box<crate::ecs::prompt::PromptFrame<crate::summon::EntryBatch, crate::engine::Action>>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) wall_crossing_order: Option<Box<crate::movement::CrossingOrder>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) active_units: Vec<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) site_attack: Option<Box<crate::combat::site_attack::Resolution>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) warp_choice: Option<crate::ecs::access::AccessPrompt<crate::catalog::warp::Choice>>,
    #[cfg_attr(feature = "serde", serde(flatten))]
    pub realm: Realm,
    pub players: [PlayerState; 2],
}

#[cfg(feature = "serde")]
fn empty_counts(counts: &[u8; 2]) -> bool { *counts == [0; 2] }

#[cfg(feature = "serde")]
fn empty_turns(turns: &[Option<u16>; 2]) -> bool { *turns == [None; 2] }

// Keep direct field access for existing rules. Systems that borrow other
// game resources alongside these rows use the explicit realm field.
impl std::ops::Deref for GameState {
    type Target = Realm;
    fn deref(&self) -> &Realm { &self.realm }
}

impl std::ops::DerefMut for GameState {
    fn deref_mut(&mut self) -> &mut Realm { &mut self.realm }
}

impl Clone for GameState {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            format: self.format,
            seed: self.seed,
            turn: self.turn,
            active_player: self.active_player,
            first_player: self.first_player,
            tournament: self.tournament,
            phase: self.phase,
            winner: self.winner,
            decked_out: self.decked_out,
            drawn_this_turn: self.drawn_this_turn,
            non_fire_casts: self.non_fire_casts,
            battle: self.battle.clone(),
            settling_deaths: self.settling_deaths,
            cremating: self.cremating,
            last_rites: self.last_rites.clone(),
            kill_credit: self.kill_credit.clone(),
            prohibited_spells: self.prohibited_spells.clone(),
            death_flow: self.death_flow.clone(),
            executing_death_wave: self.executing_death_wave.clone(),
            frame_ids: self.frame_ids,
            random_prompt: self.random_prompt.clone(),
            draw_flow: self.draw_flow.clone(),
            pending_search: self.pending_search.clone(),
            program_damage: self.program_damage.clone(),
            damage_redirect: self.damage_redirect.clone(),
            scripted_damage: self.scripted_damage.clone(),
            pact: self.pact.clone(),
            blink: self.blink.clone(),
            second_wind: self.second_wind.clone(),
            spell_prompts: self.spell_prompts.clone(),
            cage_genesis: self.cage_genesis.clone(),
            depth_response: self.depth_response.clone(),
            site_spellcasters: self.site_spellcasters.clone(),
            maelstrom: self.maelstrom.clone(),
            earthquake: self.earthquake.clone(),
            rack: self.rack.clone(),
            swap_facing: self.swap_facing.clone(),
            entry_copy: self.entry_copy.clone(),
            aura_expiry: self.aura_expiry.clone(),
            transform_location: self.transform_location.clone(),
            projectile: self.projectile.clone(),
            pursuit: self.pursuit.clone(),
            path_shot: self.path_shot.clone(),
            route_declaration: self.route_declaration.clone(),
            loading: self.loading.clone(),
            revelations: self.revelations.clone(),
            archive: self.archive.clone(),
            stitching: self.stitching.clone(),
            declared_draw: self.declared_draw.clone(),
            vault_order: self.vault_order.clone(),
            declared_draw_queue: self.declared_draw_queue.clone(),
            skipped_turns: self.skipped_turns,
            pending_control: self.pending_control,
            turn_controlled: self.turn_controlled,
            pith_spells: self.pith_spells.clone(),
            end_triggers: self.end_triggers.clone(),
            start_triggers: self.start_triggers.clone(),
            court_disables: self.court_disables.clone(),
            cemetery_prompt: self.cemetery_prompt.clone(),
            summon_sites: self.summon_sites.clone(),
            collection_prompt: self.collection_prompt.clone(),
            storyline: self.storyline.clone(),
            site_affinity_choice: self.site_affinity_choice,
            site_genesis: self.site_genesis.clone(),
            stealth_genesis: self.stealth_genesis.clone(),
            nearby_protection: self.nearby_protection.clone(),
            destination_cast_grants: self.destination_cast_grants.clone(),
            river_look: self.river_look.clone(),
            trap_reactivation: self.trap_reactivation.clone(),
            archimago: self.archimago.clone(),
            buried_magic: self.buried_magic.clone(),
            chaoswish: self.chaoswish.clone(),
            terraform: self.terraform.clone(),
            overflow_choice: self.overflow_choice.clone(),
            next_effect_timestamp: self.next_effect_timestamp,
            realm_flooded_at: self.realm_flooded_at,
            flood_choice: self.flood_choice.clone(),
            magellan_wrap: self.magellan_wrap,
            persecutor_used: self.persecutor_used,
            witch_curses: self.witch_curses.clone(),
            site_modifiers: self.site_modifiers.clone(),
            minion_conditions: self.minion_conditions.clone(),
            immediate_magic: self.immediate_magic.clone(),
            equipment_rules: self.equipment_rules.clone(),
            site_triggers: self.site_triggers.clone(),
            collection_access: self.collection_access.clone(),
            minion_entry: self.minion_entry.clone(),
            damage_allocation: self.damage_allocation.clone(),
            zone_choices: self.zone_choices.clone(),
            forced_travel: self.forced_travel.clone(),
            minion_turn_choices: self.minion_turn_choices.clone(),
            genesis_zones: self.genesis_zones.clone(),
            minion_triggers: self.minion_triggers.clone(),
            identity_control: self.identity_control.clone(),
            permanent_actions: self.permanent_actions.clone(),
            minion_drags: self.minion_drags.clone(),
            abilities_layer: self.abilities_layer.clone(),
            borrowed_abilities: self.borrowed_abilities.clone(),
            area_effects: self.area_effects.clone(),
            minion_flights: self.minion_flights.clone(),
            spell_sequences: self.spell_sequences.clone(),
            special_actions: self.special_actions.clone(),
            cast_costs: self.cast_costs.clone(),
            persecutor_brand: self.persecutor_brand,
            harbinger_squares: self.harbinger_squares,
            harbinger_used_turn: self.harbinger_used_turn,
            cemetery_copy_used_turn: self.cemetery_copy_used_turn,
            templar_discount_used_turn: self.templar_discount_used_turn,
            air_thresholds_cast_this_turn: self.air_thresholds_cast_this_turn,
            artifact_used_turn: self.artifact_used_turn.clone(),
            mix_buffs: self.mix_buffs.clone(),
            pending_entry_copy: self.pending_entry_copy,
            private_spells: self.private_spells.clone(),
            flipped_cards: self.flipped_cards.clone(),
            warps: self.warps.clone(),
            form_choice: self.form_choice.clone(),
            cast_reactions: self.cast_reactions.clone(),
            orbs_copied: self.orbs_copied.clone(),
            cast_reaction_parents: self.cast_reaction_parents.clone(),
            entry_order: self.entry_order.clone(),
            summon_site_order: self.summon_site_order.clone(),
            wall_crossing_order: self.wall_crossing_order.clone(),
            active_units:self.active_units.clone(),
            site_attack: self.site_attack.clone(),
            warp_choice: self.warp_choice.clone(),
            realm: self.realm.clone(),
            players: [self.players[0].clone(), self.players[1].clone()],
        }
    }

    #[inline]
    fn clone_from(&mut self, source: &Self) {
        #[cfg(feature = "copy-profile")]
        let start = std::time::Instant::now();
        self.format = source.format;
        self.seed = source.seed;
        self.turn = source.turn;
        self.active_player = source.active_player;
        self.first_player = source.first_player;
        self.tournament = source.tournament;
        self.phase = source.phase;
        self.winner = source.winner;
        self.decked_out = source.decked_out;
        self.drawn_this_turn = source.drawn_this_turn;
        self.non_fire_casts = source.non_fire_casts;
        self.battle.clone_from(&source.battle);
        self.settling_deaths = source.settling_deaths;
        self.cremating = source.cremating;
        self.last_rites.clone_from(&source.last_rites);
        self.kill_credit.clone_from(&source.kill_credit);
        self.prohibited_spells.clone_from(&source.prohibited_spells);
        self.death_flow.clone_from(&source.death_flow);
        self.executing_death_wave.clone_from(&source.executing_death_wave);
        self.frame_ids = source.frame_ids;
        self.random_prompt.clone_from(&source.random_prompt);
        self.draw_flow.clone_from(&source.draw_flow);
        self.pending_search.clone_from(&source.pending_search);
        self.program_damage.clone_from(&source.program_damage);
        self.damage_redirect.clone_from(&source.damage_redirect);
        self.scripted_damage.clone_from(&source.scripted_damage);
        self.pact.clone_from(&source.pact);
        self.blink.clone_from(&source.blink);
        self.second_wind.clone_from(&source.second_wind);
        self.spell_prompts.clone_from(&source.spell_prompts);
        self.cage_genesis.clone_from(&source.cage_genesis);
        self.depth_response.clone_from(&source.depth_response);
        self.site_spellcasters.clone_from(&source.site_spellcasters);
        self.maelstrom.clone_from(&source.maelstrom);
        self.earthquake.clone_from(&source.earthquake);
        self.rack.clone_from(&source.rack);
        self.swap_facing.clone_from(&source.swap_facing);
        self.entry_copy.clone_from(&source.entry_copy);
        self.aura_expiry.clone_from(&source.aura_expiry);
        self.transform_location.clone_from(&source.transform_location);
        self.projectile.clone_from(&source.projectile);
        self.pursuit.clone_from(&source.pursuit);
        self.path_shot.clone_from(&source.path_shot);
        self.route_declaration.clone_from(&source.route_declaration);
        self.loading.clone_from(&source.loading);
        self.revelations.clone_from(&source.revelations);
        self.archive.clone_from(&source.archive);
        self.stitching.clone_from(&source.stitching);
        self.declared_draw.clone_from(&source.declared_draw);
        self.vault_order.clone_from(&source.vault_order);
        self.declared_draw_queue.clone_from(&source.declared_draw_queue);
        self.skipped_turns = source.skipped_turns;
        self.pending_control = source.pending_control;
        self.turn_controlled = source.turn_controlled;
        #[cfg(feature = "copy-profile")]
        let turn_start = std::time::Instant::now();
        self.pith_spells.clone_from(&source.pith_spells);
        self.end_triggers.clone_from(&source.end_triggers);
        self.start_triggers.clone_from(&source.start_triggers);
        self.court_disables.clone_from(&source.court_disables);
        self.cemetery_prompt.clone_from(&source.cemetery_prompt);
        self.summon_sites.clone_from(&source.summon_sites);
        self.collection_prompt.clone_from(&source.collection_prompt);
        self.storyline.clone_from(&source.storyline);
        self.site_affinity_choice = source.site_affinity_choice;
        self.site_genesis.clone_from(&source.site_genesis);
        self.stealth_genesis.clone_from(&source.stealth_genesis);
        self.nearby_protection.clone_from(&source.nearby_protection);
        self.destination_cast_grants.clone_from(&source.destination_cast_grants);
        self.river_look.clone_from(&source.river_look);
        self.trap_reactivation.clone_from(&source.trap_reactivation);
        self.archimago.clone_from(&source.archimago);
        self.buried_magic.clone_from(&source.buried_magic);
        self.chaoswish.clone_from(&source.chaoswish);
        self.terraform.clone_from(&source.terraform);
        self.overflow_choice.clone_from(&source.overflow_choice);
        self.next_effect_timestamp = source.next_effect_timestamp;
        self.realm_flooded_at = source.realm_flooded_at;
        self.flood_choice.clone_from(&source.flood_choice);
        self.magellan_wrap = source.magellan_wrap;
        self.persecutor_used = source.persecutor_used;
        #[cfg(feature = "copy-profile")]
        let catalog_start = std::time::Instant::now();
        self.witch_curses.clone_from(&source.witch_curses);
        self.site_modifiers.clone_from(&source.site_modifiers);
        self.minion_conditions.clone_from(&source.minion_conditions);
        self.immediate_magic.clone_from(&source.immediate_magic);
        self.equipment_rules.clone_from(&source.equipment_rules);
        self.site_triggers.clone_from(&source.site_triggers);
        self.collection_access.clone_from(&source.collection_access);
        #[cfg(feature = "copy-profile")]
        let copy_choices = std::time::Instant::now();
        self.minion_entry.clone_from(&source.minion_entry);
        self.damage_allocation.clone_from(&source.damage_allocation);
        self.zone_choices.clone_from(&source.zone_choices);
        self.forced_travel.clone_from(&source.forced_travel);
        self.minion_turn_choices.clone_from(&source.minion_turn_choices);
        self.genesis_zones.clone_from(&source.genesis_zones);
        self.minion_triggers.clone_from(&source.minion_triggers);
        self.identity_control.clone_from(&source.identity_control);
        self.permanent_actions.clone_from(&source.permanent_actions);
        self.minion_drags.clone_from(&source.minion_drags);
        #[cfg(feature = "copy-profile")]
        let copy_abilities = std::time::Instant::now();
        self.abilities_layer.clone_from(&source.abilities_layer);
        self.borrowed_abilities.clone_from(&source.borrowed_abilities);
        self.area_effects.clone_from(&source.area_effects);
        self.minion_flights.clone_from(&source.minion_flights);
        self.spell_sequences.clone_from(&source.spell_sequences);
        self.special_actions.clone_from(&source.special_actions);
        self.cast_costs.clone_from(&source.cast_costs);
        #[cfg(feature = "copy-profile")]
        let copy_usage = std::time::Instant::now();
        self.persecutor_brand = source.persecutor_brand;
        self.harbinger_squares = source.harbinger_squares;
        self.harbinger_used_turn = source.harbinger_used_turn;
        self.cemetery_copy_used_turn.clone_from(&source.cemetery_copy_used_turn);
        self.templar_discount_used_turn.clone_from(&source.templar_discount_used_turn);
        self.air_thresholds_cast_this_turn = source.air_thresholds_cast_this_turn;
        self.artifact_used_turn.clone_from(&source.artifact_used_turn);
        self.mix_buffs.clone_from(&source.mix_buffs);
        self.pending_entry_copy = source.pending_entry_copy;
        #[cfg(feature = "copy-profile")]
        let copy_pending = std::time::Instant::now();
        self.private_spells.clone_from(&source.private_spells);
        self.flipped_cards.clone_from(&source.flipped_cards);
        self.warps.clone_from(&source.warps);
        self.form_choice.clone_from(&source.form_choice);
        self.cast_reactions.clone_from(&source.cast_reactions);
        self.orbs_copied.clone_from(&source.orbs_copied);
        self.cast_reaction_parents.clone_from(&source.cast_reaction_parents);
        self.entry_order.clone_from(&source.entry_order);
        self.summon_site_order.clone_from(&source.summon_site_order);
        self.wall_crossing_order.clone_from(&source.wall_crossing_order);
        self.active_units.clone_from(&source.active_units);
        self.site_attack.clone_from(&source.site_attack);
        self.warp_choice.clone_from(&source.warp_choice);
        #[cfg(feature = "copy-profile")]
        let board = std::time::Instant::now();
        self.realm.clone_from(&source.realm);
        #[cfg(feature = "copy-profile")]
        let players = std::time::Instant::now();
        self.players[0].clone_from(&source.players[0]);
        self.players[1].clone_from(&source.players[1]);
        #[cfg(feature = "copy-profile")]
        let finished = std::time::Instant::now();
        #[cfg(feature = "copy-profile")]
        COPY_DETAIL.with_borrow_mut(|p| {
            p.resolution_ns += (turn_start - start).as_nanos() as u64;
            p.turn_ns += (catalog_start - turn_start).as_nanos() as u64;
            p.catalog_ns += (board - catalog_start).as_nanos() as u64;
            p.modifiers_ns += (copy_choices - catalog_start).as_nanos() as u64;
            p.choices_ns += (copy_abilities - copy_choices).as_nanos() as u64;
            p.abilities_ns += (copy_usage - copy_abilities).as_nanos() as u64;
            p.usage_ns += (copy_pending - copy_usage).as_nanos() as u64;
            p.pending_ns += (board - copy_pending).as_nanos() as u64;
            p.realm_rows += (source.units.len() + source.artifacts.len() + source.auras.len()) as u64;
        });
        #[cfg(feature = "copy-profile")]
        COPY_PROFILE.with(|cell| {
            let [n, flows, realm, hands] = cell.get();
            cell.set([
                n + 1,
                flows + (board - start).as_nanos() as u64,
                realm + (players - board).as_nanos() as u64,
                hands + (finished - players).as_nanos() as u64,
            ]);
        });
    }
}

impl GameState {
    pub fn pith_imp_spells(&self, imp: u16, viewer: PlayerId) -> impl Iterator<Item = CardId> + '_ {
        let visible = self.unit_index(imp).is_some_and(|index| self.units[index].controller == viewer);
        self.pith_spells.iter().filter(move |spell| visible && spell.imp == imp).map(|spell| spell.card)
    }

    pub fn pith_spell_at(&self, index: usize, viewer: PlayerId) -> Option<CardId> {
        let spell = self.pith_spells.get(index)?;
        self.pith_imp_spells(spell.imp, viewer).find(|&card| card == spell.card)
    }

    pub fn pending_random_source(&self) -> Option<CardId> {
        crate::random::pending(self).map(|prompt| prompt.source())
    }

    /// Inspect the declaring source even while a child effect is resolving.
    /// For a live reply, use [`Self::pending_choice_source`] to check its seat and domain.
    pub fn pending_declared_draw_source(&self) -> Option<CardId> {
        self.declared_draw.as_ref().map(|draw| draw.source)
    }

    pub fn pending_spell_damage_source(&self) -> Option<CardId> {
        self.scripted_damage.as_ref().and_then(|strike| strike.card())
            .or_else(|| self.damage_redirect.as_ref().and_then(|redirect| redirect.card()))
            .or_else(|| self.program_damage.as_ref().map(|damage| damage.card()))
            .or_else(|| self.pending_projectile_source())
    }

    pub fn pending_genesis_stealth_source(&self) -> Option<CardId> {
        self.stealth_genesis.as_ref().map(|prompt| prompt.source())
    }

    pub fn pending_projectile_source(&self) -> Option<CardId> {
        self.projectile.as_ref().map(|spell| spell.source()).or_else(|| {
            self.death_flow.as_ref()?.projectile().map(|spell| spell.source())
        })
    }

    /// Who submits the decision. In two-player games the previous player
    /// makes both their own replies and those of the controlled seat.
    /// For a checked [crate::ecs::world::Player], use [Self::pending_decisions].
    pub fn action_player(&self) -> PlayerId {
        if self.turn_controlled { 1 - self.active_player } else { self.action_seat() }
    }

    /// Seat whose resources, ownership and existing response frame apply.
    pub fn action_seat(&self) -> PlayerId {
        self.response_seat().unwrap_or(self.active_player)
    }

    // The innermost chooser takes precedence over suspended parent flows.
    fn response_seat(&self) -> Option<PlayerId> {
        if let Some((_, seat)) = self.interrupt() { return Some(seat); }
        if let Some(choice) = self.effect_choice() {
            use crate::ecs::interrupt::EffectChoice::*;
            return Some(match choice {
                Draw(flow) => flow.player(self),
                Search(prompt) => prompt.chooser(),
                Script(strike) => strike.player(),
                Redirect(redirect) => redirect.player(),
                Damage(damage) => damage.player(),
                Random(prompt) => prompt.chooser(),
            });
        }
        if let Some((_, player)) = self.realm_choice() {
            return Some(player);
        }
        if let Some(decision) = self.catalog_decision() {
            return Some(decision.player);
        }
        if let Some(decision) = self.entry_decision() { return Some(decision.player); }
        if let Some(order) = &self.vault_order { return Some(order.controller()); }
        if let Some(draw) = &self.declared_draw { return Some(draw.chooser()); }
        if let Some(pact) = &self.pact { return Some(pact.player()); }
        if let Some(flow) = &self.death_flow && let Some(player) = flow.player() { return Some(player); }
        if let Some(decision) = self.board_decision() { return Some(decision.player); }
        if let Some(choice) = self.resolution_decision() { return Some(choice.player); }
        if let Some((_, seat)) = self.reaction() { return Some(seat); }
        if let Some(player) = self.end_triggers.as_ref().and_then(|t| t.player(self.active_player)) {
            return Some(player);
        }
        if let Some(triggers) = &self.start_triggers {
            return Some(triggers.player(self.active_player));
        }
        None
    }

    // Some continuations temporarily have no chooser. They still block main
    // actions, but must never mask a nested decision owned by the other seat.
    fn suspended_response(&self) -> bool {
        self.suspended_flow() || self.storyline.has_more_to_do()
    }

    fn suspended_flow(&self) -> bool {
        self.projectile.is_some()
            || self.blink.is_some()
            || self.site_genesis.is_some()
            || self.trap_reactivation.is_some()
            || self.terraform.is_some()
            || self.chaoswish.is_some()
            || self.cast_reactions.is_some()
            || self.death_flow.is_some()
            || self.end_triggers.is_some()
    }

    /// Whether anything but the storyline holds up the game.
    pub(crate) fn awaits_response(&self) -> bool {
        self.response_seat().is_some() || self.suspended_flow()
    }

    pub fn has_pending_response(&self) -> bool {
        self.response_seat().is_some() || self.suspended_response()
    }

    /// Resolve priority once for callers that need both presence and control.
    pub fn response_player(&self) -> Option<PlayerId> {
        let seat = self.response_seat().or_else(|| self.suspended_response().then_some(self.active_player))?;
        Some(if self.turn_controlled { 1 - self.active_player } else { seat })
    }

    pub fn is_combat_pending(&self) -> bool {
        self.battle.is_some()
    }

    pub fn pending_attack(&self) -> Option<(u16, crate::combat::AttackTarget, Loc)> {
        self.battle_in_progress().and_then(Battle::attack)
    }

    pub fn pending_intercept(&self) -> Option<u16> {
        self.battle_in_progress().and_then(Battle::intercept_mover)
    }

    /// A spell cast during an attack holds the battle while its triggers resolve.
    fn battle_in_progress(&self) -> Option<&Battle> {
        self.battle.as_deref().or_else(|| crate::casting::reactions::held_battle(self))
    }

    pub(crate) fn intrinsically_evil(&self, unit: &Unit) -> bool {
        !unit.is_avatar
            && (unit.twin_of.is_some() || crate::ecs::layers::minion_types_are_evil(self.effective_minion_types(unit)))
            && !self.saint_redeems_minions()
    }

    // An opponent treating a minion as Evil does not change its own types.
    pub(crate) fn can_bear_ward(&self, unit: &Unit) -> bool {
        !unit.is_disabled() && !self.intrinsically_evil(unit)
    }

    pub(crate) fn can_gain_ward(&self, unit: &Unit) -> bool {
        !unit.ward && self.can_bear_ward(unit)
            && (!self.unit_cannot_be_modified(unit) || unit.card.accepts_wards_only())
    }

    pub(crate) fn grant_ward_at(&mut self, index: usize) -> bool {
        if !self.can_gain_ward(&self.units[index]) {
            return false;
        }
        self.units[index].ward = true;
        true
    }

    pub fn treats_as_evil(&self, unit: &Unit, player: PlayerId) -> bool {
        self.intrinsically_evil(unit)
            || (self.active_player == player && self.persecutor_brand == Some(unit.id)
                && !self.saint_redeems_minions())
    }

    pub(crate) fn relocate_unit(&mut self, index: usize, sq: u8, region: Region, own_step: bool) {
        let to = crate::ecs::world::Location::try_from(Loc { sq, region })
            .expect("checked relocation destination");
        self.relocate_unit_at(index, to, own_step);
    }

    // Internal rules have already selected the moving row and checked its placement.
    pub(crate) fn relocate_unit_at(&mut self, index: usize, to: crate::ecs::world::Location, own_step: bool) {
        use crate::ecs::relocate::{Relocation, plan_unit_relocation};
        let kind = if own_step { Relocation::OwnStep } else { Relocation::Forced };
        plan_unit_relocation(self, index, to, kind)
            .expect("relocation must preserve world invariants")
            .commit();
    }

    pub fn remove_unit(&mut self, index: usize) -> Unit {
        crate::ecs::lifecycle::remove_unit_at(self, index)
            .expect("unit removal must preserve world invariants")
    }

    /// Deterministic Mulberry32 draw, recorded once when replay capture is active.
    #[inline(always)]
    pub fn next_rand(&mut self) -> u32 {
        #[cfg(feature = "serde")]
        let before = self.seed;
        self.seed = self.seed.wrapping_add(0x6d2b_79f5);
        let mut t = (self.seed ^ (self.seed >> 15)).wrapping_mul(1 | self.seed);
        t = (t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t))) ^ t;
        let sample = t ^ (t >> 14);
        #[cfg(feature = "serde")]
        let sample = crate::ecs::snapshot::random(before, self.seed, sample);
        sample
    }

    /// Fisher-Yates with a final reseed, including for empty and singleton piles.
    pub fn shuffle<T>(&mut self, slice: &mut [T]) {
        let mut draw = || f64::from(self.next_rand()) / 4294967296.0;
        for i in (1..slice.len()).rev() {
            let j = (draw() * (i + 1) as f64) as usize;
            slice.swap(i, j);
        }
        // The next pile starts from the scaled sample, not the generator cursor.
        self.seed = (draw() * f64::from(u32::MAX)) as u32;
    }

    /// Computes terrain, traversal and summoning restrictions for the current realm.
    #[inline]
    pub fn terrain_masks(&self) -> TerrainMasks {
        TerrainMasks { all_minions_burrow: crate::casting::minion::all_minions_burrow(self), ..self.terrain_without_burrowing() }
    }

    /// The terrain, leaving `all_minions_burrow` false. Kingdom of Agartha's threshold can depend on The Empyrean, which
    /// asks for unit types and so for protection. Finding where a unit is can't ask for that threshold again.
    pub(crate) fn terrain_without_burrowing(&self) -> TerrainMasks {
        let suppressed = self.sites_without_affinity();
        let mut land = 0u32;
        let mut water = 0u32;
        let mut void_overlap = 0u32;
        let mut three_power_entry_bans = 0u32;
        let mut summon_bans = 0u32;
        let mut ground_borders = BorderMask::default();
        let mut air_borders = BorderMask::default();
        let mut silence = None;
        let wrap = self.edges_connected();
        let auras = crate::sites::rules::water_auras(self);
        for (sq, slot) in self.sites.iter().enumerate() {
            if let Some(s) = slot {
                let b = 1u32 << sq;
                if crate::ecs::geometry::is_void_site(self, s.sq) {
                    void_overlap |= b;
                }
                if s.blocks_three_power_entry()
                    && *silence.get_or_insert_with(|| self.site_silence_mask()) & b == 0
                {
                    three_power_entry_bans |= b;
                }
                if !s.is_rubble && let Some(crate::generated_rule_permissions::TerrainPolicy::BlockSummons { here, front }) = s.card.terrain_policy()
                    && *silence.get_or_insert_with(|| self.site_silence_mask()) & b == 0
                    && !self.acid_rain_at(s.sq)
                {
                    if here { summon_bans |= b; }
                    if front && let Some(front) = crate::sites::rules::top_border(s).adjacent(s.sq, wrap)
                        && self.sites[front as usize].is_some()
                    {
                        summon_bans |= bit(front);
                    }
                }
                if !s.is_rubble && let Some(crate::generated_rule_permissions::TerrainPolicy::BlockGroundBorder { top }) = s.card.terrain_policy()
                    && *silence.get_or_insert_with(|| self.site_silence_mask()) & b == 0
                    && !self.acid_rain_at(s.sq)
                {
                    let border = crate::sites::rules::top_border(s);
                    ground_borders.block(s.sq, if top { border } else { if s.controller == 0 { crate::grid::CardinalDirection::South } else { crate::grid::CardinalDirection::North } });
                }
                // Terrain depends on current water affinity, including conditional
                // income, rather than a separate reading of the printed frame.
                if suppressed & b == 0 && self.site_affinity(s, &auras, &mut silence).water != 0
                {
                    water |= b;
                } else {
                    land |= b;
                }
            }
        }
        for aura in &self.auras {
            if let Some(border) = aura.border
                && border.squares(wrap) == Some(aura.sq_mask)
                && !crate::ecs::forms::aura_abilities_suppressed(self, aura)
            {
                let barriers = match aura.card.wall_rule() {
                    Some(WallRule::BlockGround) => &mut ground_borders,
                    Some(WallRule::BlockAir) => &mut air_borders,
                    _ => continue,
                };
                barriers.block(border.square, border.direction);
            }
        }
        let sited = land | water;
        TerrainMasks {
            land,
            water,
            void: ALL_SQUARES_MASK & !sited,
            void_overlap,
            three_power_entry_bans,
            summon_bans,
            ground_borders,
            air_borders,
            all_minions_burrow: false,
            wrap,
        }
    }

    pub(crate) fn meets_entry_limit(&self, unit: &Unit) -> bool {
        self.unit_power(unit) >= crate::generated_rule_permissions::ENTRY_POWER
            && !self.unit_ignores_site_abilities(unit)
    }

    pub(crate) fn has_three_power(&self, unit: &Unit) -> bool {
        self.unit_power(unit) >= 3
    }

    pub fn reachable_by(&self, unit: &Unit, terrain: TerrainMasks, steps: u8) -> [u32; 4] {
        let mut masks = self.movement_masks(unit, terrain, steps);
        crate::movement::following::limit(self, unit, terrain, &mut masks);
        masks
    }

    pub(crate) fn movement_masks(&self, unit: &Unit, terrain: TerrainMasks, steps: u8) -> [u32; 4] {
        self.movement_with_links(unit, terrain, steps, &mut Default::default())
    }

    pub(crate) fn movement_with_links(
        &self, unit: &Unit, terrain: TerrainMasks, steps: u8,
        links: &mut crate::catalog::zone_choices::LinkReach,
    ) -> [u32; 4] {
        self.movement_from(unit, terrain, steps, links, false)
    }

    /// Keep the unit's full power and abilities when testing one pseudopod.
    pub(crate) fn step_from_portion(&self, unit: &Unit, terrain: TerrainMasks) -> [u32; 4] {
        let mut masks = self.movement_from(unit, terrain, 1, &mut Default::default(), true);
        crate::movement::following::limit(self, unit, terrain, &mut masks);
        masks
    }

    fn movement_from(
        &self, unit: &Unit, terrain: TerrainMasks, steps: u8,
        links: &mut crate::catalog::zone_choices::LinkReach, anchor_only: bool,
    ) -> [u32; 4] {
        // A pseudopod can start at any portion. Test each origin against
        // its own borders and ground restrictions before combining them.
        if !anchor_only && crate::ecs::geometry::expands(unit) {
            let mut reachable = [0; 4];
            for at in crate::ecs::geometry::locations(self, unit) {
                let mut part = *unit;
                crate::ecs::geometry::anchor_on(&mut part, at);
                let choices = self.movement_from(&part, terrain, steps, links, true);
                for (mask, extra) in reachable.iter_mut().zip(choices) { *mask |= extra; }
            }
            return reachable;
        }
        let wrap = crate::catalog::minion_conditions::movement_terrain_wrap(self, unit) && !self.edge_crossings_forbidden();
        let power_restricted = terrain.three_power_entry_bans != 0 && self.meets_entry_limit(unit);
        let keywords = self.unit_keywords(unit);
        let low_power = !terrain.air_borders.is_empty()
            && !unit.is_avatar
            && !keywords.has(Keywords::AIRBORNE)
            && !self.has_three_power(unit);
        let rules = crate::grid::StepRules {
            low_power,
            linked: None,
            vertical_wrap: crate::catalog::minion_restrictions::unit_wraps_vertical(self, unit)
                && !self.edge_crossings_forbidden(),
            blocked_water_transitions: if unit.region == Region::Underwater
                || keywords.has(Keywords::SUBMERGE)
            {
                crate::catalog::site_modifiers::blocked_water_transitions(self, unit)
            } else {
                0
            },
        };
        let passable = terrain.passable(wrap, power_restricted.then(|| crate::ecs::geometry::occupied_squares(unit)));
        let mut masks = if unit.footprint.is_some() && !anchor_only {
            crate::ecs::geometry::footprint_reachability(
                unit, terrain, wrap, keywords, rules, steps, power_restricted,
            )
        } else {
            reachable_masks_with_rules(
                passable,
                Loc { sq: unit.sq, region: unit.region },
                keywords,
                unit.is_avatar,
                steps,
                rules,
            )
        };
        crate::catalog::minion_conditions::apply_movement_rules(self, unit, terrain, keywords, &mut masks);
        crate::catalog::minion_combat::apply_movement_rules(self, unit, &mut masks);
        crate::catalog::minion_restrictions::apply_movement_rules(self, unit, &mut masks);
        crate::ecs::geometry::filter_entries(self, unit, keywords, terrain, steps, &mut masks);
        crate::catalog::zone_choices::apply_movement_rules(self, unit, terrain, passable, keywords, &mut masks, steps, links);
        crate::catalog::minion_drags::apply_movement_rules(self, unit, terrain, &mut masks);
        // Last, because the rules above can add linked squares.
        if crate::ecs::geometry::held_by_own_wall(self, unit, false) {
            for mask in &mut masks { *mask &= bit(unit.sq); }
        }
        if let Some(sphere) = crate::catalog::sites_auras::sphere_of_animosity_mask(self, unit) {
            for mask in &mut masks {
                *mask &= sphere;
            }
        }
        masks
    }

    #[inline]
    pub fn air_thresholds_cast(&self, player: PlayerId) -> u8 {
        self.air_thresholds_cast_this_turn[usize::from(player)]
    }

    pub fn site_has_air(&self, sq: u8) -> bool {
        let Some(site) = self.sites.get(usize::from(sq)).and_then(|s| *s) else {
            return false;
        };
        if site.is_rubble || self.sites_without_affinity() & bit(sq) != 0 {
            return false;
        }
        let auras = crate::sites::rules::water_auras(self);
        let mut silence = None;
        self.site_affinity(&site, &auras, &mut silence).air > 0
    }

    #[inline]
    pub fn site_owner_mask(&self, player: PlayerId) -> u32 {
        let mut mask = 0u32;
        for (sq, slot) in self.sites.iter().enumerate() {
            if let Some(s) = slot
                && !s.is_rubble
                && s.controller == player
            {
                mask |= 1u32 << sq;
            }
        }
        mask
    }

    pub(crate) fn effect_timestamp(&mut self) -> u32 {
        let stamp = self.next_effect_timestamp;
        self.next_effect_timestamp += 1;
        stamp
    }

    pub fn flood_site(&mut self, sq: u8, actor: PlayerId) {
        if (sq as usize) < self.sites.len() {
            crate::effects::flood_sites::<false>(self, bit(sq), actor, crate::effects::Duration::Permanent, &mut Vec::new());
        }
    }

    pub fn site_is_silenced(&self, sq: u8) -> bool {
        self.site_silence_mask() & bit(sq) != 0
    }

    pub(crate) fn site_silence_mask(&self) -> u32 {
        crate::sites::rules::silenced_sites(self)
            | crate::catalog::site_modifiers::leadworks_silence_mask(self)
            | crate::catalog::minion_conditions::silencing_snow_mask(self)
            | crate::catalog::minion_entry::sinterfee_mask(self)
    }

    pub(crate) fn connects_edges(&self, artifact: &Artifact) -> bool {
        matches!(artifact.card.edge_rule(), Some(crate::generated_rule_permissions::EdgeRule::ConnectOpposite))
            && !self.artifact_silenced_by_acid_rain(artifact)
    }

    pub fn edges_connected(&self) -> bool {
        let connected = self.magellan_wrap || self.artifact_sources().any(|artifact| self.connects_edges(&artifact));
        connected && !self.edge_crossings_forbidden()
    }

    /// A crossing can be forbidden even when it only connects edges for one unit or shot.
    pub(crate) fn edge_crossings_forbidden(&self) -> bool {
        use crate::generated_rule_permissions::EdgeRule;
        self.units.iter().any(|unit| {
            matches!(unit.card.edge_rule(), Some(EdgeRule::Forbid { crossing: true, .. }))
                && !unit.silenced
                && !unit.is_disabled()
        })
    }

    pub fn effective_cemetery_owner(&self, player: PlayerId) -> PlayerId {
        if crate::catalog::site_triggers::cemeteries_swapped(self) {
            1 - player
        } else {
            player
        }
    }

    pub fn acid_rain_at(&self, sq: u8) -> bool {
        self.area_silence_mask(false) & bit(sq) != 0
    }

    pub(crate) fn area_silence_mask(&self, artifact: bool) -> u32 {
        use crate::generated_rule_permissions::AreaSilence;
        let mut mask = 0;
        for aura in &self.auras {
            let Some(AreaSilence::Affected { sites, artifacts }) = aura.card.area_silence() else {
                continue;
            };
            let affects = if artifact { artifacts } else { sites };
            if !affects {
                continue;
            }
            let ordered = aura.animation.and_then(|_| self.unit_index(aura.id))
                .and_then(|index| self.units[index].ordered_rain);
            if ordered.unwrap_or_else(|| !crate::ecs::forms::aura_abilities_suppressed(self, aura)) {
                mask |= aura.sq_mask;
            }
        }
        mask
    }

    pub(crate) fn artifact_is_token(&self, artifact: &Artifact) -> bool {
        self.artifact_physical_card(artifact).def().is_token || self.artifact_copies.contains(&artifact.id)
    }

    pub(crate) fn unit_is_token(&self, unit: &Unit) -> bool {
        unit.physical_card().def().is_token || self.unit_is_copied_token(unit.id)
    }

    pub(crate) fn unit_is_copied_token(&self, id: u16) -> bool {
        self.pending_entry_copy == Some(id) || self.copied_tokens.contains(&id)
    }

    pub(crate) fn aura_is_token(&self, aura: &Aura) -> bool {
        aura.copied_from.unwrap_or(aura.card).def().is_token || self.copied_tokens.contains(&aura.id)
    }

    pub(crate) fn forget_copied_token(&mut self, id: u16) {
        if self.pending_entry_copy == Some(id) {
            self.pending_entry_copy = None;
        }
        self.copied_tokens.retain(|&copied| copied != id);
    }

    pub fn source_mana(&self, player: PlayerId) -> u16 {
        use crate::sites::rules::{SiteIncome, SiteModifier};
        let disabled = crate::courts::disabled_sites(self);
        let mut mana = 0;
        let mut silence = None;
        for site in self.sites.iter().flatten() {
            if site.is_rubble { continue; }
            let income = site.card.site_income();
            let opposing = site.controller != player;
            if opposing && !matches!(income, SiteIncome::Shared | SiteIncome::SharedWithWater) {
                continue;
            }
            let square = bit(site.sq);
            if disabled & square != 0 { continue; }
            let extra_mana = CARD_IR[site.card.0 as usize].static_extra_mana;
            let modifier = site.card.site_modifier();
            let no_mana = modifier == Some(SiteModifier::NoPrintedMana);
            let needs_empty = modifier == Some(SiteModifier::ManaOnlyWhenEmpty);
            let special_mana = no_mana || needs_empty || income != SiteIncome::Standard
                || matches!(modifier, Some(SiteModifier::ThresholdBonusMana { .. }));
            let silenced = (special_mana || extra_mana != 0)
                && *silence.get_or_insert_with(|| self.site_silence_mask()) & square != 0;
            let mut provided = if silenced {
                0
            } else {
                crate::catalog::sites_auras::site_extra_mana(self, site, player)
            };
            if !opposing {
                provided += u16::from(site.foundation.is_some());
                if !no_mana || silenced {
                    if crate::catalog::sites_auras::site_provides_printed_mana_and_affinity(self, site, silenced) {
                        provided += 1;
                        if !silenced {
                            provided += u16::from(extra_mana);
                        }
                    }
                    provided += crate::catalog::site_modifiers::site_extra_mana(self, site, player, silenced);
                    for aura in &self.auras {
                        if aura.sq_mask & square != 0 && !crate::sites::rules::site_is_fixed(self, site)
                            && !crate::ecs::forms::aura_abilities_suppressed(self, aura)
                        {
                            provided += u16::from(CARD_IR[aura.card.0 as usize].aura_extra_mana);
                        }
                    }
                }
            }
            if provided != 0 && crate::catalog::site_modifiers::doubles_income(self, site) {
                provided *= 2;
            }
            mana += provided;
        }
        mana += crate::catalog::minion_conditions::extra_mana(self, player);
        for unit in &self.units {
            if unit.controller == player && !unit.is_disabled() && !unit.silenced {
                mana += u16::from(CARD_IR[unit.card.0 as usize].static_extra_mana);
            }
        }
        for artifact in &self.artifacts {
            let extra = if let Some(crate::generated_rule_permissions::ArtifactIncome::InVoid { mana }) = artifact.card.artifact_income()
                && self.sites[usize::from(artifact.sq)].is_none()
            {
                mana
            } else {
                CARD_IR[artifact.card.0 as usize].static_extra_mana
            };
            if extra == 0 || self.artifact_silenced_by_acid_rain(artifact) {
                continue;
            }
            if self.artifact_controller(artifact) == Some(player) {
                mana += u16::from(extra);
            }
        }
        mana
    }

    pub fn available_mana(&self, player: PlayerId) -> u16 {
        if player != self.active_player || matches!(self.phase, Phase::Mulligan | Phase::Over) {
            return 0;
        }
        let p = &self.players[player as usize];
        self.source_mana(player).saturating_add(p.mana_gained).saturating_sub(p.mana_spent)
    }

    pub fn pay_mana(&mut self, player: PlayerId, amount: u8) -> bool {
        if amount == 0 {
            return true;
        }
        if self.available_mana(player) < u16::from(amount) {
            return false;
        }
        self.record_mana_spent(player, u16::from(amount));
        true
    }

    pub(crate) fn record_mana_spent(&mut self, player: PlayerId, amount: u16) {
        self.players[player as usize].mana_spent += amount;
    }

    pub fn gain_mana(&mut self, player: PlayerId, amount: u8) {
        if player == self.active_player {
            let gained = &mut self.players[player as usize].mana_gained;
            *gained = gained.saturating_add(u16::from(amount));
        }
    }

    fn sites_without_affinity(&self) -> u32 {
        crate::courts::disabled_sites(self)
            | crate::catalog::minion_combat::suppressed_threshold_sites(self)
            | crate::catalog::minion_entry::sinterfee_mask(self)
    }

    #[inline]
    pub fn thresholds_of(&self, player: PlayerId) -> Thresholds {
        let suppressed = self.sites_without_affinity();
        let mut th = self.site_modifiers.gained_affinity[usize::from(player)];
        let mut silence = None;
        let auras = crate::sites::rules::water_auras(self);
        for slot in &self.sites {
            if let Some(s) = slot
                && !s.is_rubble
                    && s.controller == player
                    && suppressed & bit(s.sq) == 0
                {
                    let affinity = self.site_affinity(s, &auras, &mut silence);
                    th.add(affinity);
                    if crate::catalog::site_modifiers::doubles_income(self, s) {
                        th.add(affinity);
                    }
                }
        }
        for unit in &self.units {
            if unit.controller == player {
                for card in crate::abilities_layer::active_cards(self, unit) {
                    if let Some(bonus) = affinity_bonus(card).or_else(|| card.site_transform().map(|_| card.def().thresholds)) {
                        th.add(bonus);
                    }
                }
            }
        }
        for artifact in &self.artifacts {
            if let Some(bonus) = affinity_bonus(artifact.card)
                && self.artifact_controller(artifact) == Some(player)
                && !self.artifact_silenced_by_acid_rain(artifact)
            {
                th.add(bonus);
            }
        }
        crate::catalog::sites_auras::apply_threshold_sites(self, player, &mut th, &auras, &mut silence);
        th
    }

    /// A cost needs an untapped, enabled unit without summoning sickness.
    /// Effects that tap a unit directly don't pay a cost.
    #[inline]
    pub(crate) fn can_pay_tap_cost(&self, unit: &Unit) -> bool {
        !unit.tapped
            && !unit.is_disabled()
            && (unit.is_avatar
                || unit.entered_turn != self.turn
                || self.unit_keywords(unit).has(Keywords::CHARGE))
    }

    /// Another minion's "can't untap" wins over anything that would untap this one.
    pub(crate) fn untap_blocked(&self, index: usize) -> bool {
        use crate::generated_rule_permissions::UnitTrait;
        !self.units[index].is_avatar
            && self.units.iter().enumerate().any(|(at, unit)| {
                crate::abilities_layer::has_active_rule(self, unit, |card| {
                    matches!(card.unit_trait(),
                        Some(UnitTrait::PreventMinionUntap { exclude_source }) if at != index || !exclude_source)
                })
            })
    }

    pub(crate) fn can_cast_spells(&self, player: PlayerId, caster: &Unit) -> bool {
        caster.controller == player && !caster.is_disabled() && !caster.silenced
            && (caster.is_avatar || self.unit_keywords(caster).has(Keywords::SPELLCASTER)
                || crate::catalog::collection_access::collection_grant(self, caster.id, None))
    }

    pub fn pending_collection_cast_site(&self) -> Option<u8> {
        match self.collection_prompt.as_ref().map(crate::ecs::access::AccessPrompt::payload) {
            Some(CollectionPrompt::CastMinion { destination, .. }) => Some(destination.sq),
            _ => None,
        }
    }

    /// Publicly revealed spell while its declaration or follow-up is pending.
    pub fn pending_random_spell(&self) -> Option<CardId> {
        self.chaoswish.as_ref()?.revealed()
    }

    pub fn magic_copies(&self, viewer: PlayerId) -> Option<[CardId; crate::generated_rule_permissions::COPY_OFFERINGS]> {
        self.archimago.as_ref()?.copies(viewer)
    }

    /// Whether a silence on `squares` that names artifacts reaches one at this location.
    pub(crate) fn artifact_silence_reaches(squares: u32, at: Loc) -> bool {
        matches!(at.region, Region::Surface | Region::Void) && squares & bit(at.sq) != 0
    }

    pub(crate) fn artifact_silenced_by_acid_rain(&self, artifact: &Artifact) -> bool {
        Self::artifact_silence_reaches(self.area_silence_mask(true), Loc { sq: artifact.sq, region: artifact.region })
            || crate::catalog::sites_auras::aura_disables_artifact(self, artifact)
            || crate::catalog::zone_choices::artifact_sleeps(self, artifact.id)
    }

    pub(crate) fn has_truesight(&self, bearer: u16) -> bool {
        self.unit_index(bearer).is_some_and(|slot| self.artifacts_modify(&self.units[slot]))
            && self.active_equipment(bearer).any(|artifact| artifact.card.def().keywords.has(Keywords::BEARER_TRUESIGHT))
    }

    pub fn can_see_unit(&self, observer: &Unit, target: &Unit) -> bool {
        self.can_see_unit_from(observer.id, observer.controller, target)
    }

    /// A copied spell can have a non-unit source, e.g. the Orb of Ba'al Berith.
    pub(crate) fn can_see_unit_from(&self, observer: u16, player: PlayerId, target: &Unit) -> bool {
        self.sees_past_stealth(observer, player, target)
            && !crate::catalog::site_modifiers::varmint_warrens_protects(self, target, player)
    }

    /// Stealth also hides carried artifacts and prevents combat responses.
    /// Protection against targeting the unit alone does neither.
    pub(crate) fn sees_past_stealth(&self, observer: u16, player: PlayerId, unit: &Unit) -> bool {
        !unit.stealth || unit.controller == player || self.has_truesight(observer)
    }

    /// Use for the printed word "target", before spending Ward or committing an effect.
    pub(crate) fn can_target_unit(&self, source: &Unit, target: &Unit) -> bool {
        self.can_see_unit(source, target) && !target.protected_from_card(self, source.card)
    }

    #[inline]
    pub fn avatar_of(&self, player: PlayerId) -> Option<&Unit> {
        let id = self.players[player as usize].avatar_unit_id;
        self.units.iter().find(|u| u.id == id)
    }

    pub(crate) fn has_no_atlas(&self, player: PlayerId) -> bool {
        self.avatar_of(player)
            .is_some_and(|avatar| avatar.card.uses_spellbook_for_sites())
    }

    /// A deck without an atlas has one sleeve for sites and spells. A mask doesn't change a deck's sleeves.
    pub(crate) fn sleeves_alike(&self, player: PlayerId) -> bool {
        self.avatar_of(player)
            .is_some_and(|avatar| avatar.physical_card().uses_spellbook_for_sites())
    }

    /// What the opponent can tell about a hand from the backs of its cards.
    pub(crate) fn hand_backs(&self, player: PlayerId) -> HandBacks {
        let mut backs = HandBacks::of(&self.players[usize::from(player)].hand);
        if self.sleeves_alike(player) {
            backs.spell += std::mem::take(&mut backs.site);
        }
        backs
    }

    pub(crate) fn avatar_of_mut(&mut self, player: PlayerId) -> Option<&mut Unit> {
        let id = self.players[player as usize].avatar_unit_id;
        self.units.iter_mut().find(|unit| unit.id == id)
    }

    /// Legal squares where `player` may place a new Site (adjacent to own site, or closest to Avatar).
    pub fn legal_site_mask(&self, player: PlayerId) -> u32 {
        let mut occupied = 0u32;
        for (sq, slot) in self.sites.iter().enumerate() {
            if let Some(s) = slot
                && !s.replaceable_rubble()
            {
                occupied |= 1u32 << sq;
            }
            if crate::catalog::site_modifiers::salt_the_earth_blocks_site_play(self, sq as u8) {
                occupied |= 1u32 << sq;
            }
        }
        let empty = ALL_SQUARES_MASK & !occupied;
        let my_sites = self.site_owner_mask(player);
        if my_sites != 0 {
            let adjacency = if self.edges_connected() { &crate::grid::ORTH_ADJ_WRAP } else { &crate::grid::ORTH_ADJ };
            let mut adj = 0u32;
            let mut m = my_sites;
            while m != 0 {
                let sq = m.trailing_zeros() as usize;
                m &= m - 1;
                adj |= adjacency[sq];
            }
            return adj & empty;
        }
        // With no sites, any free square tied for closest to the Avatar
        // is legal. Opposing sites can force the frontier several steps away.
        let here = self.avatar_of(player).map_or_else(
            || sq_of(2, if player == 0 { 0 } else { 3 }),
            |avatar| avatar.sq,
        );
        let wrap = self.edges_connected();
        let mut closest = usize::MAX;
        let mut choices = 0;
        for sq in crate::ecs::geometry::squares(empty) {
            let distance = crate::grid::steps_between(here, sq, wrap);
            if distance < closest {
                closest = distance;
                choices = 0;
            }
            if distance == closest {
                choices |= bit(sq);
            }
        }
        choices
    }

    /// Compatibility entry point for callers of the original avatar ability.
    pub fn activate_avatar_of_fire(&mut self, player: PlayerId) {
        self.enable_fire_site_spells(player);
    }

    /// Allow fire sites in hand to supply their alternate spell this turn.
    pub fn enable_fire_site_spells(&mut self, player: PlayerId) {
        self.equipment_rules.fire_site_spell_turn[usize::from(player)] = self.turn;
    }

    pub fn encase_in_ice(&mut self, unit_id: u16, caster: PlayerId) {
        self.equipment_rules.encased_units.push((unit_id, caster));
    }
}


#[cfg(feature = "copy-profile")]
thread_local! {
    static COPY_PROFILE: std::cell::Cell<[u64; 4]> = const { std::cell::Cell::new([0; 4]) };
}

/// Per worker, clone_from calls and nanoseconds for flows, realm, players.
#[cfg(feature = "copy-profile")]
pub fn take_copy_profile() -> [u64; 4] {
    COPY_PROFILE.with(|cell| cell.take())
}

/// Per-worker diagnostic counters. The two histograms use exact move counts.
#[cfg(feature = "copy-profile")]
#[derive(Default, Debug)]
pub struct CopyDetail {
    pub resolution_ns: u64,
    pub turn_ns: u64,
    pub catalog_ns: u64,
    pub modifiers_ns: u64,
    pub choices_ns: u64,
    pub abilities_ns: u64,
    pub usage_ns: u64,
    pub pending_ns: u64,
    pub realm_rows: u64,
    pub overlays: u64,
    pub overlay_rows: u64,
    pub depth_suspensions: std::collections::BTreeMap<usize, u64>,
    pub depth_spills: std::collections::BTreeMap<usize, u64>,
}

#[cfg(feature = "copy-profile")]
thread_local! {
    pub(crate) static COPY_DETAIL: std::cell::RefCell<CopyDetail> = std::cell::RefCell::default();
}

/// Read and reset the calling worker's detailed counters independently of take_copy_profile.
#[cfg(feature = "copy-profile")]
pub fn take_copy_detail() -> CopyDetail {
    COPY_DETAIL.take()
}
