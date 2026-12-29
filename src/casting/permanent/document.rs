//! A carried document supplies one physical spell per turn. Recheck the
//! bearer, occurrence and actual target when accepting a declaration.
use super::*;
use crate::generated_rule_permissions::DocumentCast::*;
use crate::cards::Keywords;
use crate::state::{Phase, Unit};

fn spellcaster(s: &GameState, u: &Unit) -> bool {
    u.is_alive()
        && !u.silenced
        && !u.is_disabled()
        && (u.is_avatar || s.unit_keywords(u).has(Keywords::SPELLCASTER))
}
fn bearer<'a>(s: &'a GameState, p: PlayerId, a: &Artifact) -> Option<&'a Unit> {
    if s.active_player != p
        || s.phase != Phase::Main
        || s.artifact_silenced_by_acid_rain(a)
        || crate::catalog::artifacts_avatars::artifact_used_this_turn(s, a.id)
    {
        return None;
    }
    let u = &s.units[s.unit_index(a.carried_by?)?];
    (u.controller == p
        && u.is_alive()
        && !u.is_disabled()
        && !u.silenced
        && match a.card.document_cast()? {
            OnceCastCollectionMagicAtEnemyCaster {..}=>true,
            OnceCastDeadAsUndeadBanishOnDeath {spellcaster_bearer}=>!spellcaster_bearer || spellcaster(s,u),
        })
    .then_some(u)
}
fn aims_at_enemy(
    document:CardId,
    s: &GameState,
    p: PlayerId,
    card: CardId,
    target: CastTarget,
    region: Region,
) -> bool {
    let Some(OnceCastCollectionMagicAtEnemyCaster {location,site})=document.document_cast() else {return false};
    let spec = crate::catalog::magic::target_spec(card);
    s.units.iter().any(|u| {
        if u.controller == p || !spellcaster(s, u) {
            return false;
        }
        match target {
            CastTarget::Magic {
                target_unit: Some(id),
                ..
            } => {
                id == u.id
                    && !matches!(
                        spec,
                        crate::effects::TargetSpec::Artifact
                            | crate::effects::TargetSpec::CemeteryMinion
                    )
            }
            CastTarget::Magic {
                target_unit: None,
                target_sq: Some(sq),
            } => {
                if sq as usize >= crate::grid::NUM_SQUARES { return false; }
                use crate::effects::TargetSpec::*;
                match spec {
                    Site | AnySite | LandSite | WaterSite | NearbySite | SiteWithinTwoSteps => {
                        site && crate::ecs::geometry::occupied_squares(u) & bit(sq) != 0
                    }
                    Square | LocationWithinTwoSteps | RandomUnitAtLocation => {
                        location && crate::ecs::geometry::occupies(s, u, Loc { sq, region })
                    }
                    _ => false,
                }
            }
            CastTarget::Displace(crate::engine::DisplaceTarget::Minion { unit_id, .. }) => {
                unit_id == u.id
            }
            _ => false,
        }
    })
}
pub(super) fn resolve(
    s: &GameState,
    p: PlayerId,
    d: Declaration,
    artifact_id: u16,
    owner: PlayerId,
    index: usize,
) -> Option<(CardId, PlayerId)> {
    let a = s.artifacts.iter().find(|a| a.id == artifact_id)?;
    let u = bearer(s, p, a)?;
    if u.id != d.caster_id || d.target.minion_cost().alternate {
        return None;
    }
    let seat = s.players.get(owner as usize)?;
    let card = if matches!(a.card.document_cast(),Some(OnceCastDeadAsUndeadBanishOnDeath {..})) {
        if crate::catalog::site_triggers::cemetery_protected_from_opponent(s, owner, p) {
            return None;
        }
        let c = *seat.cemetery.get(index)?;
        if !matches!(d.target, CastTarget::Minion { .. }) || c.def().cast_type() != CardType::Minion {
            return None;
        }
        c
    } else {
        let c = *seat.collection.get(index)?;
        if p != owner
            || c.def().card_type != CardType::Magic
            || !aims_at_enemy(a.card,s, p, c, d.target, d.origin.map_or(u.region, |l| l.region))
        {
            return None;
        }
        c
    };
    (!s.spell_prohibited(card)).then_some((card, owner))
}
pub(super) fn offer<R: ScriptRegistry>(s: &GameState, p: PlayerId, r: &R, out: &mut Vec<Action>) {
    for a in &s.artifacts {
        let Some(u) = bearer(s, p, a) else { continue };
        if matches!(a.card.document_cast(),Some(OnceCastDeadAsUndeadBanishOnDeath {..})) {
            for (owner, seat) in s.players.iter().enumerate() {
                if crate::catalog::site_triggers::cemetery_protected_from_opponent(s, owner as PlayerId, p) {
                    continue;
                }
                for (index, &card) in seat.cemetery.iter().enumerate() {
                    if card.def().cast_type() != CardType::Minion || s.spell_prohibited(card) {
                        continue;
                    }
                    let source = CastSource::Document {
                        artifact_id: a.id,
                        owner: owner as u8,
                        index,
                    };
                    for origin in cast_origins(s, u, card) {
                        offer_permanent_from(s, p, card, source, u.id, origin, out)
                    }
                }
            }
        } else {
            for (index, &card) in s.players[p as usize].collection.iter().enumerate() {
                if card.def().card_type != CardType::Magic || s.spell_prohibited(card) {
                    continue;
                }
                let source = CastSource::Document {
                    artifact_id: a.id,
                    owner: p,
                    index,
                };
                magic_declarations(
                    s,
                    p,
                    PrivateSpell {
                        caster: u.id,
                        owner: p,
                        card,
                    },
                    MagicPayment::Document,
                    r,
                    |origin, target| {
                        let d = Declaration {
                            source,
                            caster_id: u.id,
                            origin,
                            target,
                        };
                        if d.card(s, p).is_ok() {
                            out.push(d.action(s, p))
                        }
                    },
                );
            }
        }
    }
}
