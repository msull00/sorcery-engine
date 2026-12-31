use crate::cards::{CardId, CardType};
use crate::game::ActionError;
use crate::effects::{EffectCtx, ScriptRegistry, TraceHit};
use crate::engine::{Action, CastSource, CastTarget};
use crate::grid::{Loc, NUM_SQUARES, Region, bit};
use crate::state::{GameState, PlayerId};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct SiteCaster {
    pub(crate) sq: u8,
    card: CardId,
    entered_at: u32,
}
impl SiteCaster {
    pub(crate) fn still_present(self, state: &GameState, player: PlayerId) -> bool {
        state
            .sites
            .get(self.sq as usize)
            .and_then(|site| *site)
            .is_some_and(|site| {
                !site.is_rubble
                    && site.controller == player
                    && site.card == self.card
                    && site.entered_at == self.entered_at
            })
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct SiteSpellcasterGrant {
    pub(crate) source: crate::ecs::site_genesis::Occurrence,
    pub(crate) turn: u16,
    pub(crate) next_magic_discount: u8,
}

pub(crate) fn grant_turn_spellcaster(state: &mut GameState, site: crate::state::Site, discount: u8) {
    let turn = state.turn;
    state.site_spellcasters.retain(|grant| grant.turn == turn);
    state.site_spellcasters.push(SiteSpellcasterGrant {
        source: site.into(),
        turn,
        next_magic_discount: discount,
    });
}

fn active_site(state: &GameState, sq: u8) -> Option<crate::state::Site> {
    let site = state.sites.get(sq as usize).copied().flatten()?;
    if site.is_rubble
        || site.silenced
        || state.site_is_silenced(sq)
        || crate::courts::site_is_disabled(state, &site)
    {
        return None;
    }
    Some(site)
}

pub(crate) fn next_magic_discount(state: &GameState, sq: u8) -> u16 {
    let Some(site) = active_site(state, sq) else {
        return 0;
    };
    state
        .site_spellcasters
        .iter()
        .find(|grant| {
            grant.turn == state.turn
                && grant.next_magic_discount > 0
                && grant.source.find(state).is_some_and(|found| found.sq == site.sq)
        })
        .map_or(0, |grant| u16::from(grant.next_magic_discount))
}

fn consume_discount(state: &mut GameState, sq: u8) {
    let turn = state.turn;
    for index in 0..state.site_spellcasters.len() {
        let grant = state.site_spellcasters[index];
        if grant.turn == turn
            && grant.next_magic_discount > 0
            && grant.source.find(state).is_some_and(|found| found.sq == sq)
        {
            state.site_spellcasters[index].next_magic_discount = 0;
            break;
        }
    }
}

// These native plans can resolve from a granted site without a source unit.
// A spell with no declaration target can still require a unit as its caster.
fn supports_native_site_cast(spell: CardId) -> bool {
    use crate::generated_rule_permissions::{
        SpellPlan, allocation::Plan, immediate::ImmediateMagicRule,
        magic::{DamageArea, MagicRule}, targeted::{Caster, Rule},
    };
    matches!(
        spell.magic_rule(),
        Some(
            MagicRule::RemoveAtLocation { .. }
                | MagicRule::KillAllMinionsByType { .. }
                | MagicRule::DestroyEverything
                | MagicRule::BanishNearbyEvil
                | MagicRule::Damage {
                    area: DamageArea::SurfaceMinions | DamageArea::MinionsHere, ..
                }
                | MagicRule::DestroyUniqueOrElite
                | MagicRule::BanishNearbySpiritsAndAurasDrawEach
                | MagicRule::BuffEvilSpellcasterSpiritAllies { .. }
        )
    ) || matches!(
        spell.targeted(),
        Some((Caster::Normal, Rule::DisarmEnemies { .. } | Rule::MinionsDamageSites { .. }))
    ) || matches!(spell.immediate_magic_rule(), Some(ImmediateMagicRule::EmpowerAlliesThisTurn { .. }))
        || matches!(spell.spell_plan(), Some(SpellPlan::AllyPowerThisTurn { .. }))
        || matches!(spell.allocation(), Some(Plan::WrapColumns { .. }))
}

fn supports(spell: CardId, fire_only: bool, registry: &impl ScriptRegistry) -> bool {
    let def = spell.def();
    use crate::generated_effects::{CastRule, cast_rule};
    use crate::unit_magic::Resolution;
    let registered = crate::generated_effects::native_group_cast(spell);
    def.card_type == CardType::Magic
        && (!fire_only || def.thresholds.fire != 0)
        && (crate::combat::projectile::is_projectile_spell(spell)
            || matches!(
                Resolution::declared_spell(spell, 0),
                Resolution::WarpSpasm | Resolution::ReleaseHounds | Resolution::Detonate
            )
            || matches!(cast_rule(spell), Some(CastRule::Pact))
            || registered.is_some_and(|effect| {
                registry.native_cast(spell) == Some(effect) || registry.on_cast(spell).is_some()
            })
            || (!fire_only
                && matches!(
                    crate::catalog::magic::target_spec(spell),
                    crate::effects::TargetSpec::None
                        | crate::effects::TargetSpec::LocationWithinTwoSteps
                )
                && (registry.native_cast(spell).is_some()
                    || registry.on_cast(spell).is_some()
                    || supports_native_site_cast(spell)
                    || !crate::generated_effects::CARD_IR[spell.0 as usize].on_cast.is_empty())))
}

pub(crate) fn validate(
    state: &GameState,
    player: PlayerId,
    spell: CardId,
    sq: u8,
    region: Region,
    registry: &impl ScriptRegistry,
) -> Option<SiteCaster> {
    if state.spell_prohibited(spell) || (state.next_id == 0
        && matches!(crate::unit_magic::Resolution::declared_spell(spell, 0), crate::unit_magic::Resolution::WarpSpasm)) {
        return None;
    }
    let (site, fire_only) = site_caster_for(state, player, sq)?;
    if !supports(spell, fire_only, registry) {
        return None;
    }
    let terrain = state.terrain_masks();
    let eligible = match region {
        Region::Surface => true,
        Region::Underground => terrain.land & bit(sq) != 0,
        Region::Underwater => terrain.water & bit(sq) != 0,
        Region::Void => false,
    };
    eligible.then_some(SiteCaster {
        sq,
        card: site.card,
        entered_at: site.entered_at,
    })
}

fn granted_spellcaster(state: &GameState, site: crate::state::Site) -> bool {
    state.site_spellcasters.iter().any(|grant| {
        grant.turn == state.turn
            && grant.source.find(state).is_some_and(|found| found.sq == site.sq)
    })
}

pub(crate) fn site_caster_for(
    state: &GameState,
    player: PlayerId,
    sq: u8,
) -> Option<(crate::state::Site, bool)> {
    let site = active_site(state, sq).filter(|site| site.controller == player)?;
    let fire_only = site.card.is_fire_spellcaster_site();
    (fire_only || granted_spellcaster(state, site)).then_some((site, fire_only))
}

pub(crate) fn offer_targets(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    sq: u8,
    owner: Option<PlayerId>,
    registry: &impl ScriptRegistry,
    mut offer: impl FnMut(Option<Loc>, CastTarget),
) {
    for region in [Region::Surface, Region::Underground, Region::Underwater] {
        if validate(state, player, card, sq, region, registry).is_none() {
            continue;
        }
        let from = Loc { sq, region };
        let Some(mut locations) = target_locations(state, card, from) else {
            offer(
                Some(from),
                CastTarget::Magic {
                    target_sq: None,
                    target_unit: None,
                },
            );
            continue;
        };
        while locations != 0 {
            let target_sq = locations.trailing_zeros() as u8;
            locations &= locations - 1;
            if crate::unit_magic::uses_static_dispel(card, registry)
                && !crate::unit_magic::can_prepare_dispel(state, owner, region, Some(target_sq))
            {
                continue;
            }
            offer(
                Some(from),
                CastTarget::Magic {
                    target_sq: Some(target_sq),
                    target_unit: None,
                },
            );
        }
    }
}

// None means no target is required. An empty mask means no legal target exists.
fn target_locations(state: &GameState, spell: CardId, from: Loc) -> Option<u32> {
    (crate::catalog::magic::target_spec(spell) == crate::effects::TargetSpec::LocationWithinTwoSteps
        && crate::catalog::magic::targets_ground(spell))
        .then(|| crate::actions::locations_within_two_steps(state, from))
}

pub(crate) fn target_allowed(
    state: &GameState,
    spell: CardId,
    from: Loc,
    target_sq: Option<u8>,
) -> bool {
    match (target_locations(state, spell, from), target_sq) {
        (Some(locations), Some(sq)) => (sq as usize) < NUM_SQUARES && locations & bit(sq) != 0,
        (None, None) => true,
        _ => false,
    }
}

pub(crate) fn offer(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    hand_idx: usize,
    registry: &impl ScriptRegistry,
    out: &mut Vec<Action>,
) {
    offer_paid(
        state,
        player,
        card,
        CastSource::Hand(hand_idx),
        registry,
        out,
    );
}

pub(crate) fn offer_plundered(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    cemetery_idx: usize,
    registry: &impl ScriptRegistry,
    out: &mut Vec<Action>,
) {
    offer_paid(
        state,
        player,
        card,
        CastSource::Plundered(cemetery_idx),
        registry,
        out,
    );
}

fn offer_paid(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    source: CastSource,
    registry: &impl ScriptRegistry,
    out: &mut Vec<Action>,
) {
    if state.spell_prohibited(card) {
        return;
    }
    let mana = state.available_mana(player);
    for site in state.sites.iter().flatten() {
        let sq = site.sq;
        let fire_only = site.card.is_fire_spellcaster_site();
        if (!fire_only && !granted_spellcaster(state, *site))
            || active_site(state, sq).is_none_or(|active| active.controller != player)
            || !supports(card, fire_only, registry)
            || mana < crate::courts::site_cast_cost(state, player, card.def(), sq)
        {
            continue;
        }
        let owner = if matches!(source, CastSource::Plundered(_)) { 1 - player } else { player };
        offer_targets(state, player, card, sq, Some(owner), registry, |at, target| {
            let (Some(at), CastTarget::Magic { target_sq, .. }) = (at, target) else {
                unreachable!("site offers region and Magic target")
            };
            out.push(match source {
                CastSource::Hand(index) => Action::CastSiteMagic {
                    hand_idx: index,
                    sq,
                    region: at.region,
                    target_sq,
                },
                CastSource::Plundered(cemetery_idx) => Action::CastPlunderedSiteMagic {
                    cemetery_idx,
                    at,
                    target_sq,
                },
                _ => unreachable!("supported site spell source"),
            });
        });
    }
}

pub(crate) fn cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    source: CastSource,
    at: Loc,
    target_sq: Option<u8>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), ActionError> {
    let physical = match source {
        CastSource::Hand(index) => state.players[usize::from(player)]
            .hand
            .get(index)
            .copied()
            .ok_or(ActionError::InvalidChoice("invalid hand idx"))?,
        CastSource::Plundered(index) => state
            .plundered_spell_at(player, index)
            .ok_or("invalid plundered spell")?,
        _ => return Err(ActionError::RuleViolation("invalid site Magic source")),
    };
    let card = if matches!(source, CastSource::Hand(_)) {
        crate::catalog::equipment_rules::hand_spell(state, player, physical)
    } else {
        physical
    };
    let caster = validate(state, player, card, at.sq, at.region, registry)
        .ok_or("illegal site spellcaster")?;
    if !target_allowed(state, card, at, target_sq) {
        return Err(ActionError::InvalidTarget("illegal spell target"));
    }
    let cost = crate::courts::site_cast_cost(state, player, card.def(), at.sq);
    if state.available_mana(player) < cost {
        return Err(ActionError::InsufficientResources("not enough mana"));
    }
    let ctx = EffectCtx {
        source_card: card,
        source_unit: None,
        controller: player,
        sq: at.sq,
        region: at.region,
        target_unit: None,
        target_sq,
    };
    let prepared = crate::unit_magic::PreparedMagic::from_site(ctx, caster, cost).paid_with(physical);
    if let CastSource::Plundered(index) = source {
        let owner = 1 - player;
        prepared.reserve_cemetery(state, owner, registry)?;
        consume_discount(state, at.sq);
        state.players[usize::from(owner)].remove_cemetery_card(index);
        prepared.cast::<TRACE, R>(state, owner, registry, trace);
    } else if let CastSource::Hand(index) = source {
        if !state.thresholds_of(player).meets(card.def().thresholds) {
            return Err(ActionError::InsufficientResources("threshold not met"));
        }
        prepared.reserve_cemetery(state, player, registry)?;
        consume_discount(state, at.sq);
        state.players[usize::from(player)].remove_hand_card(index);
        prepared.cast::<TRACE, R>(state, player, registry, trace);
    }
    crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, physical);
    Ok(())
}

