use sorcery_engine::{
    actions::expand_actions_with,
    cards::{CardId, card_by_name},
    effects::NoopRegistry,
    engine::{Action, DeckSpec, apply_action_with, create_game_in_format},
    grid::Region,
    state::{Artifact, GameFormat, GameState, Phase, Site},
};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn play(s: &mut GameState, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(s, 0, action, &NoopRegistry, &mut vec![])
}

#[test]
fn exceptional_site_replaces_only_the_granting_site_and_spends_one_copy() {
    let old = card("Ersatz Platz");
    let site = card("Cornerstone");
    let deck = DeckSpec {
        avatar: card("Avatar of Air"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![site, site, card("Valley")],
    };
    let mut s = create_game_in_format([deck.clone(), deck], 11, 0, GameFormat::Constructed);
    s.turn = 3;
    s.phase = Phase::Main;
    s.sites[6] = Some(Site::played(old, 0, 6));
    s.sites[7] = Some(Site::played(old, 1, 7));
    let action = Action::PlayCollectionSite { card: site, sq: 6 };
    let actions = expand_actions_with(&s, 0, &NoopRegistry);
    assert_eq!(
        actions
            .iter()
            .filter(|a| matches!(a, Action::PlayCollectionSite { .. }))
            .count(),
        1
    );
    assert!(actions.contains(&action));
    for (card, sq) in [
        (card("Valley"), 6),
        (site, 7),
        (site, 255),
        (CardId(u16::MAX), 6),
    ] {
        assert!(play(&mut s, Action::PlayCollectionSite { card, sq }).is_err());
    }
    assert!(!s.avatar_of(0).unwrap().tapped);
    assert_eq!(s.players[0].collection.len(), 3);
    let mut stale = s.clone();
    stale.sites[6].as_mut().unwrap().silenced = true;
    assert!(play(&mut stale, action).is_err());
    assert!(stale.players[0].banished.is_empty());
    let mut taxed = s.clone();
    taxed.sites[5] = Some(Site::played(card("Bureau of Occult Control"), 1, 5));
    let mana = taxed.available_mana(0);
    taxed.pay_mana(0, mana as u8);
    assert!(play(&mut taxed, action).is_err());
    taxed.gain_mana(0, 2);
    play(&mut taxed, action).unwrap();
    assert_eq!(taxed.available_mana(0), 0);
    play(&mut s, action).unwrap();
    assert!(s.avatar_of(0).unwrap().tapped);
    assert_eq!(s.players[0].collection, vec![site, card("Valley")]);
    assert_eq!(s.players[0].banished, vec![old]);
    assert_eq!(s.sites[6].unwrap().card, site);
    assert!(play(&mut s, action).is_err());
}

#[test]
fn the_immortal_throne_counts_a_site_played_from_the_collection() {
    let site = card("Cornerstone");
    let deck = DeckSpec { avatar: card("Avatar of Air"), atlas: vec![], spellbook: vec![card("Zap!"); 9], collection: vec![site] };
    let mut s = create_game_in_format([deck.clone(), deck], 11, 0, GameFormat::Constructed);
    s.turn = 3;
    s.phase = Phase::Main;
    s.sites[6] = Some(Site::played(card("Ersatz Platz"), 0, 6));
    s.artifacts.push(Artifact {
        id: 900, card: card("The Immortal Throne"), owner: 0, controller: 0, sq: 6, region: Region::Surface,
        carried_by: None, tapped: false, facing: 0,
    });
    play(&mut s, Action::PlayCollectionSite { card: site, sq: 6 }).unwrap();
    assert!(expand_actions_with(&s, 0, &NoopRegistry).contains(&Action::DeclareDrawSplit { sites: 0 }));
}
