//! Frame ownership for cemetery and collection decisions.

use crate::cards::CardId;
use crate::ecs::interrupt::{CatalogRoute, Window};
use crate::ecs::prompt::PromptFrame;
use crate::engine::{Action, ChoicePurpose};
use crate::state::{GameState, PlayerId};
use smallvec::SmallVec;

pub(crate) trait AccessPayload: Copy {
    fn source(self, _state: &GameState) -> Option<CardId> {
        None
    }

    fn player(self) -> PlayerId;
    fn actions(self, state: &GameState, player: PlayerId, offer: impl FnMut(Action));
}

#[derive(Clone, Debug)]
pub(crate) struct AccessPrompt<P>(Box<PromptFrame<P, Action>>);

impl<P: AccessPayload> AccessPrompt<P> {
    pub fn new(state: &mut GameState, payload: P) -> Self {
        Self::new_if(state, payload, |_| true).expect("unconditional prompt")
    }

    /// Filter the complete domain before allocating a frame or consuming its ID.
    pub fn new_if(state: &mut GameState, payload: P, needed: impl FnOnce(&[Action]) -> bool) -> Option<Self> {
        let player = payload.player();
        let mut choices = SmallVec::<[Action; 4]>::new();
        payload.actions(state, player, |action| choices.push(action));
        needed(&choices).then(|| Self(Box::new(PromptFrame::open(state, player, payload, choices))))
    }

    fn source_for(&self, state: &GameState, seat: PlayerId, reply: Action) -> Option<CardId> {
        if !self.0.choices(seat).contains(&reply) {
            return None;
        }
        self.payload().source(state)
    }

    fn decision<R>(&self, route: R) -> PendingDecision<'_, R> {
        self.0.pending(route)
    }

    pub fn payload(&self) -> P {
        self.0.continuation()
    }

    pub fn player(&self) -> PlayerId {
        self.0.chooser()
    }

    pub fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        out.extend_from_slice(self.0.choices(player));
    }

    /// Return the continuation only after the frame accepts the response.
    pub fn take_reply(
        slot: &mut Option<Self>,
        player: PlayerId,
        action: Action,
        missing: &'static str,
        refusal: &'static str,
    ) -> Result<P, &'static str> {
        let payload = slot.as_ref().ok_or(missing)?.payload();
        Self::complete(slot, player, action, refusal)?;
        Ok(payload)
    }

    /// Consume a rule-validated response before applying costs or effects.
    pub fn complete(
        slot: &mut Option<Self>,
        player: PlayerId,
        action: Action,
        refusal: &'static str,
    ) -> Result<(), &'static str> {
        let pending = slot.as_mut().expect("validated access prompt");
        pending.0.accept(player, &action).map_err(|_| refusal)?;
        slot.take().expect("accepted access prompt").0.finish();
        Ok(())
    }
}

#[cfg(feature = "ecs-replay")]
impl<P: AccessPayload + serde::Serialize> serde::Serialize for AccessPrompt<P> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(serde::Serialize)]
        struct Snapshot<'a, P> {
            #[serde(flatten)]
            payload: P,
            frame: &'a PromptFrame<P, Action>,
        }

        if let Some(frame) = self.0.archived() {
            Snapshot {
                payload: self.payload(),
                frame,
            }
            .serialize(serializer)
        } else {
            self.payload().serialize(serializer)
        }
    }
}

/// Borrowed for one query. The original frame alone accepts and consumes replies.
pub(crate) struct PendingDecision<'a, R> {
    pub route: R,
    pub player: PlayerId,
    choices: &'a [Action],
}

impl<R> PendingDecision<'_, R> {
    pub fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        if player == self.player {
            out.extend_from_slice(self.choices);
        }
    }
}

/// A choice may suspend another spell. Keep each owning frame, but select
/// exactly one response domain for offers, dispatch, seat and replay window.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct SpellPrompts {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) artifact_allocation: Option<Box<crate::catalog::artifact_allocation::Prompt>>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) recipient: Option<AccessPrompt<crate::unit_magic::Recipient>>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) enduring_faith: Option<AccessPrompt<crate::catalog::enduring_faith::EnduringFaith>>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) replication: Option<AccessPrompt<crate::replication::Replication>>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) detonate: Option<AccessPrompt<crate::catalog::detonate::Detonate>>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) displace: Option<AccessPrompt<crate::catalog::displace::Displace>>,
}

