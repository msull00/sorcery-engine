//! Sites strike without ever acquiring a unit row or a unit ID.
use super::*;
use crate::state::Site;

fn available(s: &GameState, p: PlayerId, sq: u8, defending: bool) -> Option<Site> {
    let site = (*s.sites.get(sq as usize)?)?;
    let crate::generated_rule_permissions::SiteEngagement::FightHere {attack,defend,once} = site.card.site_engagement()? else {return None};
    (site.controller == p
        && !site.is_rubble
        && (if defending { defend } else { attack })
        && (!once || site.combat_turn != Some(s.turn))
        && !s.site_is_silenced(sq))
    .then_some(site)
}
fn visible(s: &GameState, p: PlayerId, u: &Unit, at: Loc) -> bool {
    u.controller != p
        && u.is_alive()
        && !u.stealth
        && geometry::occupies(s, u, at)
        && !(at.region == Region::Surface && s.unit_keywords(u).has(Keywords::AIRBORNE))
        && !crate::catalog::site_modifiers::varmint_warrens_protects(s, u, p)
        && !crate::turn::aura::blocks_combat(s, at)
}
fn legal(s: &GameState, p: PlayerId, u: &Unit, at: Loc) -> bool {
    visible(s, p, u, at)
        && !crate::catalog::identity_control::truce_blocks(s, p, u.controller)
        && !crate::catalog::sites_auras::dome_protects_unit(s, u)
        && !crate::catalog::minion_restrictions::white_hart_protects_unit(s, u)
}
pub(crate) fn offer(s: &GameState, p: PlayerId, out: &mut Vec<Action>) {
    for site in s
        .sites
        .iter()
        .flatten()
        .filter(|site| available(s, p, site.sq, false).is_some())
    {
        for u in &s.units {
            for at in geometry::locations(s, u).filter(|at| at.sq == site.sq && legal(s, p, u, *at))
            {
                out.push(Action::SiteAttack {
                    at,
                    target_id: u.id,
                });
            }
        }
    }
}
pub(crate) fn attack<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    p: PlayerId,
    at: Loc,
    id: u16,
    r: &R,
    tr: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let site = available(s, p, at.sq, false).ok_or("site cannot attack")?;
    let u = &s.units[s.unit_index(id).ok_or("missing target")?];
    if !legal(s, p, u, at) {
        return Err("illegal site attack");
    }
    s.sites[at.sq as usize].as_mut().unwrap().combat_turn = Some(s.turn);
    let mut battle =
        Battle::with_source(s, None, p, at, Some(AttackTarget::Unit(id)), Response::Stay);
    battle.combat_site = Some(site.entered_at);
    let options = defender_mask(s, None, &battle);
    if options != 0 {
        battle.response = Response::Defend {
            options,
            selected: 0,
        };
        publish(s, battle);
    } else {
        start_fight::<TRACE, R>(s, battle, r, tr)
    }
    Ok(())
}
pub(super) fn can_defend(s: &GameState, b: &Battle) -> bool {
    let p = 1 - b.attacker_player;
    b.combat_site.is_none()
        && available(s, p, b.at.sq, true).is_some()
        && b.attacker.and_then(|id| s.unit_index(id)).is_some_and(|i| {
            let u = &s.units[i];
            visible(s, p, u, b.at)
                && (u.silenced || !u.card.def().keywords.has(Keywords::CANNOT_BE_DEFENDED))
        })
}
pub(super) fn defend(s: &mut GameState) -> Result<(), &'static str> {
    let b = s.battle.as_ref().unwrap();
    if !can_defend(s, b) {
        return Err("site cannot defend");
    }
    let mut b = take_response(s);
    let site = s.realm.sites[b.at.sq as usize].as_mut().unwrap();
    site.combat_turn = Some(s.turn);
    b.combat_site = Some(site.entered_at);
    publish(s, b);
    Ok(())
}
fn participant(s: &GameState, b: &Battle) -> Option<Site> {
    s.sites[b.at.sq as usize].filter(|site| {
        matches!(site.card.site_engagement(),Some(crate::generated_rule_permissions::SiteEngagement::FightHere { .. }))
            && !site.is_rubble
            && Some(site.entered_at) == b.combat_site
            && site.combat_turn == Some(s.turn)
            && !s.site_is_silenced(site.sq)
    })
}
pub(super) fn begin<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    mut b: Battle,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    let Some(site) = participant(s, &b) else {
        if b.attacker.is_some() {
            b.combat_site = None;
            start_fight::<TRACE, R>(s, b, r, tr);
        }
        return;
    };
    let fighters = b.fighters(s);
    let power = if let Some(id) = b.attacker {
        let Some(i) = s.unit_index(id) else { return };
        let u = &s.units[i];
        if !geometry::occupies(s, u, b.at) || u.is_disabled() {
            return;
        }
        s.unit_attack(u)
    } else {
        site.card.def().attack.unwrap_or_default() as i16
    };
    if power > 0 && fighters.len() + usize::from(b.attacker.is_some()) > 1 {
        b.response = Response::Allocate {
            first_strike: false,
            remaining: power,
        };
        publish(s, b);
        return;
    }
    if let Some(&id) = fighters.first() {
        b.assignments.push((id, power));
    }
    finish::<TRACE, R>(s, b, power, r, tr);
}
fn strike_amount(s: &GameState, source: &Unit, target: &Unit, amount: i16) -> i16 {
    let amount = crate::catalog::artifacts_avatars::adjust_strike_damage(s, source, target, amount);
    crate::catalog::equipment_rules::adjust_strike_damage(s, source, target, amount)
}

