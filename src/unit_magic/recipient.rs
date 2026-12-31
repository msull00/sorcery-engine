//! Codex, Casting Magics. Non-targeted choices are made when the spell resolves.
//! A quiet cast may combine payment and the choice in one action.

use super::{PreparedMagic, Resolution};
use crate::cards::{CardId, CardType};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::effects::{ScriptRegistry, TargetSpec, TraceHit};
use crate::engine::{
    Action, CemeteryCard, MovementTarget, PromptReply, WardBearer, check_state_based_with,
};
use crate::generated_cards::{MORTAL_MINION_TYPE, UNDEAD_MINION_TYPE};
use crate::generated_rule_permissions::{SpellPlan, targeted::Rule};
use crate::grid::{Loc, nearby_mask};
use crate::resolution::declared_draw::{self, Completion};
use crate::state::{GameState, PlayerId, Unit};

fn draws_first(card: CardId) -> bool {
    matches!(card.targeted(), Some((_, Rule::MovementAndDraw { .. })))
}

/// "Its site" takes one occupied square. A power or keyword change
/// affects the unit once, regardless of how many squares it occupies.
fn chooses_site(card: CardId) -> bool {
    use crate::generated_rule_permissions::immediate::ImmediateMagicRule::*;
    matches!(
        card.targeted(),
        Some((_, Rule::DestroyOccupiedSiteAndArtifacts))
    ) || matches!(
        card.immediate_magic_rule(),
        Some(
            WardAndTransformSite { .. }
                | StrikeAndTransformSite { .. }
                | StrikeSiteAndDamageNearby { .. }
        )
    )
}

impl TargetSpec {
    pub(crate) fn chooses_ally(self) -> bool {
        matches!(
            self,
            Self::AllyUnit | Self::AllyMinion | Self::EvilAllyUnit | Self::NearbyAlliedUndead
        )
    }

    pub(crate) fn chooses_geometry(self) -> bool {
        matches!(
            self,
            Self::WaterLine | Self::CardinalDirection | Self::SquareRotation
        )
    }

    pub(crate) fn chooses_recipient(self, card: CardId) -> bool {
        self.chooses_ally()
            || matches!(
                self,
                Self::Bless
                    | Self::AlliedSite
                    | Self::EvilMinion
                    | Self::MortalMinion
                    | Self::CemeteryMinion
                    | Self::Slide
                    | Self::SacrificeUndead
                    | Self::CasterOrAlliedWard
            )
            || self == Self::LocationWithinTwoSteps && !crate::catalog::magic::targets_ground(card)
    }

    pub(crate) fn geometry_is_immediate(
        self,
        state: &GameState,
        caster: &Unit,
        card: CardId,
    ) -> bool {
        self.chooses_geometry()
            && !crate::casting::reactions::interrupts_choice(state, caster, card)
    }

    /// Fold a quiet selection into the compact cast action. Resolution
    /// enumerates the same choices again if a cast reaction can intervene.
    pub(crate) fn offer_recipient_cast(
        self,
        state: &GameState,
        caster: &Unit,
        card: CardId,
        mut add: impl FnMut(Option<u8>, Option<u16>),
    ) {
        if self.chooses_geometry()
            || draws_first(card)
            || crate::casting::reactions::interrupts_choice(state, caster, card)
        {
            add(None, None);
            return;
        }
        let origin = Loc {
            sq: caster.sq,
            region: caster.region,
        };
        let mut offered = false;
        self.choices(state, caster.controller, origin, card, |action| {
            let (mut sq, id) = binding(action);
            if self == Self::AllyUnit && sq.is_none() {
                sq = id.and_then(|id| state.live_unit(id)).map(|unit| unit.sq);
            }
            offered = true;
            add(sq, id);
        });
        // An absent ally never prevents the independent parts of a spell.
        if !offered && self.chooses_ally() {
            add(None, None);
        }
    }

