//! Resolve precedence over legal bindings of the same declaration.
//! Keep caster, source, origin and unrelated abilities independent.
use crate::{
    cards::{CardId, CardType},
    ecs::{geometry, interrupt::{CatalogRoute, Window}},
    engine::{Action, Activation, CastDeclaration, CastTarget, CostChoice, DisplaceTarget, SiteTarget, SwapTarget},
    grid::{Loc, Region, bit},
    state::{GameState, PlayerId},
};
use smallvec::{SmallVec, smallvec};

/// What a choice points at: a square, an entity, or an entity at a square.
type Target = (Option<u8>, Option<u16>);
type Targets = SmallVec<[Target; 2]>;

const ORIGIN: Loc = Loc { sq: 0, region: Region::Surface };

/// Split a choice into everything except its targets, and the targets.
fn binding(mut action: Action) -> Option<(Action, Targets)> {
    use Action::*;
    let one: Target = match &mut action {
        CastMagic { target_sq, target_unit, .. }
        | SpringTrap { target_sq, target_unit, .. }
        | ActivateAbility { ability: Activation::Printed { target_sq, target_unit, .. }, .. } => {
            (target_sq.take(), target_unit.take())
        }
        ActivateAbility { ability: Activation::DiscardAt { sq, .. } | Activation::LaunchAt { sq, .. }, .. } => {
            (Some(std::mem::take(sq)), None)
        }
        ActivateAbility { ability: Activation::BanishAt { at, .. }, .. } | SpringTrapAt { target: at, .. } => {
            (Some(std::mem::replace(at, ORIGIN).sq), None)
        }
        ActivateAbility { ability: Activation::UnitAt { unit_id, at }, .. }
        | Constrict { target_id: unit_id, at, .. } => {
            (Some(std::mem::replace(at, ORIGIN).sq), Some(std::mem::take(unit_id)))
        }
        ActivateAbility {
            ability: Activation::ThrowArtifact { target_id: id, .. }
                | Activation::WithUnit { target_id: id, .. }
                | Activation::ApplyPenalty { target_id: id, .. }
                | Activation::PullUnit { unit_id: id },
            ..
        }
        | CastCarriedArtifact { unit_id: id, .. }
        | ActivateSite { target: SiteTarget::Unit(id), .. }
        | OrderStartTargetedTrigger { target_id: id, .. }
        | HideArtifact { artifact_id: id }
        | ChooseUnit { unit_id: id } => (None, Some(std::mem::take(id))),
        ChooseEntity { entity_id: id } | ChooseTarget { target_id: id } | AnimateAura { aura_id: id } => (None, id.take()),
        ChooseGenesisTarget { id, at } => {
            let at = at.take();
            let id = id.take();
            (at.filter(|_| id.is_none()).map(|at| at.sq), id)
        }
        ChooseSiteGenesisTarget { target_sq: sq, .. } => (Some(std::mem::take(sq)), None),
        ChooseDestination { dest } => (Some(std::mem::replace(dest, ORIGIN).sq), None),
        CastSiteMagic { target_sq: sq, .. } | CastPlunderedSiteMagic { target_sq: sq, .. } | ChooseSquare { sq } => {
            (sq.take(), None)
        }
        CastSpell { target, .. }
        | CastSpellFrom { target, .. }
        | CastBuriedMagic { target, .. }
        | CastCopiedMagic { target, .. }
        | ChooseCast { declaration: CastDeclaration::New { target, .. } } => match target {
            CastTarget::Magic { target_sq, target_unit } => (target_sq.take(), target_unit.take()),
            CastTarget::CarriedArtifact { unit_id } => (None, Some(std::mem::take(unit_id))),
            CastTarget::Displace(t) => match std::mem::replace(t, DisplaceTarget::Artifact(0)) {
                DisplaceTarget::Artifact(id) | DisplaceTarget::Aura(id) => (None, Some(id)),
                DisplaceTarget::Minion { unit_id, at } => (Some(at.sq), Some(unit_id)),
            },
            CastTarget::Swap { first, second } => {
                let both = [first, second].into_iter().map(|t| match std::mem::replace(t, SwapTarget::Artifact(0)) {
                    SwapTarget::Artifact(id) => (None, Some(id)),
                    SwapTarget::Minion { unit_id, at, .. } | SwapTarget::RotatedMinion { unit_id, at, .. } => {
                        (Some(at.sq), Some(unit_id))
                    }
                }).collect();
                return Some((action, both));
            }
            _ => return None,
        },
        _ => return None,
    };
    (one != (None, None)).then(|| (action, smallvec![one]))
}

