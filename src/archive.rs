//! The last realm picture is shared. The storyline and private zones remain live.
use crate::{
    cards::CardId,
    ecs::animation::Form,
    state::{Artifact, Aura, GameState, Site},
};
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Archive {
    next: u16,
    turn: u16,
    sites: Vec<Site>,
    units: Vec<crate::ecs::world::ArchivedUnit>,
    artifacts: Vec<Artifact>,
    auras: Vec<Aura>,
    forms: Vec<Form>,
    tokens: Vec<u16>,
    copies: Vec<u16>,
    artifact_copies: Vec<u16>,
    artifact_originals: Vec<(u16, CardId)>,
    grants: crate::abilities_layer::Effects,
    uses: Vec<(u16, u16)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    artifact_conjurers: Vec<(u16, crate::state::PlayerId)>,
    entries: Vec<(u16, u16)>,
    counters: Vec<(u16, u8)>,
    aura_counters: Vec<(u16, u8)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    tapped_auras: Vec<u16>,
}

pub(crate) fn capture(s: &mut GameState) {
    let mut next = s.archive.as_ref().map_or(0, |a| a.next);
    let mut tag = |c: &mut CardId| {
        next = next.checked_add(1).expect("archive serial exhausted");
        c.1 = next;
    };
    for site in s.sites.iter_mut().flatten() {
        if let Some((base, _)) = site
            .foundation
            .as_mut()
            .and_then(|base| base.physical.as_mut())
        {
            tag(base)
        }
        tag(site
            .copy_card
            .as_mut()
            .or(site.face_down.as_mut())
            .unwrap_or(&mut site.card));
    }
    for u in &mut s.units {
        tag(u.copied_from.as_mut().unwrap_or(&mut u.card))
    }
    for a in &mut s.realm.artifacts {
        let original = s.realm.artifact_originals.iter_mut().find(|(id, _)| *id == a.id);
        tag(original.map_or(&mut a.card, |(_, card)| card))
    }
    for a in &mut s.realm.auras {
        let c = a.copied_from.as_mut().unwrap_or(&mut a.card);
        if a.animation.is_some()
            && let Some(u) = s.realm.units.iter().find(|u| u.id == a.id)
        {
            *c = u.physical_card()
        } else {
            tag(c)
        }
    }
    for f in &mut s.realm.animated_artifacts {
        if let Some(u) = s.realm.units.iter().find(|u| u.id == f.artifact.id) {
            let original = s.realm.artifact_originals.iter_mut().find(|(id, _)| *id == u.id);
            *original.map_or(&mut f.artifact.card, |(_, card)| card) = u.physical_card()
        }
    }
    let tokens = s
        .units
        .iter()
        .filter(|u| s.unit_is_token(u))
        .map(|u| u.id)
        .chain(
            s.artifacts
                .iter()
                .filter(|a| s.artifact_is_token(a))
                .map(|a| a.id),
        )
        .chain(s.auras.iter().filter(|a| s.aura_is_token(a)).map(|a| a.id))
        .collect();
    s.archive = Some(Box::new(Archive {
        next,
        turn: s.turn,
        sites: s.sites.iter().flatten().copied().collect(),
        units: s.archive_units(),
        artifacts: s.artifacts.to_vec(),
        auras: s.auras.to_vec(),
        forms: s.animated_artifacts.clone(),
        tokens,
        copies: s.copied_tokens.clone(),
        artifact_copies: s.artifact_copies.clone(),
        artifact_originals: s.artifact_originals.clone(),
        grants: (*s.abilities_layer).clone(),
        uses: s.artifact_used_turn.clone(),
        artifact_conjurers: s.artifact_conjurers.clone(),
        entries: s.artifact_entry_turns.clone(),
        counters: s.artifact_counters.clone(),
        aura_counters: s.aura_turn_counters.clone(),
        tapped_auras: s.tapped_auras.clone(),
    }))
}

// Only the tracked physical card may leave a private zone. Identical cards
// and the order of all other cards are untouched. Never search banishment.
fn retrieve(s: &mut GameState, c: CardId) -> bool {
    let same = |x: &CardId| x.1 == c.1 && *x == c;
    for p in &mut s.players {
        if let Some(i) = p.cemetery.iter().position(same) {
            p.remove_cemetery_card(i);
            return true;
        }
        if let Some(i) = p.hand.iter().position(same) {
            p.remove_hand_card(i);
            return true;
        }
        if let Some(i) = p.atlas.iter().position(same) {
            p.atlas.remove(i);
            p.forget_atlas_order();
            return true;
        }
        if let Some(i) = p.spellbook.iter().position(same) {
            p.spellbook.remove(i);
            p.forget_spellbook_order();
            return true;
        }
        if let Some(i) = p.collection.iter().position(same) {
            p.collection.remove(i);
            return true;
        }
    }
    false
}