impl GameState {
    /// Presentation context for a trusted offer in the current position.
    /// This does not validate a reply. Hosts should use the viewer's observation.
    pub fn choice_purpose(&self, offered: Action) -> Option<ChoicePurpose> {
        use ChoicePurpose::*;
        if let Some(seat) = crate::casting::costs::chooser(self)
            && Window::pending(self) == Some(Window::CastDeclaration)
            && crate::casting::costs::source_for(self, seat, offered).is_some()
        {
            return Some(crate::casting::costs::assigning_for(self, seat)
                .map_or(DeclareCost, |unit_id| AssignTarget { unit_id }));
        }
        if Window::pending(self) == Some(Window::Recipient) {
            return Some(ResolveSpell);
        }
        let purpose = match offered {
            Action::FinishSelection | Action::ChooseStep { .. }
                if Window::pending(self) == Some(Window::RouteDeclaration) => {
                ContinueRoute { unit_id: self.route_declaration.as_ref()?.explicit_unit()? }
            }
            Action::ChooseEntity { .. }
                if Window::pending(self) == Some(Window::Catalog(CatalogRoute::ZoneChoices)) => {
                self.zone_choices.prompt.as_ref()?.payload().entity_purpose()?
            }
            Action::ChoosePlayer { .. } if Window::pending(self) == Some(Window::VaultOrder) => FirstDraw,
            Action::ChooseUnit { .. } if Window::pending(self) == Some(Window::Flood) => SpareFromSubmersion,
            Action::ChooseUnit { .. } if Window::pending(self) == Some(Window::Pursuit) => {
                crate::movement::pursuit::purpose(self)?
            }
            Action::ChooseUnit { .. } if Window::pending(self) == Some(Window::PassiveEntry) => {
                self.summon_site_order.as_ref()?.continuation_ref().pursuit_purpose(self.action_player())?
            }
            Action::ChooseCast { .. } => match Window::pending(self)? {
                Window::CastReaction => RetargetCopy,
                Window::Chaoswish => CastRevealedSpell,
                _ => return None,
            },
            Action::ChooseEntityAt { .. } | Action::ChooseProjectileOrigin { .. }
                if Window::pending(self) == Some(Window::Projectile) => ProjectileOrigin,
            Action::ChooseEntityAt { .. } => match Window::pending(self)? {
                Window::Rack => ExtendFootprint,
                Window::Detonation => DestroyAt,
                _ => return None,
            },
            Action::ChooseSquare { sq: Some(_) } if self.choosing_vacant_site() => CreateSite,
            Action::ChoosePlacement { .. }
                if Window::pending(self) == Some(Window::Catalog(CatalogRoute::Cemetery)) => {
                let sq = self.cemetery_prompt.as_ref()?.payload().placement_square()?;
                ReturnFromCemetery { sq }
            }
            _ => return None,
        };
        Some(purpose)
    }

    fn choosing_vacant_site(&self) -> bool {
        matches!(self.site_follow_up, Some(crate::sites::play::SiteFollowUp::ChooseRubble { .. }))
            && self.phase != crate::state::Phase::Over
            && self.end_triggers.is_none() && self.start_triggers.is_none()
            && self.death_flow.is_none() && Window::pending(self).is_none()
    }

    /// Source of a shared reply in the current frame, for post-game analysis.
    /// Use the pre-action state and the seat whose resources are in use.
    /// Unattributed choices, suspended frames and stale replies return None.
    pub fn pending_choice_source(&self, seat: PlayerId, reply: Action) -> Option<CardId> {
        if self.phase == crate::state::Phase::Over {
            return None;
        }
        use CatalogRoute::*;
        match Window::pending(self) {
            Some(Window::CastDeclaration) => crate::casting::costs::source_for(self, seat, reply),
            Some(Window::Projectile) => {
                let projectile = self.projectile.as_ref()?;
                projectile.decision()?.offers(seat.try_into().ok()?).contains(&reply).then(|| projectile.source())
            }
            Some(Window::Blink) => self.blink.as_ref()?.source_for(seat, reply),
            Some(Window::ArtifactAllocation) => {
                let prompt = self.spell_prompts.artifact_allocation.as_ref()?;
                prompt.choices(seat).contains(&reply).then_some(prompt.continuation_ref().source)
            }
            Some(Window::Form) => self.form_choice.as_ref()?.source_for(self, seat, reply),
            Some(Window::Collection) => self.collection_prompt.as_ref()?.source_for(self, seat, reply),
            Some(Window::SiteAttack) => {
                let prompt = self.site_attack.as_ref()?.prompt();
                prompt.choices(seat).contains(&reply).then_some(*prompt.continuation_ref())?
            }
            Some(Window::Catalog(SiteTrigger)) => self.site_triggers.prompt.as_ref()?.source_for(self, seat, reply),
            Some(Window::Catalog(MinionTriggers)) => self.minion_triggers.prompt.as_ref()?.source_for(self, seat, reply),
            Some(Window::Catalog(Cemetery)) => self.cemetery_prompt.as_ref()?.source_for(self, seat, reply),
            Some(Window::Catalog(DamageAllocation)) => self.damage_allocation.prompt.as_ref()?.source_for(self, seat, reply),
            Some(Window::Catalog(ZoneChoices)) => self.zone_choices.prompt.as_ref()?.source_for(self, seat, reply),
            Some(Window::Catalog(ForcedTravel)) => self.forced_travel.prompt.as_ref()?.source_for(self, seat, reply),
            Some(Window::Catalog(SpecialAction)) => self.special_actions.prompt.as_ref()?.source_for(self, seat, reply),
            Some(Window::Catalog(PermanentActions)) => self.permanent_actions.prompt.as_ref()?.source_for(self, seat, reply),
            Some(Window::MinionEntry) => self.minion_entry.prompt.as_ref()?.source_for(seat, reply),
            Some(Window::AuraExpiry) => self.aura_expiry.as_ref()?.source_for(self, seat, reply),
            Some(Window::Recipient) => self.spell_prompts.recipient.as_ref()?.source_for(self, seat, reply),
            Some(Window::Replication) => self.spell_prompts.replication.as_ref()?.source_for(self, seat, reply),
            Some(Window::Displace) => self.spell_prompts.displace.as_ref()?.source_for(self, seat, reply),
            Some(Window::CagePlacement) => self.cage_genesis.as_ref()?.prompt()?.source_for(self, seat, reply),
            Some(Window::Maelstrom) => self.maelstrom.as_ref()?.prompt()?.source_for(self, seat, reply),
            Some(Window::Chaoswish) => self.chaoswish.as_ref()?.source_for(seat, reply),
            Some(Window::Earthquake) => self.earthquake.as_ref()?.source_for(self, seat, reply),
            Some(Window::SummonSites) => self.summon_sites?.source_for(seat, reply),
            Some(Window::Rack) => self.rack.as_ref()?.choice.as_ref()?.source_for(self, seat, reply),
            Some(Window::Detonation) => self.spell_prompts.detonate.as_ref()?.source_for(self, seat, reply),
            Some(Window::VaultOrder) => self.vault_order.as_ref()?.source_for(seat, reply),
            Some(Window::DeclaredDraw) => self.declared_draw.as_ref()?.source_for(seat, reply),
            Some(Window::RiverLook) => self.river_look.as_ref()?.source_for(seat, reply),
            None if self.choosing_vacant_site() => crate::sites::play::rubble_source(self, seat, reply),
            Some(Window::CastReaction) => self.cast_reactions.as_ref()?.source_for(self, seat, reply),
            None if matches!(reply, Action::ChooseHandCard { .. }) => self.start_triggers.as_ref()?.discard_source(seat, reply),
            None => self.end_triggers.as_ref()?.source_for(self, seat, reply),
            _ => None,
        }
    }