/// Codex, Target: only the word "target" makes a choice a target. A cost, an ally that acts, a step
/// and a place to summon are choices too, but the card doesn't say "target" for them.
fn targets(s: &GameState, player: PlayerId, action: Action, borrowed: Option<(u16, CardId)>) -> bool {
    use Action::*;
    let card = match action {
        ActivateAbility { source_id, .. } | Constrict { source_id, .. } => borrowed
            .filter(|&(unit, _)| unit == source_id)
            .map(|(_, card)| card)
            .or_else(|| unit_card(s, source_id))
            .or_else(|| s.artifacts.iter().find(|a| a.id == source_id).map(|a| a.card)),
        OrderStartTargetedTrigger { source_id, .. } => unit_card(s, source_id),
        SpringTrap { sq, .. } | SpringTrapAt { sq, .. } | ActivateSite { sq, .. }
        | ChooseSiteGenesisTarget { source_sq: sq, .. } => s.sites.get(usize::from(sq)).copied().flatten()
            .map(|site| site.face_down.unwrap_or(site.card)),
        // Iron Shackles targets only when it's conjured to an enemy.
        CastCarriedArtifact { unit_id, .. } | CastSpell { target: CastTarget::CarriedArtifact { unit_id }, .. }
            if s.unit_index(unit_id).is_none_or(|i| s.units[i].controller == player) => None,
        CastCopiedMagic { index, .. } => s.archimago.as_ref()
            .and_then(|copy| copy.copies(player)?.get(usize::from(index)).copied()),
        ChooseCast { .. } => match Window::pending(s) {
            Some(Window::CastReaction) => s.cast_reactions.as_ref().and_then(|cast| cast.copied_card()),
            _ => s.chaoswish.as_ref().and_then(|wish| wish.revealed()),
        },
        // Only Enchantress and Frisky Red Squirrel ask for these, and both print "target".
        AnimateAura { .. } | HideArtifact { .. } => return true,
        ChooseEntity { .. } | ChooseTarget { .. } | ChooseGenesisTarget { .. } | ChooseUnit { .. }
        | ChooseSquare { .. } | ChooseDestination { .. } => return prompt_targets(s, player, action),
        _ => crate::engine::offered_spell(s, player, action),
    };
    card.is_some_and(CardId::targets)
}

fn unit_card(s: &GameState, id: u16) -> Option<CardId> {
    s.unit_index(id).map(|i| s.units[i].card)
}

/// Whether the open prompt asks for the target its card prints, not for another choice of that card.
fn prompt_targets(s: &GameState, player: PlayerId, reply: Action) -> bool {
    use CatalogRoute::*;
    let window = Window::pending(s);
    let card = match window {
        Some(Window::CastDeclaration) => return crate::casting::costs::declares_target(s, player, reply),
        Some(Window::GenesisStealth) => s.stealth_genesis.as_ref().map(|prompt| prompt.source()),
        // Quarrelsome Kobolds "strike themselves or another target".
        Some(Window::MinionEntry) if s.minion_entry.prompt.as_ref().is_some_and(|prompt| prompt.strikes_itself(reply)) => None,
        Some(Window::Catalog(SpellSequences)) => s.spell_sequences.targeting_card(),
        Some(Window::Catalog(MinionFlights)) => s.minion_flights.prompt.as_ref()
            .and_then(|prompt| unit_card(s, prompt.payload().targeting_unit()?)),
        Some(Window::Catalog(MinionTurnChoices)) => s.minion_turn_choices.prompt.as_ref()
            .and_then(|prompt| unit_card(s, prompt.payload().targeting_unit()?)),
        Some(Window::Catalog(BorrowedAbilities)) => s.borrowed_abilities.prompt.as_ref()
            .and_then(|prompt| unit_card(s, prompt.payload().targeting_unit()?)),
        Some(Window::Catalog(SiteTrigger)) => {
            return s.site_triggers.prompt.as_ref().is_some_and(|prompt| prompt.payload().asks_target());
        }
        // A Magic spell declares its targets as it's cast. Later choices are its effects.
        _ => s.pending_choice_source(player.try_into().expect("a seat"), reply)
            .filter(|card| card.def().card_type != CardType::Magic || window == Some(Window::Recipient)),
    };
    card.is_some_and(CardId::targets)
}

