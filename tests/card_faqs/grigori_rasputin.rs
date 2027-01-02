//! Official FAQs for Grigori Rasputin.
use crate::support::*;

/// The allies that player 0 can banish to cast Rasputin, and where he would appear.
fn offerings(state: &GameState) -> Vec<(u16, Loc)> {
    offers(state, 0).into_iter().filter_map(|action| match action {
        Action::CastByBanishment { ally, dest, .. } => Some((ally, dest)),
        _ => None,
    }).collect()
}

/// FAQ, Grigori Rasputin: "you can only choose an ally in the realm to be banished by Rasputin's ability."
#[test]
fn an_evil_card_in_the_hand_or_cemetery_cannot_be_banished() {
    let mut state = realm();
    state.players[0].cemetery.extend([card("Grigori Rasputin"), card("Hellhounds")]);
    hold(&mut state, 0, "Hellhounds");
    put(&mut state, "Hellhounds", 1, at(18, Surface));
    assert!(offerings(&state).is_empty());
    let ally = put(&mut state, "Hellhounds", 0, at(18, Surface));
    assert_eq!(offerings(&state), [(ally, at(18, Surface))]);
}

/// FAQ, Grigori Rasputin: the ally "may be anywhere and not limited to your own sites." "Rasputin gains the printed
/// power and abilities of the ally. Resolve Genesis abilities", and "finally, the Banished ally is actually removed".
#[test]
fn the_ally_stays_until_the_borrowed_genesis_has_resolved() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Grigori Rasputin"));
    let imp = put(&mut state, "Vile Imp", 0, at(18, Surface));
    unit_mut(&mut state, imp).power_mod = 1;
    let enemy = put(&mut state, "Brown Bears", 1, at(19, Surface));
    act_on(&mut state, 0, |action| matches!(action, Action::CastByBanishment { ally, .. } if *ally == imp));
    let rasputin = named(&state, "Grigori Rasputin");
    assert_eq!((unit(&state, rasputin).sq, unit(&state, rasputin).region), (18, Surface));
    assert!(state.has_pending_response(), "the Imp's Genesis asks for a target");
    assert!(alive(&state, imp));
    assert!(state.players[0].banished.is_empty());
    act(&mut state, 0, Action::ChooseEntity { entity_id: Some(enemy) });
    assert_eq!(unit(&state, enemy).damage, 2);
    assert!(!state.has_pending_response());
    assert!(!alive(&state, imp));
    assert_eq!(state.players[0].banished, [card("Vile Imp")]);
    assert_eq!(state.unit_power(unit(&state, rasputin)), 4, "2 and the Imp's printed 2");
}

fn inherit(state: &mut GameState, name: &str, ally: u16) -> u16 {
    if name == "Vivien the Enchantress" {
        put(state, "Grigori Rasputin", 1, at(18, Surface));
    }
    state.players[0].cemetery.push(card(name));
    let avatar = state.players[0].avatar_unit_id;
    act_on(state, 0, |action| {
        matches!(action, Action::CastByBanishment { ally: id, caster_id, .. }
            if *id == ally && *caster_id == avatar)
    });
    named(state, name)
}

#[test]
fn borrowed_slobbermaw_cannot_sacrifice_the_ally_being_banished() {
    for (name, second) in [
        ("Grigori Rasputin", false),
        ("Grigori Rasputin", true),
        ("Vivien the Enchantress", false),
    ] {
        let mut state = realm();
        let ally = put(&mut state, "Slobbermaw", 0, at(6, Surface));
        let other = second.then(|| put(&mut state, "Slobbermaw", 0, at(7, Surface)));
        let host = inherit(&mut state, name, ally);
        assert!(alive(&state, ally));
        let choices = offers(&state, 0);
        assert!(!choices.contains(&Action::ChooseEntity {
            entity_id: Some(ally)
        }));
        assert_eq!(choices.len(), if second { 3 } else { 2 });
        for victim in [None, Some(host)].into_iter().chain(other.map(Some)) {
            let mut end = state.clone();
            let avatar = end.players[0].avatar_unit_id;
            let life = unit(&end, avatar).life;
            act(&mut end, 0, Action::ChooseEntity { entity_id: victim });
            assert!(!end.has_pending_response());
            assert_eq!(end.players[0].banished, [card("Slobbermaw")]);
            assert!(!alive(&end, ally));
            assert_eq!(alive(&end, host), victim != Some(host));
            if let Some(id) = other {
                assert_eq!(alive(&end, id), victim != other);
            }
            assert_eq!(
                unit(&end, avatar).life,
                life - if victim.is_none() { 4 } else { 0 }
            );
        }
    }
}

#[test]
fn borrowed_crones_skip_the_choice_without_another_minion_here() {
    for name in ["Grigori Rasputin", "Vivien the Enchantress"] {
        let mut state = realm_for("Corruptor", "Sorcerer");
        let ally = put(&mut state, "Cauldron Crones", 0, at(6, Surface));
        inherit(&mut state, name, ally);
        assert!(!state.has_pending_response(), "{:?}", offers(&state, 0));
        assert_eq!(state.players[0].banished, [card("Cauldron Crones")]);
        assert!(state.players[0].hand.is_empty());
    }
}

#[test]
fn borrowed_crones_can_sacrifice_a_different_minion_here_or_decline() {
    for name in ["Grigori Rasputin", "Vivien the Enchantress"] {
        let mut state = realm_for("Corruptor", "Sorcerer");
        let ally = put(&mut state, "Cauldron Crones", 0, at(6, Surface));
        let other = put(&mut state, "Foot Soldier", 0, at(6, Surface));
        inherit(&mut state, name, ally);
        // Vivien also has the Crones' printed ability while they are a Spellcaster in the realm.
        let triggers = if name == "Vivien the Enchantress" {
            2
        } else {
            1
        };
        for sacrifice_at in 0..=triggers {
            let mut end = state.clone();
            for trigger in 0..triggers {
                assert!(alive(&end, ally));
                assert_eq!(offers(&end, 0).len(), 2);
                let entity_id = (trigger == sacrifice_at).then_some(other);
                act(&mut end, 0, Action::ChooseEntity { entity_id });
                if entity_id.is_some() {
                    break;
                }
            }
            assert!(!end.has_pending_response());
            assert_eq!(end.players[0].banished, [card("Cauldron Crones")]);
            assert_eq!(alive(&end, other), sacrifice_at == triggers);
            assert_eq!(
                end.players[0].hand.len(),
                usize::from(sacrifice_at < triggers)
            );
        }
    }
}
