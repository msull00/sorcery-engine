//! Decisions involving revealed physical cards. Only resolution may create a
//! visibility trigger. Enumerating actions or reading a policy view never does.
use crate::game::ActionError;
use crate::cards::{CardId, CardType, Keywords};
use crate::effects::{EffectCtx, ScriptRegistry};
use crate::engine::{Action, PromptReply};
use crate::grid::{Loc, Region, bit, nearby_mask};
use crate::casting::permanent::{self as permanent_cast, PrivateSpell};
use crate::state::{GameState, HandBacks, Phase, PlayerId};
use crate::unit_magic::{MagicPayment, MagicRequest, PreparedMagic};

/// Public faces and remaining anonymous backs for this observation.
/// Continuous disclosure overlays the recorded reveals without changing them.
pub(crate) fn hand_visibility(state: &GameState) -> [(&[CardId], HandBacks); 2] {
    let public = crate::catalog::minion_drags::public_hands_in_range(state);
    std::array::from_fn(|id| {
        let seat = &state.players[id];
        if public[id] {
            (seat.hand.as_slice(), HandBacks::default())
        } else {
            (seat.revealed_hand(), seat.revealed_hand_backs())
        }
    })
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Prompt {
    p: PlayerId,
    choice: Choice,
}
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Choice {
    Tap(Loc, usize),
    Hide { at: Loc, source: u16, diagonal: bool },
    Banish,
    Summon(bool),
    Waiting(bool),
    Tower,
    DrawPending,
    Cast(Vec<CardId>),
    Bottom(Vec<CardId>),
    AfterCast(Vec<CardId>),
}
use Choice::*;
fn push(s: &mut GameState, p: u8, choice: Choice) {
    s.revelations.push(Prompt { p, choice });
}
pub(crate) fn player(s: &GameState) -> Option<PlayerId> {
    let q = s.revelations.last()?;
    (!matches!(q.choice, Waiting(_) | DrawPending | AfterCast(_))).then_some(q.p)
}
pub(crate) fn chants(s: &mut GameState, ctx: EffectCtx) {
    push(
        s,
        ctx.controller,
        Tap(
            Loc {
                sq: ctx.sq,
                region: ctx.region,
            },
            0,
        ),
    )
}
pub(crate) fn tower(s: &mut GameState, p: u8) {
    push(s, p, DrawPending)
}
pub(crate) fn hide_choices(
    s: &GameState, at: Loc, source: u16, player: PlayerId, diagonal: bool,
) -> impl Iterator<Item = Action> + '_ {
    let area = if s.sites[usize::from(at.sq)].is_none() {
        0
    } else if diagonal {
        nearby_mask(at.sq, s.edges_connected())
    } else {
        crate::grid::adjacent_area(at.sq, s.edges_connected())
    };
    s.artifacts
        .iter()
        .filter(move |a| {
            area & bit(a.sq) != 0 && at.region == a.region
                && !a.card.def().is_monument
                && !a.card.def().keywords.has(Keywords::AUTOMATON)
                && a.carried_by.is_none_or(|id| {
                    s.unit_index(id).is_some_and(|i| s.sees_past_stealth(source, player, &s.units[i]))
                })
        })
        .map(|a| Action::HideArtifact { artifact_id: a.id })
}

pub(crate) fn hide_artifact(s: &mut GameState, at: Loc, artifact_id: u16) {
    let region = if s.terrain_masks().water & bit(at.sq) != 0 {
        Region::Underwater
    } else {
        Region::Underground
    };
    let item = s
        .artifacts
        .iter_mut()
        .find(|a| a.id == artifact_id)
        .unwrap();
    item.carried_by = None;
    item.region = region;
    item.sq = at.sq;
}

