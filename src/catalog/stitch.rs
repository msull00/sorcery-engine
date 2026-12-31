//! Each stitched card retains its own wounds and its original banishment.
use crate::{
    cards::{CardId, CardType},
    effects::ScriptRegistry,
    engine::{Action, PromptReply, check_state_based_with},
    state::{GameState, PlayerId, Unit},
};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Part {
    card: CardId,
    damage: i16,
}
impl Part {
    fn power(self) -> i16 {
        let def = self.card.def();
        (i16::from(def.attack.unwrap_or(0)) + i16::from(def.defence.unwrap_or(0))) / 2
    }
}
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Choice {
    /// `taken` counts the minions this Genesis has banished so far.
    Add { owner: Option<PlayerId>, taken: usize },
    Damage { amount: i16 },
}
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Decision {
    id: u16,
    player: PlayerId,
    choice: Choice,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    entry: Option<Box<(crate::summon::EntryBatch, Option<crate::summon::Arrival>)>>,
}

impl Decision {
    pub(crate) fn defer_entry(&mut self, batch: crate::summon::EntryBatch, arrival: Option<crate::summon::Arrival>) {
        crate::summon::EntryBatch::append_parent(&mut self.entry, Box::new((batch, arrival)));
    }
}

/// One Genesis adds up to three. The Geistwood lets it happen again on death.
pub(crate) type Parts = smallvec::SmallVec<[Option<Part>; 3]>;

/// Only units with live parts have an entry. Slots within one host stay stable
/// when a wound destroys a part. Realm compaction cannot change the host ID.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stitches(Vec<(u16, Parts)>);

impl Stitches {
    #[cfg(feature = "ecs-replay")]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn get(&self, id: u16) -> Option<&Parts> {
        self.0.iter().find(|(host, _)| *host == id).map(|(_, parts)| parts)
    }

    fn get_mut(&mut self, id: u16) -> Option<&mut Parts> {
        self.0.iter_mut().find(|(host, _)| *host == id).map(|(_, parts)| parts)
    }

    fn add(&mut self, id: u16, card: CardId) {
        let part = Some(Part { card, damage: 0 });
        let Some(parts) = self.get_mut(id) else {
            self.0.push((id, smallvec::smallvec![part]));
            return;
        };
        match parts.iter().position(Option::is_none) {
            Some(slot) => parts[slot] = part,
            None => parts.push(part),
        }
    }

    pub fn remove(&mut self, id: u16) {
        self.0.retain(|(host, _)| *host != id);
    }

    pub fn restore(&mut self, id: u16, parts: Option<Parts>) {
        self.remove(id);
        if let Some(parts) = parts {
            self.0.push((id, parts));
        }
    }
}