fn restore_sites(s: &mut GameState, a: &Archive) {
    let mut returning = vec![];
    for &mut_site in &a.sites {
        let mut site = mut_site;
        let c = site.physical_card();
        // A saved foundation may have become part of a tower after capture.
        let nested = s.sites.iter_mut().flatten().find(|x| {
            x.foundation
                .and_then(|b| b.physical)
                .is_some_and(|(b, _)| b.1 == c.1)
        });
        let nested = nested.is_some_and(|tower| tower.foundation.take().is_some());
        let mut kept_base = false;
        if let Some(pos) = s
            .sites
            .iter()
            .position(|row| row.is_some_and(|x| x.physical_card().1 == c.1))
        {
            let current = s.sites[pos].take().unwrap();
            if current.foundation.and_then(|base| base.physical).is_some() {
                kept_base = true;
            }
        } else if !nested && !site.is_rubble && !c.def().is_token && !retrieve(s, c) {
            continue;
        }
        if let Some((base, _)) = site.foundation.and_then(|base| base.physical)
            && !kept_base
            && !retrieve(s, base)
        {
            site.foundation = None;
        }
        if site.combat_turn == Some(a.turn) {
            site.combat_turn = Some(s.turn)
        }
        if site.flight_turn == Some(a.turn) {
            site.flight_turn = Some(s.turn)
        }
        returning.push(site);
    }
    for site in returning {
        if let Some(old) = s.sites[site.sq as usize].replace(site)
            && !old.is_rubble
            && !old.physical_card().def().is_token
        {
            if let Some((base, owner)) = old.foundation.and_then(|base| base.physical) {
                s.players[owner as usize].banished.push(base);
            }
            s.players[old.owner as usize]
                .banished
                .push(old.physical_card());
        }
    }
}
fn merge<T: Copy>(current: &mut Vec<(u16, T)>, saved: &[(u16, T)], ids: &[u16]) {
    current.retain(|(id, _)| !ids.contains(id));
    current.extend(saved.iter().copied().filter(|(id, _)| ids.contains(id)));
}

fn aura_slot(s: &GameState, physical: CardId) -> Option<usize> {
    s.auras.iter().position(|a| a.copied_from.unwrap_or(a.card).1 == physical.1)
}

// Restore the non-unit form without generating a departure. Attachments are
// reconciled once, after all archived cards have their recorded identity.
fn remove_unit_form(s: &mut GameState, slot: usize) {
    let prior = s.units.remove(slot);
    s.remove_unit_components(prior.id);
    s.animated_artifacts.retain(|f| f.artifact.id != prior.id);
}