#[test]
fn site_cast_support_preserves_granted_and_fire_only_spell_sets() {
    let registry = crate::StaticScriptRegistry::build();
    let eligible = |fire_only| {
        let mut names: Vec<_> = crate::generated_cards::CARDS.iter()
            .filter(|def| supports(CardId(def.id), fire_only, &registry))
            .map(|def| def.name)
            .collect();
        names.sort_unstable();
        names
    };
    assert_eq!(eligible(false), [
        "All Mortals Gone", "Arcane Barrage", "Armageddon", "Attack by Night",
        "Ball Lightning", "Blasphemy", "Chart", "Deliverance", "Detonate", "Disenchant",
        "Dispel", "Divine Healing", "Exorcism", "Fireball", "Firebolts", "Frostbolt", "Ghostfire",
        "Heat Ray", "Hellfire", "Holy Nova", "Ice Lance", "Ice Shards", "Magic Missiles",
        "Minor Explosion", "Mortality", "Onslaught", "Overpower", "Pact with the Devil", "Peasant Revolt",
        "Poison Nova", "Polar Shift", "Psionic Blast", "Rain of Arrows", "Release the Hounds",
        "Research", "Sjaelström", "The Flood", "Tithe", "Unravel", "Vanishment", "Warp Spasm",
        "Witching Hour", "Wrath of the Sea",
    ]);
    assert_eq!(eligible(true), [
        "Detonate", "Fireball", "Firebolts", "Ghostfire", "Heat Ray", "Minor Explosion",
        "Pact with the Devil", "Poison Nova", "Release the Hounds", "Warp Spasm",
    ]);
}