/// Parts supply both base stats. Their power is not a bonus to printed stats.
pub(crate) fn parts_power(state: &GameState, u: &Unit) -> Option<i16> {
    let parts = state.stitches.get(u.id)?;
    if u.silenced || u.is_disabled() {
        return Some(0);
    }
    Some(parts.iter().flatten().map(|p| p.power()).sum())
}
fn candidates(
    s: &GameState,
    actor: PlayerId,
    owner: Option<PlayerId>,
) -> impl Iterator<Item = (PlayerId, usize)> + '_ {
    s.accessible_cemeteries(actor, true)
        .filter(move |&(p, _)| owner.is_none_or(|o| o == p))
        .flat_map(|(p, cemetery)| {
            cemetery
                .iter()
                .enumerate()
                .filter(|(_, c)| c.def().cast_type() == CardType::Minion)
                .map(move |(i, _)| (p, i))
        })
}
pub(crate) fn start(s: &mut GameState, id: u16, player: PlayerId) {
    if candidates(s, player, None).next().is_some() {
        s.stitching.push_back(Decision {
            id,
            player,
            choice: Choice::Add { owner: None, taken: 0 },
            entry: None,
        })
    }
}
pub(crate) fn player(s: &GameState) -> Option<PlayerId> {
    s.stitching.front().map(|d| d.player)
}
pub(crate) fn offer(s: &GameState, out: &mut Vec<Action>) {
    let Some(&Decision { id, player, choice, .. }) = s.stitching.front() else {
        return;
    };
    match choice {
        Choice::Add { owner, .. } => {
            out.push(Action::Stitch {
                unit_id: id,
                card: None,
            });
            out.extend(candidates(s, player, owner).map(|card| Action::Stitch {
                unit_id: id,
                card: Some(card),
            }));
        }
        Choice::Damage { amount } => {
            if let Some(parts) = s.stitches.get(id) {
                for (slot, _) in parts
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.is_some())
                {
                    out.extend((1..=amount).map(|amount| Action::DamagePart {
                        unit_id: id,
                        slot: slot as u8,
                        amount,
                    }));
                }
            }
        }
    }
}
fn assign(s: &mut GameState, i: usize, slot: usize, amount: i16) {
    let u = &mut s.realm.units[i];
    let parts = s.realm.stitches.get_mut(u.id).expect("validated part");
    let p = parts[slot].as_mut().unwrap();
    p.damage = p.damage.saturating_add(amount);
    if p.damage >= p.power() {
        parts[slot] = None;
    }
    u.damage = parts.iter().flatten().map(|p| p.damage).sum();
    if parts.iter().all(Option::is_none) {
        u.request_destruction();
        s.realm.stitches.remove(u.id);
    }
}

/// Return whether the host's parts took over damage assignment.
pub(crate) fn damage(s: &mut GameState, i: usize, amount: i16, player: PlayerId) -> bool {
    let u = &s.realm.units[i];
    let Some(parts) = s.realm.stitches.get_mut(u.id) else { return false };
    if u.damage == 0 {
        for p in parts.iter_mut().flatten() {
            p.damage = 0;
        }
    }
    let mut live = parts.iter().enumerate().filter(|(_, p)| p.is_some());
    let (first, _) = live.next().expect("at least one live part");
    if live.next().is_none() {
        assign(s, i, first, amount);
    } else {
        s.stitching.push_back(Decision { id: u.id, player, choice: Choice::Damage { amount }, entry: None });
    }
    true
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    PromptReply { player: p, action: a, registry: r, trace: tr }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let mut options = vec![];
    offer(s, &mut options);
    if player(s) != Some(p) || !options.contains(&a) {
        return Err("illegal part choice");
    }
    let mut d = s.stitching.pop_front().unwrap();
    let Some(i) = s.unit_index(d.id) else {
        return Ok(());
    };
    match (d.choice, a) {
        (
            Choice::Add { taken, .. },
            Action::Stitch {
                card: Some((owner, index)),
                ..
            },
        ) => {
            let card = crate::catalog::minion_conditions::banish_cemetery_card(s, owner, index).unwrap();
            s.stitches.add(d.id, card);
            let taken = taken + 1;
            if let Some(crate::generated_rule_permissions::EntryChoice::StitchFromOneCemetery{limit})=s.units[i].card.entry_choice() && taken < usize::from(limit) && candidates(s, d.player, Some(owner)).next().is_some() {
                d.choice = Choice::Add { owner: Some(owner), taken };
                s.stitching.push_front(d);
                return Ok(());
            }
        }
        (Choice::Damage { amount: total }, Action::DamagePart { slot, amount, .. }) => {
            assign(s, i, slot as usize, amount);
            if total > amount && s.units[i].is_alive() {
                d.choice = Choice::Damage {
                    amount: total - amount,
                };
                s.stitching.push_front(d);
                return Ok(());
            }
        }
        _ => {}
    }
    // A second hit has nothing left to divide once the first destroys every part.
    while s.stitching.front().is_some_and(|next| {
        matches!(next.choice, Choice::Damage { .. }) && s.realm.stitches.get(next.id).is_none()
    }) {
        if let Some(entry) = s.stitching.pop_front().and_then(|next| next.entry) {
            crate::summon::EntryBatch::append_parent(&mut d.entry, entry);
        }
    }
    if let Some(entry) = d.entry {
        let (batch, arrival) = *entry;
        batch.after_genesis::<TRACE, R>(arrival, s, r, tr);
    } else {
        check_state_based_with::<TRACE, R>(s, r, tr);
    }
    Ok(())
}