pub(crate) fn genesis(s: &mut GameState, ctx: &EffectCtx) {
    if let Some(crate::generated_rule_permissions::RevealGenesis::HideCarriableUnderSite {diagonal})=ctx.source_card.reveal_genesis() {
        let at = Loc {
            sq: ctx.sq,
            region: ctx.region,
        };
        if let Some(source) = ctx.source_unit
            && hide_choices(s, at, source, ctx.controller, diagonal).next().is_some()
        {
            push(s, ctx.controller, Hide { at, source, diagonal })
        }
    }
    if let Some(crate::generated_rule_permissions::RevealGenesis::RevealOpponentHand {may_banish})=ctx.source_card.reveal_genesis() {
        let seat = &mut s.players[(1 - ctx.controller) as usize];
        seat.reveal_whole_hand();
        if may_banish && !seat.hand.is_empty() {
            push(s, ctx.controller, Banish)
        }
    }
}
fn seen(card:CardId,in_book:bool)->bool{
    matches!(card.summon_when_seen(),Some(crate::generated_rule_permissions::SightTrigger::OpponentSees {hand,book}) if if in_book {book} else {hand})
}
pub(crate) fn searched(s: &mut GameState, searcher: u8, p: u8) {
    if searcher == p {
        return;
    }
    let count = crate::search::searchable_of(s, searcher, p)
        .iter()
        .filter(|c| seen(**c,true))
        .count();
    for _ in 0..count {
        s.revelations.insert(
            0,
            Prompt {
                p,
                choice: Waiting(true),
            },
        )
    }
}
fn index(s: &GameState, p: u8, book: bool) -> Option<usize> {
    let seat = &s.players[p as usize];
    let cards: &[CardId] = if book { &seat.spellbook } else { &seat.hand };
    cards.iter().rposition(|c| seen(*c,book))
}
pub(crate) fn observe(s: &mut GameState) {
    if s.phase == Phase::Over {
        return;
    }
    for p in 0..2 {
        let seat = &s.players[p as usize];
        let hand = seat.private_hand_view().map_or_else(|| seat.revealed_hand(), |view| view.0)
            .iter()
            .filter(|c| seen(**c,false))
            .count();
        let top =
            permanent_cast::revealed_spellbook_top(s, p).is_some_and(|c| seen(c,true));
        let (known, visible) = seat.visible_summons;
        s.players[p as usize].visible_summons = (hand, top);
        for _ in known..hand {
            s.revelations.insert(
                0,
                Prompt {
                    p,
                    choice: Waiting(false),
                },
            )
        }
        if top && !visible {
            s.revelations.insert(
                0,
                Prompt {
                    p,
                    choice: Waiting(true),
                },
            )
        }
    }
    if s.has_pending_response() || crate::resolution::draw::pending(s).is_some() {
        return;
    }
    while let Some(q) = s.revelations.pop() {
        let p = q.p;
        match q.choice {
            Waiting(book) => {
                if index(s, p, book).is_none() {
                    continue;
                }
                push(s, p, Summon(book))
            }
            DrawPending => push(s, p, Tower),
            AfterCast(cards) => {
                if cards.is_empty() {
                    continue;
                }
                push(s, p, Bottom(cards))
            }
            _ => s.revelations.push(q),
        }
        break;
    }
}
fn free<R: ScriptRegistry>(s: &GameState, p: u8, cards: &[CardId], r: &R, out: &mut Vec<Action>) {
    for (i, &card) in cards.iter().enumerate() {
        if cards[..i].contains(&card)
            || s.spell_prohibited(card)
            || matches!(card.def().card_type, CardType::Site | CardType::Avatar)
        {
            continue;
        }
        let units = s
            .units
            .iter()
            .filter(|u| u.is_alive() && s.can_cast_spells(p, u))
            .map(|u| u.id);
        let artifacts = s
            .artifacts
            .iter()
            .filter(|a| permanent_cast::artifact_caster(s, p, a.id, card).is_some())
            .map(|a| a.id);
        for caster_id in units.chain(artifacts) {
            let mut emit = |origin, target| {
                out.push(Action::CastFree {
                    card,
                    caster_id,
                    origin,
                    target,
                })
            };
            if card.def().card_type == CardType::Magic {
                permanent_cast::magic_declarations(
                    s,
                    p,
                    PrivateSpell {
                        caster: caster_id,
                        owner: p,
                        card,
                    },
                    MagicPayment::FreeCard,
                    r,
                    emit,
                )
            } else {
                permanent_cast::offer_free_permanent(s, p, card, caster_id, &mut emit)
            }
        }
    }
}
pub(crate) fn offer<R: ScriptRegistry>(s: &GameState, r: &R, out: &mut Vec<Action>) {
    let Some(Prompt { p, choice }) = s.revelations.last() else {
        return;
    };
    let p = *p;
    let finish = Action::FinishSelection;
    match choice {
        Tap(at, _) => {
            // Dhol Chants taps as an effect, so even a fresh ally can take part.
            let area = nearby_mask(at.sq, s.edges_connected());
            out.extend(
                s.units
                    .iter()
                    .filter(|u| {
                        u.controller == p
                            && u.is_alive()
                            && !u.tapped
                            && crate::ecs::geometry::overlaps_area(s, u, *at, area)
                    })
                    .map(|u| Action::TapForReveal { unit_id: u.id }),
            );
            out.push(finish)
        }
        Hide { at, source, diagonal } => {
            out.extend(hide_choices(s, *at, *source, p, *diagonal))
        }
        Banish => {
            out.extend(
                (0..s.players[(1 - p) as usize].hand.len())
                    .map(|index| Action::BanishRevealed { index }),
            );
            out.push(finish)
        }
        Summon(book) => {
            if let Some(i) = index(s, p, *book) {
                let seat = &s.players[p as usize];
                let card = if *book {
                    seat.spellbook[i]
                } else {
                    seat.hand[i]
                };
                let allowed = crate::casting::minion::effect_locations(s, p, card, &s.terrain_masks());
                for (region, mask) in crate::casting::minion::REGIONS.into_iter().zip(allowed) {
                    out.extend(
                        crate::ecs::geometry::squares(mask)
                            .filter(|&sq| {
                                crate::summon::MinionEntry::prepare(s, card, p, p, Loc { sq, region }).is_ok()
                            })
                            .map(|sq| Action::SummonRevealed { card, sq, region }),
                    );
                }
            }
            out.push(finish)
        }
        Tower => {
            free(s, p, &s.players[p as usize].hand, r, out);
            out.push(finish)
        }
        Cast(cards) => {
            let n = out.len();
            free(s, p, cards, r, out);
            if n == out.len() {
                out.push(finish)
            }
        }
        Bottom(cards) => {
            for (i, &card) in cards.iter().enumerate() {
                if !cards[..i].contains(&card) {
                    out.push(Action::BottomRevealed { card })
                }
            }
        }
        _ => {}
    }
}
pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    PromptReply { player: p, action: a, registry: r, trace: tr }: PromptReply<'_, TRACE, R>,
) -> Result<(), ActionError> {
    let mut legal = vec![];
    offer(s, r, &mut legal);
    if player(s) != Some(p) || !legal.contains(&a) {
        return Err(ActionError::InvalidChoice("invalid revealed card choice"));
    }
    if let Action::CastFree {
        card,
        caster_id,
        origin,
        target,
    } = a
    {
        let (cards, from_hand) = match &s.revelations.last().unwrap().choice {
            Cast(cards) => (cards.as_slice(), false),
            Tower => (s.players[p as usize].hand.as_slice(), true),
            _ => unreachable!("validated free cast"),
        };
        let i = cards.iter().position(|&c| c == card).unwrap();
        let physical = cards[i];
        let remove = |s: &mut GameState| {
            if let Cast(mut cards) = s.revelations.pop().unwrap().choice {
                cards.remove(i);
                if !cards.is_empty() {
                    push(s, p, AfterCast(cards))
                }
            } else {
                s.players[p as usize].remove_hand_card(i);
            }
        };
        if physical.def().card_type == CardType::Magic {
            let mut req =
                MagicRequest::from_cast_target(caster_id, target).ok_or(ActionError::InvalidChoice("invalid spell target"))?;
            req.origin = origin;
            let cast = PreparedMagic::prepare(s, p, physical, req, MagicPayment::FreeCard)?;
            cast.reserve_cemetery(s, p, r)?;
            remove(s);
            cast.cast::<TRACE, R>(s, p, r, tr);
            crate::catalog::equipment_rules::record_bearer_magic_cast(s, caster_id);
            crate::catalog::equipment_rules::level_artifacts_matching_cost(s, p, physical);
        } else {
            let cast =
                permanent_cast::quote_free_permanent(s, p, physical, caster_id, origin, target, from_hand)?;
            remove(s);
            cast.cast::<TRACE, R>(s, r, tr);
        }
        return Ok(());
    }
    match (s.revelations.pop().unwrap().choice, a) {
        (Tap(at, n), Action::TapForReveal { unit_id }) => {
            crate::effects::tap_unit_id(s, unit_id);
            push(s, p, Tap(at, n + 1))
        }
        (Tap(_, n), Action::FinishSelection) => {
            let seat = &mut s.players[p as usize];
            let cards: Vec<_> = (0..n).map_while(|_| seat.take_spellbook_top()).collect();
            if !cards.is_empty() {
                push(s, p, Cast(cards))
            }
        }
        (Cast(cards), Action::FinishSelection) => push(s, p, Bottom(cards)),
        (Bottom(mut cards), Action::BottomRevealed { card }) => {
            let i = cards.iter().position(|&c| c == card).unwrap();
            let seat = &mut s.players[p as usize];
            seat.forget_spellbook_order();
            seat.spellbook.insert(0, cards.remove(i));
            if !cards.is_empty() {
                push(s, p, Bottom(cards))
            }
        }
        (Hide { at, .. }, Action::HideArtifact { artifact_id }) => hide_artifact(s, at, artifact_id),
        (Banish, Action::BanishRevealed { index }) => {
            let seat = &mut s.players[(1 - p) as usize];
            let card = seat.remove_hand_card(index);
            seat.banished.push(card)
        }
        (Summon(book), Action::SummonRevealed { sq, region, .. }) => {
            let i = index(s, p, book).unwrap();
            let seat = &mut s.players[p as usize];
            let card = if book {
                seat.forget_spellbook_order();
                seat.spellbook.remove(i)
            } else {
                seat.remove_hand_card(i)
            };
            let dest = Loc { sq, region };
            // This placement was just validated. Entry owns the physical
            // card even if a replacement banishes it before Genesis.
            let entry = crate::summon::MinionEntry::prepare(s, card, p, p, dest)
                .expect("validated revealed summon");
            if let Some(id) = entry.enter(s) {
                crate::engine::finish_minion_entry::<TRACE, R>(s, id, r, tr)
            }
        }
        (_, Action::FinishSelection) => {}
        _ => unreachable!(),
    }
    Ok(())
}

