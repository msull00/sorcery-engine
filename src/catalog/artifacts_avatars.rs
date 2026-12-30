//! Catalog implementations for Artifacts and Avatars.

use crate::actions::locations_within_two_steps;
use crate::artifact_activation::Relic;
use crate::cards::{CardDef, CardId, Elements, Keywords};
use crate::ecs::geometry;
use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, dispel_aura, remove_artifact_at};
use crate::effects::{EffectCtx, deal_damage_from_effect};
use crate::engine::{Action, draw_spellbook, Activation};
use crate::generated_cards::UNDEAD_MINION_TYPE;
use crate::generated_rule_permissions::{WeaponCost, WeaponTarget};
use crate::grid::{GRID_W, Loc, Region, adjacent_area, bit, nearby_mask};
use crate::state::{Artifact, GameState, PlayerId, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct MixBuff {
    pub unit_id: u16,
    pub elements_mask: u8,
    pub discount: u16,
    pub one_shot: bool,
    pub grant_spellcaster: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryBlockFilter {
    Evil,
    Airborne,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PermanentStaticRule {
    UndeadRowPrivileges,
    BlockEnemyGroundMovement,
    DisableFaeriesHere,
    BlockEntry { filter: EntryBlockFilter },
    RaiseNearbyDamageTo { minimum: i16 },
    DiscountFirstKnight { discount: u16 },
}

pub(crate) fn movement_bonus(state: &GameState, unit: &Unit) -> u8 {
    let mut bonus = 0u8;
    for artifact in state.active_bearer_artifacts(unit) {
        // Minion-only grants require carried equipment, excluding the unit's own animated form.
        if !unit.is_avatar && artifact.carried_by == Some(unit.id) {
            bonus = bonus.saturating_add(crate::generated_cards::bearer_steps(artifact.card));
        }
        if let Some(crate::sites::rules::ArtifactAbility::BearerMovementBonus { bonus: delta }) =
            artifact.card.artifact_ability()
            && delta > 0
        {
            bonus = bonus.saturating_add(delta as u8);
        }
    }
    bonus
}

pub(crate) fn permits_spell(caster: CardId, spell: &CardDef) -> bool {
    match caster.artifact_ability() {
        Some(crate::sites::rules::ArtifactAbility::NonFireSpellcaster) => {
            spell.elements.0 & Elements::FIRE == 0 && spell.thresholds.fire == 0
        }
        _ => true,
    }
}

pub(crate) fn has_cold_iron_rod(state: &GameState) -> bool {
    state
        .artifacts
        .iter()
        .any(|artifact| artifact.card.permanent_static_rule() == Some(PermanentStaticRule::DisableFaeriesHere))
}

pub(crate) fn artifact_disables_unit(state: &GameState, unit: &Unit) -> bool {
    if unit.is_avatar {
        return false;
    }
    if state.belongs_to(unit, crate::generated_cards::FAERIE_MINION_TYPE) {
        let has_rod = state.artifacts.iter().any(|rod| {
            rod.card.permanent_static_rule() == Some(PermanentStaticRule::DisableFaeriesHere)
                && !state.artifact_silenced_by_acid_rain(rod)
                && geometry::locations(state, unit)
                    .any(|at| at.sq == rod.sq && at.region == rod.region)
        });
        if has_rod {
            return true;
        }
    }
    false
}

pub(crate) fn cannot_be_disabled(unit: &Unit) -> bool {
    (unit.card.artifact_ability() == Some(crate::sites::rules::ArtifactAbility::ImmuneToDisableAndForcedMove)
        && !unit.silenced)
        || crate::catalog::minion_genesis::cannot_be_disabled(unit)
        || unit.extra_keywords.has(crate::cards::Keywords::CANNOT_BE_DISABLED)
}

pub(crate) fn protected_from_forced_move(unit: &Unit) -> bool {
    unit.card.artifact_ability() == Some(crate::sites::rules::ArtifactAbility::ImmuneToDisableAndForcedMove)
        && !unit.silenced
}

fn entry_blockers(
    state: &GameState,
    airborne: bool,
    evil: impl Fn() -> bool,
) -> impl Iterator<Item = &Artifact> {
    state.artifacts.iter().filter(move |artifact| {
        match artifact.card.permanent_static_rule() {
            Some(PermanentStaticRule::BlockEntry { filter: EntryBlockFilter::Airborne }) => {
                airborne && !state.artifact_silenced_by_acid_rain(artifact)
            }
            Some(PermanentStaticRule::BlockEntry { filter: EntryBlockFilter::Evil }) => {
                evil() && !state.artifact_silenced_by_acid_rain(artifact)
            }
            _ => false,
        }
    })
}

/// `summoner` matters because Corruptor adds types to its player's cards everywhere.
pub(crate) fn artifact_summon_bans(state: &GameState, summoner: Option<PlayerId>, card: CardId, region: Region) -> u32 {
    let airborne = card.def().keywords.has(Keywords::AIRBORNE);
    entry_blockers(state, airborne, || summoner.map_or_else(|| state.intrinsically_evil_card(card), |player| state.evil_in_hand(player, card)))
        .filter(|artifact| artifact.region == region)
        .fold(0, |mask, artifact| mask | bit(artifact.sq))
}

pub(crate) fn filter_reachability(state: &GameState, unit: &Unit, keywords: Keywords, masks: &mut [u32; 4]) {
    if state.artifacts.is_empty() { return; }
    let controller = unit.before_conditional_control();

    // Bailey: Enemies can't move to here on the ground.
    if unit.region == Region::Surface && !keywords.has(Keywords::AIRBORNE) {
        for bailey in state.artifacts.iter().filter(|a| {
            a.card.permanent_static_rule() == Some(PermanentStaticRule::BlockEnemyGroundMovement)
                && !state.artifact_silenced_by_acid_rain(a)
        }) {
            if bailey.region == Region::Surface
                && state.artifact_controller(bailey) != Some(controller)
            {
                masks[Region::Surface as usize] &= !bit(bailey.sq);
            }
        }
    }

    if !unit.is_avatar {
        for blocker in entry_blockers(state, keywords.has(Keywords::AIRBORNE), || {
            state.treats_as_evil(unit, controller)
        }) {
            masks[blocker.region as usize] &= !bit(blocker.sq);
        }
    }
}

pub(crate) fn undead_in_arcade_row(state: &GameState, unit: &Unit) -> bool {
    state.artifacts.iter().any(|arcade| {
        arcade.card.permanent_static_rule() == Some(PermanentStaticRule::UndeadRowPrivileges)
            && !state.artifact_silenced_by_acid_rain(arcade)
            && {
                let row = arcade.sq / GRID_W as u8;
                geometry::locations(state, unit).any(|at| at.sq / GRID_W as u8 == row)
            }
    }) && state.belongs_to(unit, UNDEAD_MINION_TYPE)
}

pub(crate) fn step_is_free(state: &GameState, unit: &Unit, from: Loc, to: Loc) -> bool {
    if crate::catalog::site_triggers::updraft_ridge_step_is_free(state, unit, from, to)
        || crate::catalog::minion_restrictions::own_step_is_free(state, unit, from, to)
    {
        return true;
    }
    let row = from.sq / GRID_W as u8;
    row == to.sq / GRID_W as u8
        && state.artifacts.iter().any(|a| {
            a.card.permanent_static_rule() == Some(PermanentStaticRule::UndeadRowPrivileges)
                && !state.artifact_silenced_by_acid_rain(a)
                && a.sq / GRID_W as u8 == row
        })
        && state.belongs_to(unit, UNDEAD_MINION_TYPE)
}

pub(crate) fn templar_discount(state: &GameState, player: PlayerId, card: &CardDef) -> u16 {
    if !crate::cards::CardId(card.id).is_knight_sir_or_dame() {
        return 0;
    }
    if state.templar_discount_used_turn[usize::from(player)] == Some(state.turn) {
        return 0;
    }
    state.avatar_of(player).map_or(0, |avatar| {
        if avatar.silenced || avatar.is_disabled() {
            return 0;
        }
        crate::abilities_layer::cards(state, avatar).into_iter()
            .find_map(|card| match card.permanent_static_rule() {
                Some(PermanentStaticRule::DiscountFirstKnight { discount }) => Some(discount),
                _ => None,
            }).unwrap_or(0)
    })
}

pub(crate) fn panpipes_minimum_damage(state: &GameState, unit: &Unit) -> Option<i16> {
    let wrap = state.edges_connected();
    state
        .artifacts
        .iter()
        .filter(|pipes| !state.artifact_silenced_by_acid_rain(pipes))
        .filter_map(|pipes| match pipes.card.permanent_static_rule() {
            Some(PermanentStaticRule::RaiseNearbyDamageTo { minimum })
                if geometry::overlaps_area(
                    state,
                    unit,
                    Loc {
                        sq: pipes.sq,
                        region: pipes.region,
                    },
                    nearby_mask(pipes.sq, wrap),
                ) =>
            {
                Some(minimum)
            }
            _ => None,
        })
        .max()
}

pub(crate) fn panpipes_active_near(state: &GameState, unit: &Unit) -> bool {
    panpipes_minimum_damage(state, unit).is_some()
}

/// Doubling damage changes the damage, not the bearer, so protection from artifacts doesn't stop it.
pub(crate) fn grim_guisarme_count(state: &GameState, unit: &Unit) -> u32 {
    state
        .borne_artifacts(unit)
        .filter(|a| {
            a.card.artifact_ability() == Some(crate::sites::rules::ArtifactAbility::DoubleUnitStrikeDamage)
        })
        .count() as u32
}

/// The splash is damage by the sword (its FAQ), so it doesn't modify a bearer protected from artifacts.
pub(crate) fn splash_sources(state: &GameState, unit: &Unit) -> smallvec::SmallVec<[CardId; 2]> {
    state.borne_artifacts(unit)
        .filter(|a| a.card.artifact_ability() == Some(crate::sites::rules::ArtifactAbility::SplashPowerWeapon))
        .map(|a| a.card)
        .collect()
}

pub(crate) fn attack_draw(state:&GameState,unit:&Unit)->Option<(CardId,usize,bool)>{
    if unit.silenced || unit.is_disabled(){return None}
    crate::abilities_layer::cards(state,unit).into_iter().find_map(|c| match c.attack_kill()? {
        crate::generated_rule_permissions::AttackKill::DrawSpells {count,optional}=>Some((c,count,optional)),
        _=>None,
    })
}
pub(crate) fn untap_on_kill(state:&GameState,unit:&Unit,enemy:bool)->bool{
    state.active_equipment(unit.id).any(|a|matches!(a.card.attack_kill(),Some(crate::generated_rule_permissions::AttackKill::UntapBearer {enemy_only}) if !enemy_only || enemy))
}
pub(crate) fn tracks_attack_kill(state: &GameState, unit: &Unit) -> bool {
    attack_draw(state,unit).is_some() || untap_on_kill(state,unit,true)
}

pub(crate) fn adjust_strike_damage(state: &GameState, source: &Unit, target: &Unit, amount: i16) -> i16 {
    // Smoldering Hollow comes first, before what the opponent changes (Codex, Modifying Damage).
    // It raises even a strike for 0 (its FAQ).
    let mut amount = amount.max(0).saturating_add(super::site_modifiers::smoldering_hollow_bonus(state, target.id));
    if let Some(min) = panpipes_minimum_damage(state, source)
        && amount < min
    {
        amount = min;
    }
    let guisarmes = grim_guisarme_count(state, source).saturating_add(grim_guisarme_count(state, target));
    if guisarmes > 0 && amount > 0 {
        let factor = 1i16.checked_shl(guisarmes).unwrap_or(i16::MAX);
        amount = amount.saturating_mul(factor);
    }
    amount
}

pub(crate) fn mix_grants_spellcaster(state: &GameState, unit: &Unit) -> bool {
    state
        .mix_buffs
        .iter()
        .any(|b| b.unit_id == unit.id && b.grant_spellcaster)
}

pub(crate) fn mix_discount(state: &GameState, caster: Option<&Unit>, card: &CardDef) -> u16 {
    let Some(unit) = caster else { return 0 };
    state
        .mix_buffs
        .iter()
        .filter(|b| b.unit_id == unit.id && b.discount > 0 && (b.elements_mask & card.elements.0 != 0))
        .map(|b| b.discount)
        .sum()
}

pub(crate) fn mix_ignores_threshold(state: &GameState, caster_id: u16, card: &CardDef) -> bool {
    state.mix_buffs.iter().any(|b| {
        b.unit_id == caster_id
            && (b.elements_mask == 0xFF || (b.elements_mask & card.elements.0 != 0))
    })
}

/// Hand scan prefilter only. Each declaration must still check the selected caster.
pub(crate) fn player_has_any_mix_threshold_bypass(state: &GameState, player: PlayerId, card: &CardDef) -> bool {
    state.mix_buffs.iter().any(|b| {
        (b.elements_mask == 0xFF || (b.elements_mask & card.elements.0 != 0))
            && state.unit_index(b.unit_id).is_some_and(|i| state.units[i].controller == player)
    })
}

pub(crate) fn consume_mix_buffs(state: &mut GameState, caster: Option<usize>, card: &CardDef) {
    let Some(idx) = caster else { return };
    let unit_id = state.units[idx].id;
    let elems = card.elements.0;
    state
        .mix_buffs
        .retain(|b| !(b.unit_id == unit_id && b.one_shot && (b.elements_mask & elems != 0)));
}

pub(crate) fn can_tap_unit(state: &GameState, unit: &Unit) -> bool {
    !unit.tapped
        && !unit.is_disabled()
        && (unit.is_avatar
            || unit.entered_turn != state.turn
            || state.unit_keywords(unit).has(Keywords::CHARGE))
}

pub(crate) fn artifact_used_this_turn(state: &GameState, artifact_id: u16) -> bool {
    state.artifact_used_turn.contains(&(artifact_id, state.turn))
}

fn adjacent_structures(state: &GameState, at: Loc) -> impl Iterator<Item = u16> + '_ {
    let adjacent = adjacent_area(at.sq, state.edges_connected());
    let walls = state.auras.iter()
        .filter(move |a| a.card.wall_rule().is_some() && a.sq_mask & adjacent != 0)
        .map(|a| a.id);
    let monuments = state.artifacts.iter()
        .filter(move |a| a.card.def().is_monument && a.region == at.region && bit(a.sq) & adjacent != 0)
        .map(|a| a.id);
    walls.chain(monuments)
}

// Targets depend on the artifact and its bearer, never on which helper taps.
// Enumerate targets once, preserving their order for every eligible helper.
fn helper_choices(
    source: u16,
    mut helpers: impl Iterator<Item = u16>,
    mut targets: impl Iterator<Item = u16>,
    selected: Option<Activation>,
    mut emit: impl FnMut(Action),
) {
    if let Some(choice) = selected {
        if let Activation::WithUnit { unit_id, target_id } = choice
            && helpers.any(|id| id == unit_id)
            && targets.any(|id| id == target_id)
        {
            emit(Action::activate(source, choice));
        }
        return;
    }
    let Some(first) = helpers.next() else { return };
    let mut offer = |unit_id, target_id| {
        emit(Action::activate(source, Activation::WithUnit { unit_id, target_id }));
    };
    let Some(second) = helpers.next() else {
        for target in targets {
            offer(first, target);
        }
        return;
    };
    let ids: smallvec::SmallVec<[u16; crate::state::UNIT_CAPACITY]> = targets.collect();
    for helper in [first, second].into_iter().chain(helpers) {
        for &target in &ids {
            offer(helper, target);
        }
    }
}

pub(crate) fn offer_artifact_abilities(
    state: &GameState,
    player: PlayerId,
    artifact: &Artifact,
    rule: Relic,
    selected: Option<Activation>,
    mut emit: impl FnMut(Action),
) {
    if rule == Relic::ManaOrBanish {
        if state.artifact_controller(artifact) == Some(player) {
            emit(Action::ActivateAbility {
                source_id: artifact.id,
                ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
            });
            let any_grave = (0..2u8).any(|owner| {
                !crate::catalog::site_triggers::cemetery_protected_from_opponent(state, owner, player)
                    && !state.players[usize::from(owner)].cemetery.is_empty()
            });
            if any_grave {
                emit(Action::ActivateAbility {
                    source_id: artifact.id,
                    ability: Activation::Printed { slot: 1, target_sq: None, target_unit: None },
                });
            }
        }
        return;
    }

    if rule == Relic::DestroyStructure {
        let here = Loc { sq: artifact.sq, region: artifact.region };
        let helpers = state.units.iter().filter(|u| {
            u.controller == player && can_tap_unit(state, u) && geometry::occupies(state, u, here)
        }).map(|u| u.id);
        helper_choices(artifact.id, helpers, adjacent_structures(state, here), selected, emit);
        return;
    }

    let Some(bearer_id) = artifact.carried_by else {
        return;
    };
    let Some(bearer) = state.unit_index(bearer_id).map(|i| &state.units[i]) else {
        return;
    };
    if bearer.controller != player || bearer.is_disabled() {
        return;
    }

    match rule {
        Relic::Weapon(weapon) => {
            let here = Loc { sq: artifact.sq, region: artifact.region };
            let area = match weapon.target {
                WeaponTarget::AdjacentMinion => adjacent_area(here.sq, state.edges_connected()),
                WeaponTarget::UnitWithinTwoSteps => locations_within_two_steps(state, here),
            };
            let targets = state.units.iter().filter(|target| {
                !(weapon.target == WeaponTarget::AdjacentMinion && target.is_avatar)
                    && geometry::overlaps_area(state, target, here, area)
                    && state.can_see_unit(bearer, target)
                    && !target.protected_from_card(artifact.card)
            }).map(|target| target.id);
            match weapon.cost {
                WeaponCost::OnceOnYourTurn => {
                    if state.active_player == player && !artifact_used_this_turn(state, artifact.id) {
                        for target_id in targets {
                            emit(Action::activate(artifact.id, Activation::Printed {
                                slot: 0, target_sq: None, target_unit: Some(target_id),
                            }));
                        }
                    }
                }
                WeaponCost::TapBearerAndAlly => {
                    if can_tap_unit(state, bearer) {
                        let helpers = state.units.iter().filter(|ally| {
                            ally.id != bearer.id && ally.controller == player
                                && can_tap_unit(state, ally) && geometry::occupies(state, ally, here)
                        }).map(|ally| ally.id);
                        helper_choices(artifact.id, helpers, targets, selected, emit);
                    }
                }
            }
        }
        Relic::DrawAndTakeDamage => {
            if can_tap_unit(state, bearer) {
                emit(Action::ActivateAbility {
                    source_id: artifact.id,
                    ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
                });
            }
        }
        Relic::Discount { .. } | Relic::GrantSpellcaster => {
            emit(Action::ActivateAbility {
                source_id: artifact.id,
                ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
            });
        }
        _ => {}
    }
}

pub(crate) fn activate_artifact_ability(
    state: &mut GameState,
    player: PlayerId,
    slot: usize,
    rule: Relic,
    action: Action,
) -> Result<(), &'static str> {
    let Action::ActivateAbility { ability, .. } = action else { return Err("missing activation") };
    let artifact = state.artifacts[slot];
    match rule {
        Relic::ManaOrBanish => {
            if matches!(ability, Activation::Printed { slot: 1, .. }) {
                crate::catalog::site_triggers::start_ferryman_banish(state, player, slot)?;
            } else {
                remove_artifact_at(
                    state,
                    slot,
                    ArtifactDestination::Banished,
                    ArtifactOrder::KeepOrder,
                )
                .map_err(|_| "failed to banish Ferryman's Coin")?;
                state.gain_mana(player, 1);
            }
        }
        Relic::DestroyStructure => {
            let Activation::WithUnit { unit_id, target_id } = ability else { return Err("missing structure") };
            let ui = state.unit_index(unit_id).ok_or("missing unit")?;
            state.units[ui].tapped = true;
            state.units[ui].interact();
            if let Some(index) = state.auras.iter().position(|a| a.id == target_id) {
                dispel_aura(state, index).map_err(|_| "unable to remove wall")?;
            } else {
                let index = state.artifacts.iter().position(|a| a.id == target_id)
                    .ok_or("missing monument")?;
                remove_artifact_at(state, index, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder)
                    .map_err(|_| "unable to remove monument")?;
            }
        }
        Relic::Weapon(weapon) => {
            let bearer_id = artifact.carried_by.ok_or("missing bearer")?;
            let target_id = match (weapon.cost, ability) {
                (WeaponCost::OnceOnYourTurn, Activation::Printed { target_unit: Some(id), .. }) => {
                    state.artifact_used_turn.push((artifact.id, state.turn));
                    id
                }
                (WeaponCost::TapBearerAndAlly, Activation::WithUnit { unit_id, target_id }) => {
                    for id in [bearer_id, unit_id] {
                        let i = state.unit_index(id).ok_or("missing crew")?;
                        state.units[i].tapped = true;
                        state.units[i].interact();
                    }
                    target_id
                }
                _ => return Err("invalid weapon cost"),
            };
            let i = state.unit_index(target_id).ok_or("missing target")?;
            if crate::effects::unit_ward_blocks(&mut state.units[i], player) {
                return Ok(());
            }
            let ctx = EffectCtx {
                source_card: artifact.card,
                source_unit: Some(bearer_id),
                controller: player,
                sq: artifact.sq,
                region: artifact.region,
                target_unit: Some(target_id),
                target_sq: None,
            };
            deal_damage_from_effect(state, &ctx, [(target_id, weapon.damage)]);
        }
        Relic::DrawAndTakeDamage => {
            let bearer_id = artifact.carried_by.ok_or("missing bearer")?;
            let bi = state.unit_index(bearer_id).ok_or("missing bearer")?;
            state.units[bi].tapped = true;
            state.units[bi].interact();
            let cost = state.players[usize::from(player)]
                .spellbook
                .last()
                .and_then(|c| c.def().cost)
                .unwrap_or(0) as i16;
            draw_spellbook(state, player, 1);
            if cost > 0 {
                let ctx = EffectCtx {
                    source_card: artifact.card,
                    source_unit: Some(bearer_id),
                    controller: player,
                    sq: artifact.sq,
                    region: artifact.region,
                    target_unit: Some(bearer_id),
                    target_sq: None,
                };
                deal_damage_from_effect(state, &ctx, [(bearer_id, cost)]);
            }
        }
        Relic::Discount { .. } | Relic::GrantSpellcaster => {
            let bearer_id = artifact.carried_by.ok_or("missing bearer")?;
            remove_artifact_at(
                state,
                slot,
                ArtifactDestination::Cemetery,
                ArtifactOrder::KeepOrder,
            )
            .map_err(|_| "failed to sacrifice artifact")?;
            let buff = match rule {
                Relic::Discount { elements, amount } => MixBuff {
                    unit_id: bearer_id,
                    elements_mask: elements,
                    discount: amount,
                    one_shot: true,
                    grant_spellcaster: false,
                },
                Relic::GrantSpellcaster => {
                    draw_spellbook(state, player, 1);
                    MixBuff {
                        unit_id: bearer_id,
                        elements_mask: 0xFF,
                        discount: 0,
                        one_shot: false,
                        grant_spellcaster: true,
                    }
                }
                _ => unreachable!(),
            };
            state.mix_buffs.push(buff);
        }
    }
    Ok(())
}

#[test]
fn every_printed_monument_is_a_targetable_artifact() {
    for card in crate::generated_cards::CARDS.iter().filter(|card| card.is_monument) {
        assert_eq!(card.card_type, crate::cards::CardType::Artifact, "{}", card.name);
    }
}