/// The rest of the declaration and its targets, when the printed text calls them targets.
fn declaration(
    s: &GameState, player: PlayerId, action: Action, borrowed: Option<(u16, CardId)>,
) -> Option<(Action, Targets)> {
    if action == (Action::ChooseCost { choice: CostChoice::Finish }) && crate::casting::costs::extends_chain(s) {
        return Some((Action::ChooseUnit { unit_id: 0 }, SmallVec::new()));
    }
    binding(action).filter(|_| targets(s, player, action, borrowed))
}

fn sources(s: &GameState) -> impl Iterator<Item = (u16,u8,[u8;3])> + '_ {
    s.artifact_sources()
        .filter_map(|a|{
            let crate::generated_rule_permissions::Interaction::TargetPriority{source,site,occupant}=a.card.interaction()? else{return None};
            (!s.artifact_silenced_by_acid_rain(&a)).then_some((a.id,a.sq,[source,site,occupant]))
        })
}
pub(crate) fn applies(s: &GameState, player: PlayerId, a: Action) -> bool {
    sources(s).next().is_some() && declaration(s, player, a, None).is_some()
}
pub(crate) fn filter(s: &GameState, player: PlayerId, actions: &mut Vec<Action>) {
    filter_as(s, player, actions, None);
}

/// `borrowed` names a unit that uses these abilities of another card.
pub(crate) fn filter_as(
    s: &GameState, player: PlayerId, actions: &mut Vec<Action>, borrowed: Option<(u16, CardId)>,
) {
    filter_by(s, actions, |a| declaration(s, player, a, borrowed));
}

/// A declaration collected before its prompt opens already identifies the targets.
pub(crate) fn filter_targets(s: &GameState, actions: &mut Vec<Action>) {
    filter_by(s, actions, binding);
}

fn filter_by(
    s: &GameState, actions: &mut Vec<Action>, identify: impl Fn(Action) -> Option<(Action, Targets)>,
) {
    let live: SmallVec<[_; 2]> = sources(s).collect();
    if live.is_empty() {
        return;
    }
    let level = |(sq, id): Target| live.iter().map(|&(oak, site, [object, location, occupant])| {
        if id == Some(oak) {
            object
        } else if id.is_none() && sq == Some(site) {
            location
        } else if id.is_some_and(|id| {
            s.unit_index(id)
                .is_some_and(|i| geometry::occupied_squares(&s.units[i]) & bit(site) != 0)
                || s.artifacts.iter().any(|a| a.id == id && a.sq == site)
                || s.auras.iter().any(|a| a.id == id && a.sq_mask & bit(site) != 0)
        }) {
            occupant
        } else {
            0
        }
    }).max().unwrap_or(0);
    // The target with the higher precedence counts first, and then the other one.
    let ranked: Vec<Option<(Action, [u8; 2])>> = actions.iter().map(|&a| {
        let (key, targets) = identify(a)?;
        let mut levels = [0; 2];
        for (slot, &target) in levels.iter_mut().zip(&targets) { *slot = level(target); }
        levels.sort_unstable_by(|a, b| b.cmp(a));
        Some((key, levels))
    }).collect();
    let mut best: Vec<(Action, [u8; 2])> = vec![];
    for &(key, levels) in ranked.iter().flatten() {
        if let Some((_, old)) = best.iter_mut().find(|(k, _)| *k == key) {
            *old = (*old).max(levels)
        } else {
            best.push((key, levels))
        }
    }
    let mut ranked = ranked.iter();
    actions.retain(|_| {
        ranked.next().expect("one rank for each action")
            .is_none_or(|(key, levels)| !best.iter().any(|&(k, m)| k == key && m > levels))
    });
}