    fn choices(
        self,
        state: &GameState,
        player: PlayerId,
        origin: Loc,
        card: CardId,
        mut offer: impl FnMut(Action),
    ) {
        if self.chooses_geometry() {
            crate::movement::spell::offer(state, player, self, state.terrain_masks(), |movement| {
                offer(match movement {
                    MovementTarget::Direction(direction) => Action::ChooseDirection { direction },
                    _ => Action::ChooseMovement { movement },
                })
            });
            return;
        }
        if self == Self::CasterOrAlliedWard {
            offer(Action::ChooseWard { bearer: None });
            for unit in &state.units {
                if unit.controller == player && unit.ward {
                    offer(Action::ChooseWard {
                        bearer: Some(WardBearer::Unit(unit.id)),
                    });
                }
            }
            for site in state.sites.iter().flatten() {
                if site.controller == player && site.ward {
                    offer(Action::ChooseWard {
                        bearer: Some(WardBearer::Site(site.sq)),
                    });
                }
            }
            return;
        }
        if self == Self::CemeteryMinion {
            let owner = state.effective_cemetery_owner(player);
            for (index, card) in state.controlled_cemetery(player).iter().enumerate() {
                if card.def().cast_type() == CardType::Minion && u16::try_from(index).is_ok() {
                    offer(Action::ChooseCemeteryCard {
                        card: Some(CemeteryCard { owner, index }),
                    });
                }
            }
            return;
        }
        let nearby = nearby_mask(origin.sq, state.edges_connected());
        if matches!(
            self,
            Self::Bless | Self::AlliedSite | Self::LocationWithinTwoSteps
        ) {
            // Neither "a nearby site" nor "an allied site" is a target, so both cross regions.
            let mut locations = match self {
                Self::Bless => nearby,
                Self::AlliedSite => state.site_owner_mask(player),
                _ => crate::actions::locations_within_two_steps(state, origin),
            };
            while locations != 0 {
                let sq = locations.trailing_zeros() as u8;
                locations &= locations - 1;
                if self == Self::LocationWithinTwoSteps || state.sites[usize::from(sq)].is_some() {
                    offer(Action::ChooseSquare { sq: Some(sq) });
                }
            }
            if self != Self::Bless {
                return;
            }
        }
        if self.chooses_ally() || self == Self::None {
            self.allies(state, player, origin, card, |unit, portion| {
                offer(if let Some(at) = portion {
                    Action::ChooseEntityAt {
                        entity_id: unit.id,
                        at,
                    }
                } else {
                    Action::ChooseUnit { unit_id: unit.id }
                });
            });
            return;
        }
        // Choosing a unit does not target it. Stealth and restrictions on
        // targeting do not hide an otherwise eligible recipient.
        for unit in &state.units {
            let eligible = match self {
                Self::EvilMinion => !unit.is_avatar && state.treats_as_evil(unit, player),
                Self::MortalMinion => {
                    !unit.is_avatar && state.effective_minion_types(unit) & MORTAL_MINION_TYPE != 0
                }
                Self::Bless => {
                    !unit.is_avatar && geometry::overlaps_area(state, unit, origin, nearby)
                }
                Self::Slide => {
                    unit.controller == player || unit.is_disabled()
                }
                Self::SacrificeUndead => {
                    crate::catalog::unit_projectiles::sacrificable_undead(state, unit, player)
                }
                _ => unreachable!("not a non-targeted spell choice"),
            };
            if eligible
                && (self == Self::SacrificeUndead || !state.unit_protected_from_non_unit(unit))
            {
                offer(Action::ChooseUnit { unit_id: unit.id });
            }
        }
    }

    /// The same legal domain is used for the shortcut and the live choice.
    /// A spell acting at an ally's site can specify an occupied portion.
    fn allies(
        self,
        state: &GameState,
        player: PlayerId,
        origin: Loc,
        card: CardId,
        mut offer: impl FnMut(&Unit, Option<Loc>),
    ) {
        let site = chooses_site(card);
        for unit in &state.units {
            if unit.controller != player || state.unit_protected_from_non_unit(unit) {
                continue;
            }
            match self {
                Self::AllyUnit | Self::EvilAllyUnit => {
                    if self == Self::EvilAllyUnit && !state.treats_as_evil(unit, player) {
                        continue;
                    }
                    if site && unit.footprint.is_some() {
                        for at in geometry::locations(state, unit) {
                            offer(unit, Some(at));
                        }
                    } else {
                        offer(unit, None);
                    }
                }
                Self::NearbyAlliedUndead
                    if !unit.is_avatar
                        && state.effective_minion_types(unit) & UNDEAD_MINION_TYPE != 0
                        && geometry::overlaps_area(
                            state,
                            unit,
                            origin,
                            nearby_mask(origin.sq, state.edges_connected()),
                        ) =>
                {
                    offer(unit, None)
                }
                Self::AllyMinion if !unit.is_avatar => offer(unit, None),
                // Overpower's native plan chooses any ally.
                Self::None => offer(unit, None),
                _ => {}
            }
        }
    }
}