/// The attacker's strike on each unit, with Critical Strike.
fn attack_hits(s: &mut GameState, attacker: &Unit, assignments: &[(u16, i16)]) -> Vec<(u16, i16)> {
    if assignments.is_empty() {
        return Vec::new();
    }
    let stacks = std::mem::take(&mut s.immediate_magic.strike_doublings[usize::from(attacker.controller)]);
    assignments.iter()
        .filter_map(|&(id, amount)| {
            let target = &s.units[s.unit_index(id)?];
            let amount = strike_amount(s, attacker, target, amount).saturating_mul(1i16 << stacks.min(10));
            Some((id, crate::catalog::equipment_rules::cap_strike_amount(s, attacker, amount)))
        })
        .collect()
}
pub(super) fn finish<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    b: Battle,
    remaining: i16,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    let Some(site) = participant(s, &b) else {
        return;
    };
    if let Some(id) = b.attacker {
        let Some(i) = s.unit_index(id) else { return };
        let attacker = s.units[i];
        let source = attacker.card;
        // Strikes made together are all the "next strike" of Critical Strike.
        let doublings = std::mem::take(&mut s.immediate_magic.strike_doublings[usize::from(1 - b.attacker_player)]);
        let mut retaliation = 0i16;
        for &id in &b.fighters(s) {
            let Some(unit) = s.unit_index(id).map(|i| s.units[i]).filter(|u| !u.is_disabled()) else { continue };
            let amount = strike_amount(s, &unit, &attacker, s.unit_attack(&unit)).saturating_mul(1i16 << doublings.min(10));
            retaliation = retaliation.saturating_add(crate::catalog::equipment_rules::cap_strike_amount(s, &unit, amount));
        }
        let own = crate::catalog::equipment_rules::adjust_strike_by_site(
            s, site.sq, doublings, &attacker, site.card.def().attack.unwrap_or_default() as i16,
        );
        let hits = attack_hits(s, &attacker, &b.assignments);
        let remaining = if remaining > 0 || b.assignments.is_empty() {
            crate::catalog::equipment_rules::site_strike_damage(s, &attacker, remaining)
        } else {
            remaining
        };
        crate::effects::damage_site_from(s, b.at.sq, remaining, &crate::effects::EffectCtx::from_unit(&attacker), true);
        crate::effects::deal_strikes_from(s, source, hits);
        crate::effects::deal_strikes_from(s, site.card, [(id, own.saturating_add(retaliation))]);
    } else {
        for &id in &b.fighters(s) {
            let u = &s.units[s.unit_index(id).unwrap()];
            let source = crate::effects::EffectCtx::from_unit(u);
            if !u.is_disabled() && !crate::catalog::minion_combat::doesnt_strike_back_while_defending(u)
            {
                let power = crate::catalog::equipment_rules::site_strike_damage(s, u, s.unit_attack(u));
                crate::effects::damage_site(s, site.sq, power, &source)
            }
        }
        let doublings = if b.assignments.is_empty() { 0 } else {
            std::mem::take(&mut s.immediate_magic.strike_doublings[usize::from(b.attacker_player)])
        };
        let hits: Vec<(u16, i16)> = b.assignments.iter()
            .filter_map(|&(id, amount)| {
                let target = &s.units[s.unit_index(id)?];
                Some((id, crate::catalog::equipment_rules::adjust_strike_by_site(s, site.sq, doublings, target, amount)))
            })
            .collect();
        crate::effects::deal_strikes_from(s, site.card, hits);
    }
    check_state_based_with::<TRACE, R>(s, r, tr);
}