pub(crate) fn cancel_for(s: &mut GameState, id: u16) {
    s.stitching.retain(|d| d.id != id)
}


#[test]
fn stitching_interrupts_a_suspended_catalog_prompt() {
    use crate::actions::expand_actions_without_hooks;
    use crate::cards::card_by_name;
    use crate::catalog::permanent_actions::Prompt::Altar;
    use crate::ecs::access::AccessPrompt;
    use crate::engine::{DeckSpec, apply_action_without_hooks, create_game};

    let deck = || DeckSpec {
        avatar: card_by_name("Avatar of Earth").unwrap(),
        spellbook: vec![], atlas: vec![], collection: vec![],
    };
    let mut state = create_game([deck(), deck()], 2);
    state.phase = crate::state::Phase::Main;
    state.permanent_actions.prompt = Some(AccessPrompt::new(&mut state, Altar { player: 0 }));
    let id = state.players[1].avatar_unit_id;
    state.stitching.push_back(Decision { id, player: 1, choice: Choice::Add { owner: None, taken: 0 }, entry: None });
    let skip = Action::Stitch { unit_id: id, card: None };
    assert_eq!(state.response_player(), Some(1));
    assert!(expand_actions_without_hooks(&state, 0).is_empty());
    assert_eq!(expand_actions_without_hooks(&state, 1), vec![skip]);
    apply_action_without_hooks(&mut state, 1, skip).unwrap();
    assert_eq!(state.response_player(), Some(0));
    assert!(expand_actions_without_hooks(&state, 0).contains(&Action::ChooseEntity { entity_id: None }));
}

#[test]
fn parts_follow_identity_across_branches_transforms_and_archive_restore() {
    use crate::cards::card_by_name;
    use crate::effects::{banish_minion, summon_token_at};
    use crate::engine::{DeckSpec, create_game};
    use crate::grid::Region;
    use crate::state::Site;

    let card = |name| card_by_name(name).unwrap();
    let deck = || DeckSpec {
        avatar: card("Sorcerer"), spellbook: vec![], atlas: vec![], collection: vec![],
    };
    let mut state = create_game([deck(), deck()], 42);
    state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
    let spawn = |s: &mut GameState, name| summon_token_at(s, name, 0, 6, Region::Surface).unwrap();
    let first = spawn(&mut state, "Foot Soldier");
    let host = spawn(&mut state, "Stitched Abomination");
    state.stitches.add(host, card("Giant Shark"));
    state.grant_redirect(host, 0);
    state.grant_redirect(host, 1);
    state.grant_redirect(host, 1);
    let index = state.unit_index(host).unwrap();
    assert!(damage(&mut state, index, 2, 0));
    banish_minion(&mut state, first, false);
    assert_ne!(state.unit_index(host), Some(index));
    crate::archive::capture(&mut state);
    let mut branch = state.clone();
    crate::ecs::identity::transform_minion(&mut branch, 0, host, card("Frog (Blue)"));
    assert!(branch.stitches.get(host).is_none());
    branch.expire_redirects(1);
    assert_eq!(branch.redirect_counts(host), Some([1, 0]));
    assert_eq!(state.redirect_counts(host), Some([1, 2]));
    state.expire_redirects(0);
    state.expire_redirects(1);
    assert_eq!(state.redirect_counts(host), None);
    assert_eq!(state.stitches.get(host).unwrap()[0].unwrap().damage, 2);
    let index = state.unit_index(host).unwrap();
    assert!(damage(&mut state, index, 1, 0));
    let source = spawn(&mut state, "Kairos the Archivist");
    crate::archive::restore(&mut state, source,true);
    assert_eq!(state.redirect_counts(host), Some([1, 2]));
    assert_eq!(state.stitches.get(host).unwrap()[0].unwrap().damage, 2);
    #[cfg(feature = "ecs-replay")]
    {
        let json = crate::ecs::snapshot::capture(&state);
        assert!(json.get("stitches").is_none());
        let row = &json["units"][state.unit_index(host).unwrap()];
        assert_eq!(row["parts"][0]["damage"], 2);
        assert_eq!(row["faith_grants"], serde_json::json!([1, 2]));
        assert!(json["units"][0].get("parts").is_none());
    }
    banish_minion(&mut state, host, false);
    assert!(state.stitches.get(host).is_none());
    assert_eq!(state.redirect_counts(host), None);
}