pub(crate) fn public_cards(s: &GameState) -> Vec<CardId> {
    s.revelations
        .iter()
        .filter_map(|q| match &q.choice {
            Cast(cards) | Bottom(cards) | AfterCast(cards) => Some(cards.as_slice()),
            _ => None,
        })
        .flatten()
        .copied()
        .chain(crate::resolution::draw::dealt_spells(s))
        .chain(crate::resolution::entry_order::dealt_cards(s))
        .collect()
}
pub(crate) fn cancel(s: &mut GameState) {
    for q in s.revelations.drain(..) {
        if let Cast(cards) | Bottom(cards) | AfterCast(cards) = q.choice {
            let seat = &mut s.players[q.p as usize];
            seat.forget_spellbook_order();
            for card in cards {
                seat.spellbook.insert(0, card);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cards::{Rarity, card_by_name},
        effects::NoopRegistry,
        engine::{DeckSpec, create_game},
        state::Site,
    };
    fn card(n: &str) -> CardId {
        card_by_name(n).unwrap()
    }
    fn realm() -> GameState {
        let mut s = create_game(
            std::array::from_fn(|_| DeckSpec {
                avatar: card("Sorcerer"),
                atlas: vec![],
                spellbook: vec![],
                collection: vec![],
            }),
            0,
        );
        s.phase = Phase::Main;
        s.turn = 3;
        s.sites[6] = Some(Site::played(card("Fertile Earth"), 0, 6));
        s
    }
    #[test]
    fn tower_copy_preserves_resources_without_creating_an_extra_base() {
        let mut s = realm();
        let base = card("The Base of Babel");
        let apex = card("The Apex of Babel");
        let mirror = card("Mirror Realm");
        s.sites[6] = Some(Site::played(base, 0, 6));
        s.players[0].spellbook.push(card("Zap!"));
        let mut tr = vec![];
        crate::sites::play::install_site::<false, _>(
            &mut s,
            Site::played(apex, 0, 6),
            false,
            &NoopRegistry,
            &mut tr,
        );
        let tower = s.sites[6].unwrap();
        let copy = crate::sites::play::mirror_copy(mirror, 0, 7, tower);
        crate::sites::play::install_site::<false, _>(&mut s, copy, false, &NoopRegistry, &mut tr);
        assert_eq!(s.players[0].hand.len(), 1);
        assert_eq!(s.revelations.len(), 1);
        assert!(copy.has_rarity(Rarity::Unique) && copy.has_rarity(Rarity::Exceptional));
        assert_eq!(s.source_mana(0), 4);
        assert_eq!(s.thresholds_of(0).earth, 2);
        for sq in [6, 7] {
            crate::effects::destroy_site::<false>(&mut s, sq, 1, &mut tr)
        }
        assert_eq!(s.players[0].cemetery.as_slice(), &[base, apex, mirror]);
    }
    #[test]
    fn haystack_limits_search_triggers_and_banishment_preempts_them() {
        let c = card("The Inquisition");
        let other = card("Zap!");
        let mut s = realm();
        s.sites[7] = Some(Site::played(card("Haystack"), 0, 7));
        s.players[0].spellbook.extend([c, other, other, other]);
        searched(&mut s, 1, 0);
        observe(&mut s);
        assert_eq!(player(&s), None);
        s.players[0].spellbook.swap(0, 3);
        searched(&mut s, 1, 0);
        observe(&mut s);
        assert_eq!(player(&s), Some(0));
        s.revelations.clear();
        crate::search::banish_named(&mut s, 1, 0, c, true);
        observe(&mut s);
        assert_eq!(player(&s), None);
    }
    #[test]
    fn declining_a_visible_card_does_not_trigger_again() {
        let mut s = realm();
        s.players[0].reveal_into_hand(card("The Inquisition"));
        observe(&mut s);
        respond(&mut s, PromptReply::<false, _> {
            player: 0, action: Action::FinishSelection, registry: &NoopRegistry, trace: &mut vec![],
        })
        .unwrap();
        let mut restored = realm();
        restored.clone_from(&s);
        for mut branch in [s.clone(), restored, s] {
            observe(&mut branch);
            assert_eq!(player(&branch), None);
        }
    }
}