/// Existing compact spell contexts store either an entity ID, a square,
/// or a cemetery index. Only the typed, validated reply may supply it.
fn binding(action: Action) -> (Option<u8>, Option<u16>) {
    match action {
        Action::ChooseUnit { unit_id } => (None, Some(unit_id)),
        Action::ChooseEntityAt { entity_id, at } => (Some(at.sq), Some(entity_id)),
        Action::ChooseSquare { sq } => (sq, None),
        Action::ChooseCemeteryCard { card: Some(card) } => (
            None,
            Some(u16::try_from(card.index).expect("offered cemetery index")),
        ),
        Action::ChooseWard { bearer } => match bearer {
            Some(WardBearer::Unit(id)) => (None, Some(id)),
            Some(WardBearer::Site(sq)) => (Some(sq), None),
            None => (None, None),
        },
        _ => unreachable!("not a spell recipient"),
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Recipient {
    magic: PreparedMagic,
    owner: PlayerId,
}

impl AccessPayload for Recipient {
    fn player(self) -> PlayerId {
        self.magic.ctx.controller
    }

    fn source(self, _state: &GameState) -> Option<CardId> {
        Some(self.magic.ctx.source_card)
    }

    fn actions(self, state: &GameState, player: PlayerId, offer: impl FnMut(Action)) {
        let ctx = self.magic.ctx;
        let origin = Loc {
            sq: ctx.sq,
            region: ctx.region,
        };
        crate::catalog::magic::target_spec(ctx.source_card).choices(
            state,
            player,
            origin,
            ctx.source_card,
            offer,
        );
    }
}

impl Recipient {
    pub(super) fn start<const TRACE: bool, R: ScriptRegistry>(
        magic: PreparedMagic,
        owner: PlayerId,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let recipient = Self { magic, owner };
        if draws_first(magic.ctx.source_card) {
            declared_draw::start(
                state,
                recipient.player(),
                magic.ctx.source_card,
                1,
                Completion::ChooseRecipient(Box::new(recipient)),
            );
            declared_draw::resume::<TRACE, R>(state, registry, trace);
        } else {
            recipient.choose::<TRACE, R>(state, registry, trace);
        }
    }

    pub(crate) fn choose<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if let Some(prompt) = AccessPrompt::new_if(state, self, |choices| !choices.is_empty()) {
            state.spell_prompts.recipient = Some(prompt);
        } else {
            // Carry out independent instructions, e.g. "Draw a spell".
            self.resolve::<TRACE, R>(state, registry, trace);
        }
    }

    pub(crate) fn cancel(self, state: &mut GameState) {
        self.magic.cancel(state, self.owner);
    }

    pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        PromptReply {
            player,
            action,
            registry,
            trace,
        }: PromptReply<'_, TRACE, R>,
    ) -> Result<(), &'static str> {
        let mut choice = AccessPrompt::take_reply(
            &mut state.spell_prompts.recipient,
            player,
            action,
            "missing spell",
            "illegal spell choice",
        )?;
        match action {
            Action::ChooseDirection { direction } => {
                choice.magic.resolution =
                    Resolution::Displacement(MovementTarget::Direction(direction));
            }
            Action::ChooseMovement { movement } => {
                choice.magic.resolution = Resolution::Displacement(movement);
            }
            _ => {
                (choice.magic.ctx.target_sq, choice.magic.ctx.target_unit) = binding(action);
                if let Action::ChooseUnit { unit_id }
                | Action::ChooseEntityAt {
                    entity_id: unit_id, ..
                } = action
                {
                    choice
                        .magic
                        .blessings
                        .ward_chosen::<TRACE>(state, player, unit_id, trace);
                }
            }
        }
        choice.resolve::<TRACE, R>(state, registry, trace);
        Ok(())
    }

    fn resolve<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        match self.magic.resolution {
            Resolution::Recipient => {
                if crate::catalog::magic::target_spec(self.magic.ctx.source_card).chooses_geometry()
                {
                    // The last allied water site disappeared during a reaction.
                    self.magic.final_zone(self.owner).after_deaths(state);
                } else {
                    let mut magic = self.magic;
                    magic.resolution = Resolution::Spell { x: 0 };
                    magic.resolve::<TRACE, R>(state, self.owner, registry, trace);
                }
            }
            Resolution::Displacement(_) => {
                self.magic
                    .resolve::<TRACE, R>(state, self.owner, registry, trace);
            }
            Resolution::Overpower => {
                let ctx = self.magic.ctx;
                let Some(SpellPlan::AllyPowerThisTurn { power }) = ctx.source_card.spell_plan()
                else {
                    unreachable!("generated ally power plan");
                };
                if let Some(index) = ctx.target_unit.and_then(|id| state.unit_index(id))
                    && !state.unit_cannot_be_modified(&state.units[index])
                {
                    let unit = &mut state.units[index];
                    unit.temp_power = unit.temp_power.saturating_add(power);
                }
                check_state_based_with::<TRACE, R>(state, registry, trace);
                self.magic.final_zone(self.owner).after_deaths(state);
            }
            _ => unreachable!("no recipient choice for this plan"),
        }
    }
}