#[test]
fn a_hit_that_destroys_every_part_ends_the_hits_still_waiting() {
    use crate::actions::expand_actions_without_hooks;
    use crate::cards::card_by_name;
    use crate::effects::summon_token_at;
    use crate::engine::{DeckSpec, apply_action_without_hooks, create_game};
    use crate::grid::Region;
    use crate::state::Site;

    let card = |name| card_by_name(name).unwrap();
    let deck = || DeckSpec {
        avatar: card("Sorcerer"), spellbook: vec![], atlas: vec![], collection: vec![],
    };
    let mut state = create_game([deck(), deck()], 42);
    state.phase = crate::state::Phase::Main;
    state.sites[6] = Some(Site::played(card("Valley"), 0, 6));
    let host = summon_token_at(&mut state, "Stitched Abomination", 0, 6, Region::Surface).unwrap();
    for _ in 0..2 { state.stitches.add(host, card("Foot Soldier")); }
    let index = state.unit_index(host).unwrap();
    for _ in 0..2 { assert!(damage(&mut state, index, 20, 0)); }
    for slot in 0..2 {
        let choice = Action::DamagePart { unit_id: host, slot, amount: if slot == 0 { 1 } else { 19 } };
        assert!(expand_actions_without_hooks(&state, 0).contains(&choice));
        apply_action_without_hooks(&mut state, 0, choice).unwrap();
    }
    assert!(state.unit_index(host).is_none());
    assert!(state.stitching.is_empty() && !state.has_pending_response());
}

#[test]
fn a_genesis_that_happens_again_stitches_three_more_minions() {
    use crate::actions::expand_actions_without_hooks;
    use crate::cards::card_by_name;
    use crate::effects::summon_token_at;
    use crate::engine::{DeckSpec, apply_action_without_hooks, create_game};
    use crate::grid::Region;
    use crate::state::Site;

    let card = |name| card_by_name(name).unwrap();
    let deck = || DeckSpec {
        avatar: card("Sorcerer"), spellbook: vec![], atlas: vec![], collection: vec![],
    };
    let mut state = create_game([deck(), deck()], 42);
    state.phase = crate::state::Phase::Main;
    state.sites[6] = Some(Site::played(card("Valley"), 0, 6));
    state.players[0].cemetery = std::iter::repeat_n(card("Cave Trolls"), 8).collect();
    let host = summon_token_at(&mut state, "Stitched Abomination", 0, 6, Region::Surface).unwrap();
    // The Geistwood repeats it when the Abomination dies.
    for total in [3, 6] {
        start(&mut state, host, 0);
        while state.has_pending_response() {
            let choice = Action::Stitch { unit_id: host, card: Some((0, 0)) };
            assert!(expand_actions_without_hooks(&state, 0).contains(&choice));
            apply_action_without_hooks(&mut state, 0, choice).unwrap();
        }
        assert_eq!(state.stitches.get(host).unwrap().iter().flatten().count(), total);
    }
}