pub(crate) fn restore(s: &mut GameState, source: u16,banish_source:bool) {
    let Some(a) = s.archive.take() else {
        if banish_source {crate::effects::banish_minion(s, source, false);}
        return;
    };
    restore_sites(s, &a);
    let mut ids = vec![];
    // Forms are merged after the rows. Count their claims now, before taking
    // anything out of a private zone. Changing form keeps the same claim.
    let mut artifact_slots = s.remaining_artifact_slots();
    for row in a.units.iter().filter(|row| row.unit.id != source).cloned() {
        let mut u = row.unit;
        let c = u.physical_card();
        if let Some(i) = s.units.iter().position(|x| x.physical_card().1 == c.1) {
            if u.is_avatar {
                u.retain_player_life(&s.units[i]);
            }
            let prior = s.units[i].id;
            s.remove_unit_components(prior);
            s.units[i] = u;
        } else if !s.units.is_full() && s.unit_index(u.id).is_none() {
            if let Some(i) = s.artifacts.iter().position(|x| s.artifact_physical_card(x).1 == c.1) {
                s.artifacts.remove(i);
            } else if let Some(aura) = a.auras.iter().find(|aura| aura.id == u.id) {
                // An animation shares its physical card with the aura row.
                // Reserve both rows before returning a card from another zone.
                if aura_slot(s, c).is_none() {
                    if s.auras.is_full() || (!a.tokens.contains(&u.id) && !retrieve(s, c)) {
                        continue;
                    }
                    s.auras.push(*aura);
                }
            } else {
                let animated = a.forms.iter().any(|f| f.artifact.id == u.id);
                if animated && artifact_slots == 0 {
                    continue;
                }
                if !a.tokens.contains(&u.id) && !retrieve(s, c) {
                    continue;
                }
                artifact_slots -= usize::from(animated);
            }
            s.units.push(u);
        } else {
            continue;
        }
        s.restore_unit_components(row);
        ids.push(u.id);
    }
    for &item in &a.artifacts {
        let c = a.artifact_originals.iter().find_map(|&(id, card)| (id == item.id).then_some(card)).unwrap_or(item.card);
        if let Some(i) = s.artifacts.iter().position(|x| s.artifact_physical_card(x).1 == c.1) {
            s.artifacts[i] = item
        } else {
            let unit = s.units.iter().position(|x| x.physical_card().1 == c.1);
            let reserved = unit.is_some_and(|i| crate::ecs::animation::form(s, s.units[i].id).is_some());
            if !reserved && artifact_slots == 0 {
                continue;
            }
            if let Some(i) = unit {
                remove_unit_form(s, i);
            } else if !a.tokens.contains(&item.id) && !retrieve(s, c) {
                continue;
            }
            artifact_slots -= usize::from(!reserved);
            s.artifacts.push(item);
        }
        ids.push(item.id);
    }
    for &aura in &a.auras {
        let c = aura.copied_from.unwrap_or(aura.card);
        if aura.animation.is_some() && !ids.contains(&aura.id) {
            continue;
        }
        if let Some(i) = aura_slot(s, c) {
            let prior = s.auras[i];
            if prior.animation.is_some() && aura.animation.is_none()
                && let Some(slot) = s.unit_index(prior.id)
            {
                remove_unit_form(s, slot);
            }
            s.take_aura_tap(prior.id);
            s.auras[i] = aura
        } else if !s.auras.is_full()
            && (aura.animation.is_some() || a.tokens.contains(&aura.id) || retrieve(s, c))
        {
            s.auras.push(aura)
        } else {
            continue;
        }
        ids.push(aura.id);
    }
    // A newcomer carried into the picture stays where it was.
    let live: Vec<_> = s.units.iter().map(|u| u.id).collect();
    let detached =
        |id, carrier| !live.contains(&carrier) || (!ids.contains(&id) && ids.contains(&carrier));
    for u in &mut s.units {
        if u.carried_by.is_some_and(|id| detached(u.id, id)) {
            u.carried_by = None
        }
    }
    for item in &mut s.artifacts {
        if item.carried_by.is_some_and(|id| detached(item.id, id)) {
            item.carried_by = None
        }
    }
    s.animated_artifacts
        .retain(|f| !ids.contains(&f.artifact.id));
    s.animated_artifacts.extend(
        a.forms
            .iter()
            .filter(|f| ids.contains(&f.artifact.id))
            .cloned(),
    );
    for (now, saved) in [
        (&mut s.realm.copied_tokens, &a.copies),
        (&mut s.realm.artifact_copies, &a.artifact_copies),
        (&mut s.realm.tapped_auras, &a.tapped_auras),
    ] {
        now.retain(|id| !ids.contains(id));
        now.extend(saved.iter().copied().filter(|id| ids.contains(id)));
    }
    s.abilities_layer.restore(&a.grants, &ids, a.turn, s.turn);
    let realm = &mut s.realm;
    realm.artifact_originals.retain(|(id, _)| {
        !ids.contains(id)
            && (realm.artifacts.iter().any(|artifact| artifact.id == *id)
                || realm.animated_artifacts.iter().any(|form| form.artifact.id == *id))
    });
    realm.artifact_originals.extend(a.artifact_originals.iter().filter(|(id, _)| ids.contains(id)));
    // A recast artifact can have a different ID from the archived card.
    realm
        .artifact_conjurers
        .retain(|(id, _)| realm.artifacts.iter().any(|item| item.id == *id));
    merge(&mut realm.artifact_conjurers, &a.artifact_conjurers, &ids);
    merge(&mut s.artifact_used_turn, &a.uses, &ids);
    for (id, t) in &mut s.artifact_used_turn {
        if ids.contains(id) && *t == a.turn {
            *t = s.turn
        }
    }
    merge(&mut s.artifact_entry_turns, &a.entries, &ids);
    merge(&mut s.artifact_counters, &a.counters, &ids);
    merge(&mut s.aura_turn_counters, &a.aura_counters, &ids);
    s.archive = Some(a);
    if banish_source {crate::effects::banish_minion(s, source, false);}
}