    /// Select the live resolution prompt once for seat, offers, reply and replay.
    /// A parked effect without an open choice yields to the next prompt.
    pub(crate) fn resolution_decision(&self) -> Option<PendingDecision<'_, Window>> {
        if let Some(prompt) = &self.spell_prompts.artifact_allocation {
            return Some(prompt.pending(Window::ArtifactAllocation));
        }
        if let Some(prompt) = &self.spell_prompts.recipient {
            return Some(prompt.decision(Window::Recipient));
        }
        if let Some(prompt) = &self.spell_prompts.enduring_faith {
            return Some(prompt.decision(Window::EnduringFaith));
        }
        if let Some(prompt) = &self.spell_prompts.replication {
            return Some(prompt.decision(Window::Replication));
        }
        if let Some(prompt) = &self.spell_prompts.detonate {
            return Some(prompt.decision(Window::Detonation));
        }
        if let Some(prompt) = &self.spell_prompts.displace {
            return Some(prompt.decision(Window::Displace));
        }
        if let Some(prompt) = self.cage_genesis.as_ref().and_then(|cage| cage.prompt()) {
            return Some(prompt.decision(Window::CagePlacement));
        }
        if let Some(prompt) = self.depth_response.as_ref().and_then(|depth| depth.prompt()) {
            return Some(prompt.decision(Window::DepthResponse));
        }
        if let Some(prompt) = self.maelstrom.as_ref().and_then(|pull| pull.prompt()) {
            return Some(prompt.decision(Window::Maelstrom));
        }
        if let Some(prompt) = &self.earthquake {
            return Some(prompt.decision(Window::Earthquake));
        }
        if let Some(prompt) = self.rack.as_ref().and_then(|rack| rack.choice.as_ref()) {
            return Some(prompt.decision(Window::Rack));
        }
        if let Some(prompt) = &self.swap_facing {
            return Some(prompt.decision(Window::SwapFacing));
        }
        self.transform_location.as_ref().map(|t| t.choice.decision(Window::Transform))
    }
}

impl<P> PromptFrame<P, Action> {
    pub(crate) fn pending<R>(&self, route: R) -> PendingDecision<'_, R> {
        let player = self.chooser();
        PendingDecision { route, player, choices: self.choices(player) }
    }
}

pub(crate) enum BoardRoute {
    Projectile,
    Blink,
    Form,
    Wall,
    Attack,
    SummonOrder,
    EntryOrder,
    Warp,
}

impl BoardRoute {
    pub(crate) fn window(self) -> Window {
        match self {
            Self::Projectile => Window::Projectile,
            Self::Blink => Window::Blink,
            Self::Form => Window::Form,
            Self::Wall => Window::WallCrossing,
            Self::Attack => Window::SiteAttack,
            Self::SummonOrder | Self::EntryOrder => Window::PassiveEntry,
            Self::Warp => Window::Warp,
        }
    }
}

pub(crate) enum EntryRoute {
    AuraExpiry,
    Copy,
    Collection,
}

