use crate::cards::{CardId, CardType, Keywords};
use crate::catalog::minion_conditions::{add_silencing_snow, set_unit_controller};
use crate::effects::{
    EffectCtx, HookKind, ScriptRegistry, TraceHit, bounce_unit, deal_damage_from_effect,
    draw_bottom_spellbook, kill_minion, lose_life_from_effect, mill_spellbook,
    summon_token, teleport_all_dragons,
};
use crate::engine::strike_unit;
use crate::grid::{Loc, Region, adjacent_mask, bit, nearby_mask};
use crate::state::GameState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnitArea {
    Here,
    Nearby,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnitFilter {
    Evil,
    Airborne,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnitGenesis {
    LoseLifePerEvilMinion { include_cemetery: bool, per_minion: i16 },
    GainControlNearbyWardedMinions,
    MillSpellbook { count: usize },
    BounceMinionsHere { filter: UnitFilter },
    KillOtherMinions,
    DrawBottomSpellbook,
    DamageOtherUnits { area: UnitArea, amount: i16 },
    CoverNearbySitesWithSilencingSnow,
    SummonTokenEachAdjacentSite { token: CardId },
    SummonTokenHere { token: CardId, count: u8 },
    WardHereSite,
    TeleportAllDragonsHere,
    FallAsleep,
    StrikeEachEnemyHere,
}

pub(crate) fn begin<const TRACE: bool>(state: &mut GameState, ctx: &EffectCtx, trace: &mut Vec<TraceHit>) {
    state
        .kill_credit
        .record(crate::ecs::credit::Cause::Ability, ctx.source_unit, None);
    if TRACE {
        trace.push(TraceHit {
            card: ctx.source_card,
            controller: ctx.controller,
            hook_kind: HookKind::Genesis,
        });
    }
}

pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    _: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(rule) = ctx.source_card.unit_genesis() else {
        return false;
    };
    begin::<TRACE>(state, ctx, trace);
    apply_rule(state, ctx, rule);
    true
}

pub(crate) fn apply_rule(state: &mut GameState, ctx: &EffectCtx, rule: UnitGenesis) {
    match rule {
        UnitGenesis::LoseLifePerEvilMinion {
            include_cemetery,
            per_minion,
        } => {
            for player in 0..2u8 {
                let in_play = state
                    .units
                    .iter()
                    .filter(|u| {
                        !u.is_avatar
                            && u.controller == player
                            && state.treats_as_evil(u, ctx.controller)
                    })
                    .count();
                let in_cemetery = if include_cemetery {
                    state.controlled_cemetery(player)
                        .iter()
                        .filter(|c| {
                            c.def().cast_type() == CardType::Minion && state.evil_in_hand(player, **c)
                        })
                        .count()
                } else {
                    0
                };
                let total = ((in_play + in_cemetery) as i16) * per_minion;
                if total > 0 {
                    lose_life_from_effect(state, ctx, player, total);
                }
            }
        }
        UnitGenesis::MillSpellbook { count } => {
            mill_spellbook(state, ctx.controller, count);
        }
        UnitGenesis::DrawBottomSpellbook => {
            draw_bottom_spellbook(state, ctx.controller);
        }
        UnitGenesis::StrikeEachEnemyHere => {
            let Some(source_id) = ctx.source_unit else {
                return;
            };
            let enemies: Vec<u16> = state
                .units
                .iter()
                .filter(|u| {
                    u.controller != ctx.controller
                        && crate::ecs::geometry::occupies(state, u, Loc { sq: ctx.sq, region: ctx.region })
                })
                .map(|u| u.id)
                .collect();
            for enemy_id in enemies {
                if state.unit_index(source_id).is_none() {
                    break;
                }
                strike_unit(state, source_id, enemy_id);
            }
        }
        UnitGenesis::KillOtherMinions => {
            let targets: Vec<u16> = state
                .units
                .iter()
                .filter(|u| !u.is_avatar && Some(u.id) != ctx.source_unit)
                .map(|u| u.id)
                .collect();
            for id in targets {
                kill_minion(state, id);
            }
        }
        UnitGenesis::DamageOtherUnits { area, amount } => {
            let nearby = match area {
                UnitArea::Here => bit(ctx.sq),
                UnitArea::Nearby => nearby_mask(ctx.sq, state.edges_connected()),
            };
            let targets: Vec<(u16, i16)> = state
                .units
                .iter()
                .filter(|u| {
                    Some(u.id) != ctx.source_unit
                        && u.region == ctx.region
                        && (nearby & bit(u.sq)) != 0
                })
                .map(|u| (u.id, amount))
                .collect();
            deal_damage_from_effect(state, ctx, targets);
        }
        UnitGenesis::SummonTokenEachAdjacentSite { token: card } => {
            let mut adj = adjacent_mask(ctx.sq, state.edges_connected());
            while adj != 0 {
                let sq = adj.trailing_zeros() as u8;
                adj &= adj - 1;
                if state.sites[usize::from(sq)].is_some() {
                    summon_token(state, card, ctx.controller, sq, Region::Surface);
                }
            }
        }
        UnitGenesis::SummonTokenHere { token: card, count } => {
            for _ in 0..count {
                summon_token(state, card, ctx.controller, ctx.sq, ctx.region);
            }
        }
        UnitGenesis::WardHereSite => {
            if let Some(Some(site)) = state.sites.get_mut(usize::from(ctx.sq)) {
                site.ward = true;
            }
        }
        UnitGenesis::GainControlNearbyWardedMinions => {
            let near = nearby_mask(ctx.sq, state.edges_connected());
            let targets: Vec<u16> = state
                .units
                .iter()
                .filter(|u| {
                    !u.is_avatar
                        && u.ward
                        && !u.is_disabled()
                        && u.region != Region::Void
                        && (near & bit(u.sq)) != 0
                })
                .map(|u| u.id)
                .collect();
            for id in targets {
                set_unit_controller(state, id, ctx.controller);
            }
        }
        UnitGenesis::CoverNearbySitesWithSilencingSnow => {
            let mut near = nearby_mask(ctx.sq, state.edges_connected());
            while near != 0 {
                let sq = near.trailing_zeros() as u8;
                near &= near - 1;
                if state.sites[usize::from(sq)].is_some() {
                    add_silencing_snow(state, sq, ctx.controller);
                }
            }
        }
        UnitGenesis::FallAsleep => {
            if let Some(uid) = ctx.source_unit
                && let Some(idx) = state.unit_index(uid)
            {
                state.units[idx].fall_asleep();
                state.refresh_ongoing_effects();
            }
        }
        UnitGenesis::BounceMinionsHere { filter } => {
            let here = Loc {
                sq: ctx.sq,
                region: ctx.region,
            };
            let targets: Vec<u16> = state
                .units
                .iter()
                .filter(|u| {
                    !u.is_avatar
                        && crate::ecs::geometry::occupies(state, u, here)
                        && match filter {
                            UnitFilter::Evil => state.treats_as_evil(u, ctx.controller),
                            UnitFilter::Airborne => state.unit_keywords(u).has(Keywords::AIRBORNE),
                        }
                })
                .map(|u| u.id)
                .collect();
            for id in targets {
                bounce_unit(state, id);
            }
        }
        UnitGenesis::TeleportAllDragonsHere => {
            teleport_all_dragons(state, ctx.sq, ctx.region);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::cards::named;
    use super::*;
    use crate::cards::card_by_name;

    fn test_state() -> GameState {
        crate::hooks::test_realm(&[6, 7, 8])
    }

    fn test_ctx(sq: u8, source_unit: Option<u16>) -> EffectCtx {
        EffectCtx {
            source_card: card_by_name("Static Servant").unwrap(),
            source_unit,
            controller: 0,
            sq,
            region: Region::Surface,
            target_unit: None,
            target_sq: None,
        }
    }

    fn damage_of(state: &GameState, id: u16) -> i16 {
        let idx = state.unit_index(id).unwrap();
        state.units[idx].damage
    }

    #[test]
    fn damage_other_units_honours_area_and_amount() {
        let mut state = test_state();
        let src = summon_token(&mut state, named::Skeleton, 0, 7, Region::Surface).unwrap();
        let here = summon_token(&mut state, named::Skeleton, 1, 7, Region::Surface).unwrap();
        let adj = summon_token(&mut state, named::Skeleton, 1, 8, Region::Surface).unwrap();
        let ctx = test_ctx(7, Some(src));

        apply_rule(
            &mut state,
            &ctx,
            UnitGenesis::DamageOtherUnits {
                area: UnitArea::Here,
                amount: 1,
            },
        );
        assert_eq!(damage_of(&state, here), 1);
        assert_eq!(damage_of(&state, adj), 0);

        apply_rule(
            &mut state,
            &ctx,
            UnitGenesis::DamageOtherUnits {
                area: UnitArea::Nearby,
                amount: 2,
            },
        );
        assert_eq!(damage_of(&state, here), 3);
        assert_eq!(damage_of(&state, adj), 2);
        assert_eq!(damage_of(&state, src), 0);
    }

    #[test]
    fn summon_token_here_honours_token_and_count() {
        let mut state = test_state();
        let ctx = test_ctx(7, None);
        apply_rule(
            &mut state,
            &ctx,
            UnitGenesis::SummonTokenHere {
                token: named::FootSoldier,
                count: 3,
            },
        );
        let spawned: Vec<_> = state
            .units
            .iter()
            .filter(|u| u.sq == 7 && u.card == named::FootSoldier)
            .collect();
        assert_eq!(spawned.len(), 3);
    }

    #[test]
    fn mill_spellbook_honours_count() {
        let mut state = test_state();
        let bolt = card_by_name("Lightning Bolt").unwrap();
        state.players[0].spellbook.extend([bolt, bolt, bolt]);
        let ctx = test_ctx(7, None);
        apply_rule(&mut state, &ctx, UnitGenesis::MillSpellbook { count: 2 });
        assert_eq!(state.players[0].spellbook.len(), 1);
        assert_eq!(state.players[0].cemetery.len(), 2);
    }

    #[test]
    fn lose_life_per_evil_minion_honours_cemetery_and_multiplier() {
        let mut state = test_state();
        let start = state.avatar_of(0).unwrap().life;
        let evil = (0..crate::generated_cards::CARD_COUNT as u16)
            .map(CardId)
            .find(|c| {
                c.def().cast_type() == CardType::Minion && c.def().keywords.has(Keywords::EVIL)
            })
            .unwrap();
        state.players[0].cemetery.push(evil);
        let ctx = test_ctx(7, None);
        apply_rule(
            &mut state,
            &ctx,
            UnitGenesis::LoseLifePerEvilMinion {
                include_cemetery: false,
                per_minion: 2,
            },
        );
        assert_eq!(state.avatar_of(0).unwrap().life, start);
        apply_rule(
            &mut state,
            &ctx,
            UnitGenesis::LoseLifePerEvilMinion {
                include_cemetery: true,
                per_minion: 2,
            },
        );
        assert_eq!(state.avatar_of(0).unwrap().life, start - 2);
    }
}