impl GameState {
    /// A driver can remain parked during an arrival or hit. Only a live
    /// decision can preempt the spell that is currently resolving.
    pub(crate) fn board_decision(&self) -> Option<PendingDecision<'_, BoardRoute>> {
        use BoardRoute::*;
        fn bind(route: BoardRoute, decision: &crate::ecs::driver::Decision<Action>) -> PendingDecision<'_, BoardRoute> {
            let seat = decision.player();
            PendingDecision { route, player: seat.into(), choices: decision.offers(seat) }
        }
        if let Some(decision) = self.projectile.as_ref().and_then(|p| p.decision()) {
            return Some(bind(Projectile, decision));
        }
        if let Some(decision) = self.blink.as_ref().and_then(|b| b.decision()) {
            return Some(bind(Blink, decision));
        }
        if let Some(prompt) = &self.form_choice {
            return Some(prompt.decision(Form));
        }
        if let Some(prompt) = self.wall_crossing_order.as_ref().and_then(|order| order.prompt()) {
            return Some(prompt.pending(Wall));
        }
        if let Some(attack) = &self.site_attack {
            return Some(attack.prompt().pending(Attack));
        }
        if let Some(prompt) = &self.summon_site_order {
            return Some(prompt.pending(SummonOrder));
        }
        if let Some(prompt) = &self.entry_order {
            return Some(prompt.decision(EntryOrder));
        }
        self.warp_choice.as_ref().map(|prompt| prompt.decision(Warp))
    }

    /// Entry choices suspend collection access. Keep the parent frame intact
    /// until the child has consumed its own response.
    pub(crate) fn entry_decision(&self) -> Option<PendingDecision<'_, EntryRoute>> {
        if let Some(prompt) = &self.aura_expiry {
            return Some(prompt.decision(EntryRoute::AuraExpiry));
        }
        if let Some(prompt) = &self.entry_copy {
            return Some(prompt.decision(EntryRoute::Copy));
        }
        self.collection_prompt.as_ref().map(|prompt| prompt.decision(EntryRoute::Collection))
    }


    /// Resolve competing catalog prompts in legal-action order. Cemetery
    /// choices have priority over a simultaneous site trigger.
    pub(crate) fn catalog_decision(&self) -> Option<PendingDecision<'_, CatalogRoute>> {
        if let Some(prompt) = &self.cemetery_prompt {
            return Some(prompt.decision(CatalogRoute::Cemetery));
        }
        if let Some(prompt) = self.collection_access.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::CollectionAccess));
        }
        if let Some(prompt) = self.damage_allocation.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::DamageAllocation));
        }
        // A site entered during a spell interrupts the rest of that spell.
        if let Some(prompt) = self.site_triggers.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::SiteTrigger));
        }
        if let Some(prompt) = self.zone_choices.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::ZoneChoices));
        }
        if let Some(prompt) = self.forced_travel.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::ForcedTravel));
        }
        if let Some(prompt) = self.special_actions.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::SpecialAction));
        }
        if let Some(prompt) = self.minion_turn_choices.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::MinionTurnChoices));
        }
        if let Some(prompt) = self.genesis_zones.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::GenesisZones));
        }
        if let Some(prompt) = self.minion_triggers.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::MinionTriggers));
        }
        if let Some(prompt) = self.permanent_actions.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::PermanentActions));
        }
        if let Some(prompt) = self.identity_control.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::IdentityControl));
        }
        if let Some(prompt) = self.minion_drags.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::MinionDrags));
        }
        if let Some(prompt) = self.borrowed_abilities.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::BorrowedAbilities));
        }
        if let Some(prompt) = self.area_effects.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::AreaEffects));
        }
        if let Some(prompt) = self.minion_flights.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::MinionFlights));
        }
        if let Some(prompt) = self.spell_sequences.as_ref().and_then(|c| c.prompt.as_ref()) {
            return Some(prompt.decision(CatalogRoute::SpellSequences));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::expand_actions_without_hooks;
    use crate::cards::card_by_name;
    use crate::catalog::identity_control::Prompt::Offering;
    use crate::catalog::permanent_actions::Prompt::Altar;
    use crate::ecs::interrupt::Window;
    use crate::engine::{DeckSpec, apply_action_without_hooks, create_game};
    use crate::state::Phase;

    #[test]
    fn blink_releases_the_board_decision_until_vaults_finishes() {
        use crate::engine::{DeckChoice, apply_action_with};
        use crate::grid::{Loc, Region};
        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Avatar of Earth"), spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let mut state = crate::engine::create_game_with_first([deck(), deck()], 42, 0);
        state.phase = Phase::Main;
        state.turn = 3;
        for (sq, slot) in state.sites.iter_mut().enumerate() {
            let site = if sq == 3 { "Vaults of Zul" } else { "Spire" };
            *slot = Some(crate::state::Site::played(card(site), 0, sq as u8));
        }
        state.players[0].hand = vec![card("Blink")];
        state.players[0].spellbook.extend([card("Bone Spear"); 4]);
        let avatar = state.players[0].avatar_unit_id;
        let registry = crate::StaticScriptRegistry::build();
        let act = |state: &mut GameState, action| {
            apply_action_with::<false, _>(state, 0, action, &registry, &mut Vec::new()).unwrap();
        };
        act(&mut state, Action::CastMagic {
            hand_idx: 0, caster_id: avatar, target_sq: None, target_unit: None,
        });
        assert_eq!(Window::pending(&state), Some(Window::Blink));
        act(&mut state, Action::Teleport {
            unit_id: avatar, dest: Loc { sq: 3, region: Region::Surface },
        });
        assert!(state.blink.is_some());
        assert!(state.board_decision().is_none());
        assert_eq!(Window::pending(&state), Some(Window::DeclaredDraw));
        act(&mut state, Action::DeclareDrawSplit { sites: 0 });
        for _ in 0..3 {
            act(&mut state, Action::DrawChoice { deck: DeckChoice::Spellbook });
        }
        assert_eq!(Window::pending(&state), Some(Window::Blink));
        act(&mut state, Action::DrawChoice { deck: DeckChoice::Spellbook });
        assert_eq!(state.players[0].hand.len(), 4);
        assert!(!state.has_pending_response());
    }

    #[test]
    fn maelstrom_holds_earthquake_until_the_pull_choice_returns() {
        use crate::effects::NoopRegistry;
        use crate::engine::OptionalEffect;
        use crate::state::Site;
        use crate::unit_magic::FinalZone;
        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Sorcerer"), spellbook: vec![], atlas: vec![], collection: vec![],
        };
        for player in 0..=1 {
            let other = 1 - player;
            let mut state = crate::engine::create_game_with_first([deck(), deck()], 42, other);
            state.phase = Phase::Main;
            state.turn = 5;
            let site = Site::played(card("Maelström"), player, 12);
            for (sq, slot) in state.sites.iter_mut().enumerate() {
                *slot = Some(Site::played(card("Pond"), other, sq as u8));
            }
            state.sites[12] = Some(site);
            crate::effects::summon_token_at(&mut state, "Field Laborers", other, 11,
                crate::grid::Region::Surface).unwrap();
            let quake = card("Earthquake");
            crate::catalog::earthquake::start::<false, _>(&mut state, quake, other,
                FinalZone::spell(quake, other), &NoopRegistry, &mut Vec::new());
            let parent = expand_actions_without_hooks(&state, other);
            assert!(!parent.is_empty());

            crate::catalog::maelstrom::start::<false>(&mut state, site, &mut Vec::new());
            let decline = Action::ChooseOptional { effect: OptionalEffect::PullTowardSite { sq: 12 }, accept: false };
            assert_eq!(Window::pending(&state), Some(Window::Maelstrom));
            assert_eq!(state.action_seat(), player);
            assert!(expand_actions_without_hooks(&state, other).is_empty());
            assert!(expand_actions_without_hooks(&state, player).contains(&decline));
            assert!(apply_action_without_hooks(&mut state, other, decline).is_err());
            assert!(apply_action_without_hooks(&mut state, player, parent[0]).is_err());
            apply_action_without_hooks(&mut state, player, decline).unwrap();
            assert_eq!(Window::pending(&state), Some(Window::Earthquake));
            assert_eq!(state.action_seat(), other);
            assert_eq!(expand_actions_without_hooks(&state, other), parent);
            assert!(apply_action_without_hooks(&mut state, player, decline).is_err());
            apply_action_without_hooks(&mut state, other, parent[0]).unwrap();
            assert!(state.earthquake.is_none());
        }
    }

    #[test]
    fn animation_cannot_bypass_a_nested_spell_choice() {
        use crate::effects::{EffectCtx, summon_token_at};
        use crate::grid::{Region, bit};
        use crate::state::{Aura, Site};
        use crate::unit_magic::FinalZone;

        let card = |name| card_by_name(name).unwrap();
        let deck = |avatar| DeckSpec {
            avatar: card(avatar), spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let mut state = crate::engine::create_game_with_first(
            [deck("Enchantress"), deck("Avatar of Air")], 17, 0,
        );
        state.phase = Phase::Main;
        state.turn = 3;
        for (sq, site) in state.sites.iter_mut().enumerate() {
            *site = Some(Site::played(card("Spire"), 0, sq as u8));
        }
        let caster = summon_token_at(&mut state, "Apprentice Wizard", 0, 7, Region::Surface).unwrap();
        let first = summon_token_at(&mut state, "Sturmgeist", 1, 6, Region::Surface).unwrap();
        summon_token_at(&mut state, "Sturmgeist", 1, 8, Region::Surface).unwrap();
        let target = summon_token_at(&mut state, "Bosk Troll", 1, 19, Region::Surface).unwrap();
        let id = state.alloc_id();
        state.auras.push(Aura {
            id, card: card("Flood"), sq_mask: bit(11) | bit(12) | bit(16) | bit(17),
            controller: 0, owner: 0, entered_turn: 1, entered_at: 0, border: None,
            mesmerism: None, animation: None, copied_from: None,
        });
        state.players[0].hand.push(card("Zap!"));
        apply_action_without_hooks(&mut state, 0, Action::CastMagic {
            hand_idx: 0, caster_id: caster, target_sq: None, target_unit: Some(target),
        }).unwrap();
        apply_action_without_hooks(&mut state, 1, Action::OrderCastReaction { source_id: first }).unwrap();
        assert_eq!(Window::pending(&state), Some(Window::CastReaction));
        let animate = Action::AnimateAura { aura_id: Some(id) };
        let parent = expand_actions_without_hooks(&state, 0);
        assert!(parent.contains(&animate));
        // Install a child prompt for the same seat to isolate route priority.
        let ctx = EffectCtx {
            source_card: card("Enduring Faith"), controller: 0, source_unit: None,
            sq: 7, region: Region::Surface, target_unit: None, target_sq: None,
        };
        crate::catalog::enduring_faith::EnduringFaith::start::<false>(&mut state, ctx,
            FinalZone::spell(ctx.source_card, 0), Default::default(), &mut Vec::new());
        let child = Action::ChooseUnit { unit_id: caster };
        assert_eq!(Window::pending(&state), Some(Window::EnduringFaith));
        assert_eq!(expand_actions_without_hooks(&state, 0), [child]);
        let before = format!("{state:?}");
        assert!(apply_action_without_hooks(&mut state, 0, animate).is_err());
        assert_eq!(format!("{state:?}"), before);
        apply_action_without_hooks(&mut state, 0, child).unwrap();
        assert_eq!(Window::pending(&state), Some(Window::CastReaction));
        assert_eq!(expand_actions_without_hooks(&state, 0), parent);
        apply_action_without_hooks(&mut state, 0, animate).unwrap();
        assert!(state.unit_index(id).is_some());
    }

    #[test]
    fn warp_returns_to_the_spell_chooser_without_consuming_its_reply() {
        use crate::effects::{EffectCtx, summon_token_at};
        use crate::grid::Region;
        use crate::unit_magic::FinalZone;
        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Sorcerer"), spellbook: vec![], atlas: vec![], collection: vec![],
        };
        for player in 0..=1 {
            let other = 1 - player;
            let mut state = crate::engine::create_game_with_first([deck(), deck()], 42, player);
            state.phase = Phase::Main;
            state.turn = 5;
            for (sq, seat) in [(2, player), (17, other)] {
                state.sites[sq] = Some(crate::state::Site::played(card("Spire"), seat, sq as u8));
            }
            let ally = summon_token_at(&mut state, "Foot Soldier", player, 2, Region::Surface).unwrap();
            let enemy = summon_token_at(&mut state, "Foot Soldier", other, 17, Region::Surface).unwrap();
            let ctx = EffectCtx {
                source_card: card("Enduring Faith"), controller: other,
                source_unit: None, sq: 17, region: Region::Surface, target_unit: None, target_sq: None,
            };
            crate::catalog::enduring_faith::EnduringFaith::start::<false>(&mut state, ctx,
                FinalZone::spell(ctx.source_card, other), Default::default(), &mut Vec::new());
            let warp = card("Warp Spasm");
            crate::catalog::warp::start::<false>(&mut state, player, warp,
                FinalZone::spell(warp, player), Default::default(), &mut Vec::new());
            let parent = Action::ChooseUnit { unit_id: enemy };
            let child = Action::ChooseUnit { unit_id: ally };
            assert_eq!(Window::pending(&state), Some(Window::Warp));
            assert_eq!(state.action_seat(), player);
            assert_eq!(expand_actions_without_hooks(&state, player), [child]);
            assert!(expand_actions_without_hooks(&state, other).is_empty());
            assert!(apply_action_without_hooks(&mut state, other, parent).is_err());
            assert!(apply_action_without_hooks(&mut state, player, parent).is_err());
            apply_action_without_hooks(&mut state, player, child).unwrap();
            assert_eq!(Window::pending(&state), Some(Window::EnduringFaith));
            assert_eq!(state.action_seat(), other);
            assert_eq!(expand_actions_without_hooks(&state, other), [parent]);
            assert!(apply_action_without_hooks(&mut state, player, child).is_err());
            apply_action_without_hooks(&mut state, other, parent).unwrap();
            assert_eq!(Window::pending(&state), None);
        }
    }

    #[test]
    fn falling_star_returns_to_the_suspended_collection_seat() {
        use crate::collection::CollectionPrompt;
        use crate::state::{Aura, Site};
        let deck = || DeckSpec {
            avatar: card_by_name("Sorcerer").unwrap(),
            spellbook: vec![], atlas: vec![], collection: vec![],
        };
        for player in 0..=1 {
            let owner = 1 - player;
            let mut state = crate::engine::create_game_with_first([deck(), deck()], 42, player);
            state.phase = Phase::Main;
            state.turn = 5;
            state.sites[2] = Some(Site::played(card_by_name("Spire").unwrap(), player, 2));
            state.players[player as usize].hand = vec![card_by_name("Apprentice Wizard").unwrap()];
            let parent = CollectionPrompt::AllowRip { owner, artifact: state.alloc_id() };
            state.collection_prompt = Some(AccessPrompt::new(&mut state, parent));
            let aura = Aura {
                id: state.alloc_id(), card: card_by_name("Falling Star").unwrap(), sq_mask: 1 << 2,
                controller: player, owner: player, entered_turn: 1, entered_at: 0,
                border: None, mesmerism: None, animation: None, copied_from: None,
            };
            state.auras.push(aura);
            for _ in 0..3 {
                crate::turn::aura::age(&mut state, aura.id);
            }
            assert!(state.aura_expiry.is_some());
            let decline = Action::ChoosePlacement { placement: None };
            let reply = Action::RespondToRip { concede: false };
            assert!(expand_actions_without_hooks(&state, player).contains(&decline));
            assert!(expand_actions_without_hooks(&state, owner).is_empty());
            assert_eq!(state.action_seat(), player);
            assert_eq!(Window::pending(&state), Some(Window::AuraExpiry));
            assert!(apply_action_without_hooks(&mut state, owner, reply).is_err());
            assert!(apply_action_without_hooks(&mut state, player, reply).is_err());
            apply_action_without_hooks(&mut state, player, decline).unwrap();
            assert_eq!(state.action_seat(), owner);
            assert_eq!(Window::pending(&state), Some(Window::Collection));
            assert!(expand_actions_without_hooks(&state, owner).contains(&reply));
            assert!(expand_actions_without_hooks(&state, player).is_empty());
        }
    }

    #[test]
    fn nested_decision_priority_matches_lean() {
        use crate::effects::{EffectCtx, NoopRegistry};
        use crate::grid::Region;
        let deck = || DeckSpec {
            avatar: card_by_name("Deathspeaker").unwrap(),
            spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let cases = include_str!("../../verification/fixtures/priority.txt");
        assert_eq!(cases.lines().count(), 729);
        for line in cases.lines() {
            let mut fields = line.split_ascii_whitespace();
            let seats = fields.next().unwrap().as_bytes();
            let [search, cast, cemetery, collection, altar, offer] = std::array::from_fn(|i| seats[i] - b'0');
            let home = |seat| if seat == 0 { 2 } else { 17 };
            let mut state = crate::engine::create_game_with_first([deck(), deck()], 42, cast % 2);
            state.phase = Phase::Main;
            state.turn = 5;
            for (sq, site) in state.sites.iter_mut().enumerate() {
                *site = Some(crate::state::Site::played(
                    card_by_name("Spire").unwrap(), (sq >= 10) as u8, sq as u8,
                ));
            }
            // A real Genesis plus synthetic overlapping frames. Seat 2 means absent.
            if cast < 2 {
                state.players[1 - cast as usize].cemetery.push(card_by_name("Blink").unwrap());
                state.players[cast as usize].spellbook.push(card_by_name("Zap!").unwrap());
                state.players[cast as usize].hand = vec![card_by_name("Skeleton Mage").unwrap()];
                apply_action_without_hooks(&mut state, cast, Action::CastMinion {
                    hand_idx: 0, sq: home(cast), region: Region::Surface,
                }).unwrap();
            }
            if offer < 2 {
                let unit = state.players[offer as usize].avatar_unit_id;
                let prompt = Offering { player: offer, unit, to: 1 - offer };
                state.identity_control.prompt = Some(AccessPrompt::new(&mut state, prompt));
            }
            if altar < 2 {
                state.permanent_actions.prompt = Some(AccessPrompt::new(&mut state, Altar { player: altar }));
            }
            if collection < 2 {
                let prompt = crate::catalog::collection_access::CollectionPrompt::CollectionSpell {
                    player: collection, bearer: state.players[collection as usize].avatar_unit_id,
                    exceptional: false,
                };
                state.collection_access.prompt = Some(AccessPrompt::new(&mut state, prompt));
            }
            if cemetery < 2 {
                let prompt = crate::cemetery::CemeteryPrompt::BoneRabble {
                    player: cemetery, sq: home(cemetery), remaining: 1,
                };
                state.cemetery_prompt = Some(AccessPrompt::new(&mut state, prompt));
            }
            if search < 2 {
                state.players[search as usize].spellbook.push(card_by_name("Polar Bears").unwrap());
                let ctx = EffectCtx {
                    source_card: card_by_name("Common Sense").unwrap(), controller: search,
                    source_unit: None, sq: home(search), region: Region::Surface,
                    target_unit: None, target_sq: None,
                };
                crate::search::start::<false, _>(&mut state, ctx, crate::search::Filter::Ordinary,
                    None, &NoopRegistry, &mut Vec::new());
            }
            for step in fields {
                let seat = step.as_bytes()[1] - b'0';
                let decline = Action::ChooseEntity { entity_id: None };
                let (window, reply) = match step.as_bytes()[0] {
                    b'0' => (Window::Search, Action::ChooseCard { card: None }),
                    b'1' => (Window::BuriedMagic, Action::DeclineBuriedMagic),
                    b'2' => (Window::Catalog(CatalogRoute::Cemetery), Action::ChoosePlacement { placement: None }),
                    b'3' => (Window::Catalog(CatalogRoute::CollectionAccess), Action::DeclineCollectionCast),
                    b'4' => (Window::Catalog(CatalogRoute::PermanentActions), decline),
                    b'5' => (Window::Catalog(CatalogRoute::IdentityControl), decline),
                    _ => panic!("unknown decision in {line}"),
                };
                assert_eq!(Window::pending(&state), Some(window), "{line}");
                assert_eq!(state.action_seat(), seat, "{line}");
                assert!(expand_actions_without_hooks(&state, 1 - seat).is_empty(), "{line}");
                let offered = expand_actions_without_hooks(&state, seat);
                assert!(offered.contains(&reply), "{line}");
                let before = format!("{state:?}");
                assert!(apply_action_without_hooks(&mut state, 1 - seat, reply).is_err(), "{line}");
                assert_eq!(format!("{state:?}"), before, "wrong seat mutated {line}");
                for other in [
                    decline, Action::DeclineBuriedMagic, Action::ChooseCard { card: None },
                    Action::ChoosePlacement { placement: None }, Action::DeclineCollectionCast,
                ] {
                    if other != reply {
                        assert!(!offered.contains(&other), "{line}");
                        assert!(apply_action_without_hooks(&mut state, seat, other).is_err(), "{line}");
                        assert_eq!(format!("{state:?}"), before, "wrong reply mutated {line}");
                    }
                }
                apply_action_without_hooks(&mut state, seat, reply).unwrap();
            }
            assert!(!state.has_pending_response(), "{line}");
            assert!(state.buried_magic.is_empty(), "{line}");
        }
    }

    #[test]
    fn search_resolves_before_a_suspended_catalog_choice() {
        use crate::effects::{EffectCtx, NoopRegistry};
        let deck = || DeckSpec {
            avatar: card_by_name("Avatar of Earth").unwrap(),
            spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let mut state = create_game([deck(), deck()], 2);
        state.phase = Phase::Main;
        state.permanent_actions.prompt = Some(AccessPrompt::new(&mut state, Altar { player: 0 }));
        state.players[1].spellbook.push(card_by_name("Polar Bears").unwrap());
        let ctx = EffectCtx {
            source_card: card_by_name("Common Sense").unwrap(), controller: 1,
            source_unit: None, sq: 17, region: crate::grid::Region::Surface,
            target_unit: None, target_sq: None,
        };
        crate::search::start::<false, _>(&mut state, ctx, crate::search::Filter::Ordinary,
            None, &NoopRegistry, &mut Vec::new());

        let skip = Action::ChooseCard { card: None };
        assert_eq!(Window::pending(&state), Some(Window::Search));
        assert_eq!(state.action_seat(), 1);
        assert!(expand_actions_without_hooks(&state, 0).is_empty());
        assert!(expand_actions_without_hooks(&state, 1).contains(&skip));
        apply_action_without_hooks(&mut state, 1, skip).unwrap();
        assert!(state.pending_search.is_none());
        assert_eq!(state.action_seat(), 0);
        assert_eq!(Window::pending(&state), Some(Window::Catalog(CatalogRoute::PermanentActions)));
        apply_action_without_hooks(&mut state, 0, Action::ChooseEntity { entity_id: None }).unwrap();
        assert!(!state.has_pending_response());
    }

    #[test]
    fn cemetery_precedes_a_suspended_permanent_choice() {
        let deck = || DeckSpec {
            avatar: card_by_name("Avatar of Earth").unwrap(),
            spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let mut state = create_game([deck(), deck()], 2);
        state.phase = Phase::Main;
        state.permanent_actions.prompt = Some(AccessPrompt::new(&mut state, Altar { player: 0 }));
        let prompt = crate::cemetery::CemeteryPrompt::BoneRabble { player: 1, sq: 17, remaining: 1 };
        state.cemetery_prompt = Some(AccessPrompt::new(&mut state, prompt));

        assert_eq!(Window::pending(&state), Some(Window::Catalog(CatalogRoute::Cemetery)));
        let skip = Action::ChoosePlacement { placement: None };
        assert_eq!(state.action_seat(), 1);
        assert!(expand_actions_without_hooks(&state, 0).is_empty());
        assert_eq!(expand_actions_without_hooks(&state, 1), vec![skip]);
        apply_action_without_hooks(&mut state, 1, skip).unwrap();
        assert!(state.cemetery_prompt.is_none());
        assert_eq!(state.action_seat(), 0);
        assert_eq!(Window::pending(&state), Some(Window::Catalog(CatalogRoute::PermanentActions)));
        apply_action_without_hooks(&mut state, 0, Action::ChooseEntity { entity_id: None }).unwrap();
        assert!(!state.has_pending_response());
    }

    #[test]
    fn shared_action_belongs_to_the_first_prompt_only() {
        let deck = || DeckSpec {
            avatar: card_by_name("Avatar of Earth").unwrap(),
            spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let mut state = create_game([deck(), deck()], 2);
        state.phase = Phase::Main;
        let unit = state.players[1].avatar_unit_id;
        let offer = Offering { player: 1, unit, to: 0 };
        state.identity_control.prompt = Some(AccessPrompt::new(&mut state, offer));
        state.permanent_actions.prompt = Some(AccessPrompt::new(&mut state, Altar { player: 0 }));

        let decline = Action::ChooseEntity { entity_id: None };
        for (seat, route) in [(0, CatalogRoute::PermanentActions), (1, CatalogRoute::IdentityControl)] {
            assert_eq!(state.action_seat(), seat);
            assert_eq!(Window::pending(&state), Some(Window::Catalog(route)));
            assert!(expand_actions_without_hooks(&state, 1 - seat).is_empty());
            assert!(apply_action_without_hooks(&mut state, 1 - seat, decline).is_err());
            assert!(expand_actions_without_hooks(&state, seat).contains(&decline));
            apply_action_without_hooks(&mut state, seat, decline).unwrap();
        }
        assert!(state.catalog_decision().is_none());
    }

    #[cfg(feature = "ecs-replay")]
    #[test]
    fn catalog_window_preserves_flat_replay_tag() {
        let window = Window::Catalog(CatalogRoute::SiteTrigger);
        assert_eq!(serde_json::to_string(&window).unwrap(), r#"{"variant":"SiteTrigger"}"#);
    }
}
