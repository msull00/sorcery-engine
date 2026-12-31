use sorcery_engine::actions::expand_actions_without_hooks;
use sorcery_engine::cards::{Keywords, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, HandChoice, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn realm(spell: &str) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card_by_name("Elementalist").unwrap(),
        spellbook: vec![card_by_name("Zap!").unwrap(); 10],
        atlas: vec![card_by_name("Valley").unwrap(); 10],
    };
    let mut state = create_game_in_format([deck(), deck()], 17, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.players[0].hand.clear();
    state.players[0].hand.push(card_by_name(spell).unwrap());
    state.gain_mana(0, 12);
    let pond = card_by_name("Pond").unwrap();
    let obs = card_by_name("Observatory").unwrap();
    let vol = card_by_name("Active Volcano").unwrap();
    let valley = card_by_name("Valley").unwrap();
    for (square, slot) in state.sites.iter_mut().enumerate() {
        let card = match square {
            0..=3 => pond,
            4..=6 => obs,
            7..=9 => vol,
            _ => valley,
        };
        *slot = Some(Site::played(card, 0, square as u8));
    }
    state.sites[10] = Some(Site::played(card_by_name("Cornerstone").unwrap_or(valley), 0, 10));
    state.sites[11] = Some(Site::played(card_by_name("Cornerstone").unwrap_or(valley), 0, 11));
    let av0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av0].sq = 0;
    state
}

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(
        state,
        player,
        action,
        &StaticScriptRegistry::build(),
        &mut Vec::new(),
    )
}

fn cast(state: &mut GameState, target_sq: Option<u8>, target_unit: Option<u16>) {
    let caster_id = state.players[0].avatar_unit_id;
    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq,
        target_unit,
    };
    assert!(expand_actions_without_hooks(state, 0).contains(&action));
    apply(state, 0, action).unwrap();
}

fn end_turn(state: &mut GameState) {
    apply(state, 0, Action::EndTurn).unwrap();
}

fn spawn_artifact(
    state: &mut GameState,
    name: &str,
    owner: u8,
    sq: u8,
    carried_by: Option<u16>,
) {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card_by_name(name).unwrap(),
        owner,
        controller: owner,
        sq,
        region: Region::Surface,
        carried_by,
        tapped: false,
        facing: 0,
    });
}

fn cast_unit(state: &mut GameState, target_unit: u16) {
    let sq = state.units[state.unit_index(target_unit).unwrap()].sq;
    cast(state, Some(sq), Some(target_unit));
}

#[test]
fn ash_of_effort_sacrifices_allied_site_and_draws_three_sites() {
    let mut state = realm("Ash of Effort");
    state.sites[5] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 5));
    let caster_id = state.players[0].avatar_unit_id;
    let illegal = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: Some(5),
        target_unit: None,
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&illegal));
    let atlas_before = state.players[0].atlas.len();
    cast(&mut state, Some(1), None);
    assert!(state.sites[1].unwrap().is_rubble);
    assert_eq!(state.players[0].atlas.len(), atlas_before - 3);
    assert_eq!(state.players[0].hand.len(), 3);
}

#[test]
fn attack_by_night_drops_enemy_artifacts_and_grants_strike_first() {
    let mut state = realm("Attack by Night");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 2, Region::Surface).unwrap();
    spawn_artifact(&mut state, "Sword and Shield", 1, 2, Some(enemy));

    cast(&mut state, None, None);
    assert!(state.artifacts[0].carried_by.is_none());
    let ally_unit = &state.units[state.unit_index(ally).unwrap()];
    assert!(state.unit_keywords(ally_unit).has(Keywords::STRIKE_FIRST));
    end_turn(&mut state);
    let ally_unit = &state.units[state.unit_index(ally).unwrap()];
    assert!(!state.unit_keywords(ally_unit).has(Keywords::STRIKE_FIRST));
}

#[test]
fn betrayal_excludes_avatars() {
    let state = realm("Betrayal");
    let enemy = state.players[1].avatar_unit_id;
    assert!(!expand_actions_without_hooks(&state, 0).iter().any(|a| matches!(a,
        Action::CastMagic { hand_idx: 0, target_unit: Some(id), .. } if *id == enemy)));
}

#[test]
fn betrayal_takes_temporary_control_and_untaps_enemy_minion() {
    let mut state = realm("Betrayal");
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let idx = state.unit_index(enemy).unwrap();
    state.units[idx].tapped = true;

    cast(&mut state, None, Some(enemy));
    let idx = state.unit_index(enemy).unwrap();
    assert_eq!(state.units[idx].controller, 0);
    assert!(!state.units[idx].tapped);

    end_turn(&mut state);
    let idx = state.unit_index(enemy).unwrap();
    assert_eq!(state.units[idx].controller, 1);
}

#[test]
fn blasphemy_damages_sites_destroys_artifact_taps_and_skips_untap() {
    let mut state = realm("Blasphemy");
    let m0 = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    state.sites[6] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 6));
    let m1 = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    spawn_artifact(&mut state, "Sword and Shield", 0, 1, None);
    let life_before = state.units[state.unit_index(state.players[0].avatar_unit_id).unwrap()].life;

    cast(&mut state, None, None);
    assert!(state.artifacts.is_empty());
    assert_eq!(
        state.units[state.unit_index(state.players[0].avatar_unit_id).unwrap()].life,
        life_before - 1
    );
    let u0 = &state.units[state.unit_index(m0).unwrap()];
    let u1 = &state.units[state.unit_index(m1).unwrap()];
    assert!(u0.tapped && u0.skip_untap);
    assert!(u1.tapped && u1.skip_untap);
    end_turn(&mut state);
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    assert!(state.units[state.unit_index(m0).unwrap()].tapped);
}

#[test]
fn bless_wards_nearby_minion_or_site() {
    let mut state = realm("Bless");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    cast(&mut state, None, Some(ally));
    assert!(state.units[state.unit_index(ally).unwrap()].ward);

    let mut state2 = realm("Bless");
    cast(&mut state2, Some(1), None);
    assert!(state2.sites[1].unwrap().ward);
}

#[test]
fn buried_alive_allows_any_ally_to_burrow_adjacent_minion() {
    let mut state = realm("Buried Alive");
    let ally_caster = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let burrower = summon_token_at(&mut state, "Cave Trolls", 1, 2, Region::Surface).unwrap();
    state.sites[2] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 2));

    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id: ally_caster,
        target_sq: None,
        target_unit: Some(burrower),
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&action));
    apply(&mut state, 0, action).unwrap();
    assert_eq!(
        state.units[state.unit_index(burrower).unwrap()].region,
        Region::Underground
    );
}

#[test]
fn charge_grants_temporary_charge_to_ally() {
    let mut state = realm("Charge");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    cast_unit(&mut state, ally);
    assert!(state.unit_keywords(&state.units[state.unit_index(ally).unwrap()]).has(Keywords::CHARGE));
    end_turn(&mut state);
    assert!(!state.unit_keywords(&state.units[state.unit_index(ally).unwrap()]).has(Keywords::CHARGE));
}

#[test]
fn deathwish_halves_each_avatar_maximum_life() {
    let mut state = realm("Deathwish");
    cast(&mut state, None, None);
    for p in 0..2 {
        let av = state.avatar_of(p).unwrap();
        assert_eq!(av.max_life(), 10);
        assert_eq!(av.life, 10);
    }
}

#[test]
fn degradation_transforms_mortal_into_foot_soldier_token() {
    let mut state = realm("Degradation");
    let mortal = summon_token_at(&mut state, "Apprentice Wizard", 1, 1, Region::Surface).unwrap();
    cast(&mut state, None, Some(mortal));
    let u = &state.units[state.unit_index(mortal).unwrap()];
    assert_eq!(u.card.def().name, "Foot Soldier");
}

#[test]
fn disintegrate_banishes_nearby_minion_and_carried_cargo() {
    let mut state = realm("Disintegrate");
    let victim = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    spawn_artifact(&mut state, "Sword and Shield", 1, 1, Some(victim));
    let cem_before = state.players[1].cemetery.len();
    cast(&mut state, None, Some(victim));
    assert!(state.unit_index(victim).is_none());
    assert!(state.artifacts.is_empty());
    assert_eq!(state.players[1].cemetery.len(), cem_before);
}

#[test]
fn dredge_and_exhume_surface_or_unburrow_and_summon_two_skeletons() {
    let mut state = realm("Dredge");
    let sub = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Underwater).unwrap();
    cast(&mut state, Some(1), None);
    assert_eq!(state.units[state.unit_index(sub).unwrap()].region, Region::Surface);
    let skeletons = state
        .units
        .iter()
        .filter(|u| u.sq == 1 && u.card.def().name == "Skeleton")
        .count();
    assert_eq!(skeletons, 2);

    let mut state2 = realm("Exhume");
    let bur = summon_token_at(&mut state2, "Foot Soldier", 1, 6, Region::Underground).unwrap();
    cast(&mut state2, Some(6), None);
    assert_eq!(state2.units[state2.unit_index(bur).unwrap()].region, Region::Surface);
    let skeletons2 = state2
        .units
        .iter()
        .filter(|u| u.sq == 6 && u.card.def().name == "Skeleton")
        .count();
    assert_eq!(skeletons2, 2);
}

#[test]
fn fade_grants_stealth_and_draws_on_enemy_site() {
    let mut state = realm("Fade");
    state.sites[5] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 5));
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 5, Region::Surface).unwrap();
    cast(&mut state, None, Some(ally));
    assert!(state.units[state.unit_index(ally).unwrap()].stealth);
    apply(&mut state, 0, Action::DeclareDrawSplit { sites: 0 }).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    assert_eq!(state.players[0].hand.len(), 1);
}

#[test]
fn fatality_kills_only_wounded_minions() {
    let mut state = realm("Fatality");
    let healthy = summon_token_at(&mut state, "Bosk Troll", 1, 1, Region::Surface).unwrap();
    let wounded = summon_token_at(&mut state, "Bosk Troll", 1, 2, Region::Surface).unwrap();
    let wounded_idx = state.unit_index(wounded).unwrap();
    state.units[wounded_idx].damage = 1;
    let caster_id = state.players[0].avatar_unit_id;
    let illegal = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: None,
        target_unit: Some(healthy),
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&illegal));
    cast(&mut state, None, Some(wounded));
    assert!(state.unit_index(wounded).is_none());
    assert!(state.unit_index(healthy).is_some());
}

#[test]
fn four_fat_frogs_summons_frog_tokens() {
    let mut state = realm("Four Fat Frogs");
    cast(&mut state, Some(1), None);
    assert_eq!(
        state.units.iter().filter(|u| u.sq == 1 && u.card.def().name == "Frog").count(),
        4
    );

    let frog = state.units.iter().find(|u| u.card.def().name == "Frog").unwrap();
    assert_eq!((state.unit_attack(frog), state.unit_defence(frog)), (0, 0));
    let (id, card) = (frog.id, frog.card);
    sorcery_engine::effects::kill_minion(&mut state, id);
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(state.unit_index(id).is_none());
    assert!(!state.players[0].cemetery.contains(&card));
}

#[test]
fn tokens_a_spell_summons_enter_their_site() {
    // Bottomless Pit kills each non-Airborne minion that enters it.
    let pit = |spell: &str, sq: usize| {
        let mut state = realm(spell);
        state.sites[sq] = Some(Site::played(card_by_name("Bottomless Pit").unwrap(), 0, sq as u8));
        state
    };
    // Tokens that enter together trigger the site at once, so the site's player orders the triggers.
    let settle = |state: &mut GameState| {
        while let Some(action) = expand_actions_without_hooks(state, 0)
            .into_iter()
            .find(|action| matches!(action, Action::OrderSummonSite { .. }))
        {
            apply(state, 0, action).unwrap();
        }
    };
    let tokens = |state: &GameState, name: &str, sq: u8| {
        state.units.iter().filter(|u| u.is_alive() && u.sq == sq && u.card.def().name == name).count()
    };

    let mut frogs = pit("Four Fat Frogs", 6);
    cast(&mut frogs, Some(6), None);
    settle(&mut frogs);
    assert_eq!(tokens(&frogs, "Frog", 6), 0);

    let mut gift = pit("Gift of the Frog", 6);
    let ally = summon_token_at(&mut gift, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    cast(&mut gift, None, Some(ally));
    assert_eq!(tokens(&gift, "Frog", 6), 0);
    assert!(gift.unit_index(ally).is_some(), "it was already there");
    assert_eq!(gift.players[0].hand.len(), 1);

    let mut exhume = pit("Exhume", 6);
    cast(&mut exhume, Some(6), None);
    settle(&mut exhume);
    assert_eq!(tokens(&exhume, "Skeleton", 6), 0);

    let mut ambush = pit("Undead Ambush", 7);
    let enemy = summon_token_at(&mut ambush, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    cast_unit(&mut ambush, enemy);
    assert_eq!([1, 5, 7, 11].map(|sq| tokens(&ambush, "Skeleton", sq)), [1, 1, 0, 1]);

    for (state, spell) in
        [(&frogs, "Four Fat Frogs"), (&gift, "Gift of the Frog"), (&exhume, "Exhume"), (&ambush, "Undead Ambush")]
    {
        let spell = card_by_name(spell).unwrap();
        assert_eq!(state.players[0].cemetery.iter().filter(|&&c| c == spell).count(), 1);
        assert!(expand_actions_without_hooks(state, 0).contains(&Action::EndTurn), "nothing is left to choose");
    }
}

#[test]
fn gift_of_the_frog_draws_after_the_frog_enters() {
    // Troll Bridge asks for a discard. The card Gift draws isn't in hand yet.
    let mut state = realm("Gift of the Frog");
    state.sites[6] = Some(Site::played(card_by_name("Troll Bridge").unwrap(), 1, 6));
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    cast(&mut state, None, Some(ally));
    assert!(!expand_actions_without_hooks(&state, 0).iter().any(|action| {
        matches!(action, Action::ChooseHandCard { choice: HandChoice::Discard { .. } })
    }));
    while let Some(action) = expand_actions_without_hooks(&state, 0)
        .into_iter()
        .find(|action| matches!(action, Action::ChooseHandCard { .. }))
    {
        apply(&mut state, 0, action).unwrap();
    }
    assert!(!state.units.iter().any(|u| u.is_alive() && u.card.def().name == "Frog"));
    assert_eq!(state.players[0].hand.len(), 1);
}

#[test]
fn ordinary_magic_offers_unoccupied_sites_and_rejects_void() {
    let mut state = realm("Geyser");
    state.sites[8] = None;
    let caster_id = state.players[0].avatar_unit_id;
    let target = |sq| Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: Some(sq), target_unit: None,
    };
    let actions = expand_actions_without_hooks(&state, 0);
    assert!(actions.contains(&target(6)));
    assert!(!actions.contains(&target(8)));
    assert!(apply(&mut state, 0, target(8)).is_err());
    assert_eq!(state.players[0].hand.len(), 1);
    apply(&mut state, 0, target(6)).unwrap();
}

#[test]
fn ordinary_magic_rejects_an_enemy_supplied_for_an_allied_target() {
    let mut state = realm("Charge");
    let enemy = state.players[1].avatar_unit_id;
    let action = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id,
        target_sq: Some(state.units[state.unit_index(enemy).unwrap()].sq),
        target_unit: Some(enemy),
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&action));
    assert!(apply(&mut state, 0, action).is_err());
    assert_eq!(state.players[0].hand.len(), 1);
}

#[test]
fn geyser_floods_site_grants_airborne_and_draws() {
    let mut state = realm("Geyser");
    let minion = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    cast(&mut state, Some(6), None);
    apply(&mut state, 0, Action::DeclareDrawSplit { sites: 0 }).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    assert!(state.sites[6].unwrap().temporary_flood_at.is_some());
    assert!(state.unit_keywords(&state.units[state.unit_index(minion).unwrap()]).has(Keywords::AIRBORNE));
    assert_eq!(state.players[0].hand.len(), 1);
    end_turn(&mut state);
    assert!(state.sites[6].unwrap().temporary_flood_at.is_none());
}

#[test]
fn gifts_of_frog_serpent_and_wolf_apply_and_draw_spell() {
    let mut s1 = realm("Gift of the Frog");
    let a1 = summon_token_at(&mut s1, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    cast(&mut s1, None, Some(a1));
    assert_eq!(s1.units.iter().filter(|u| u.sq == 1 && u.card.def().name == "Frog").count(), 1);
    assert_eq!(s1.players[0].hand.len(), 1);

    let mut s2 = realm("Gift of the Serpent");
    let a2 = summon_token_at(&mut s2, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    cast(&mut s2, None, Some(a2));
    assert!(s2.unit_keywords(&s2.units[s2.unit_index(a2).unwrap()]).has(Keywords::LETHAL));
    assert_eq!(s2.players[0].hand.len(), 1);

    let mut s3 = realm("Gift of the Wolf");
    let a3 = summon_token_at(&mut s3, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    cast(&mut s3, None, Some(a3));
    assert_eq!(s3.units[s3.unit_index(a3).unwrap()].temp_power, 2);
    assert_eq!(s3.players[0].hand.len(), 1);
}

#[test]
fn gigantism_invigorate_and_necropotence_buff_allies() {
    let mut s1 = realm("Gigantism");
    let a1 = summon_token_at(&mut s1, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    cast_unit(&mut s1, a1);
    assert_eq!(s1.units[s1.unit_index(a1).unwrap()].temp_power, 6);

    let mut s2 = realm("Invigorate");
    let av_idx = s2.unit_index(s2.players[0].avatar_unit_id).unwrap();
    s2.units[av_idx].life = 15;
    let a2 = summon_token_at(&mut s2, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    cast_unit(&mut s2, a2);
    assert_eq!(s2.units[s2.unit_index(a2).unwrap()].temp_power, 3);
    assert_eq!(s2.avatar_of(0).unwrap().life, 18);

    let mut s3 = realm("Necropotence");
    let u3 = summon_token_at(&mut s3, "Skeleton", 0, 1, Region::Surface).unwrap();
    cast(&mut s3, None, Some(u3));
    assert_eq!(s3.units[s3.unit_index(u3).unwrap()].temp_power, 3);
}

#[test]
fn grievous_insult_silences_taps_and_draws_spell() {
    let mut state = realm("Grievous Insult");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 0, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id: ally,
        target_sq: None,
        target_unit: Some(enemy),
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&action));
    apply(&mut state, 0, action).unwrap();
    let e = &state.units[state.unit_index(enemy).unwrap()];
    assert!(e.silenced && e.tapped);
    assert_eq!(state.players[0].hand.len(), 1);
    end_turn(&mut state);
    assert!(!state.units[state.unit_index(enemy).unwrap()].silenced);
}

#[test]
fn harvest_festival_summons_townsfolk_from_collection() {
    let mut state = realm("Harvest Festival");
    state.players[0].collection.push(card_by_name("Eltham Townsfolk").unwrap());
    state.players[0].collection.push(card_by_name("Serava Townsfolk").unwrap());
    cast(&mut state, Some(1), None);
    assert!(state.players[0].collection.is_empty());
    assert!(state.units.iter().any(|u| u.sq == 1 && u.card.def().name == "Eltham Townsfolk"));
    assert!(state.units.iter().any(|u| u.sq == 1 && u.card.def().name == "Serava Townsfolk"));

    // A second copy of one name cannot stand in for the missing other name.
    for name in ["Serava Townsfolk", "Eltham Townsfolk"] {
        let mut state = realm("Harvest Festival");
        let card = card_by_name(name).unwrap();
        state.players[0].collection.extend([card, card]);
        cast(&mut state, Some(1), None);
        assert_eq!(state.players[0].collection.as_slice(), &[card]);
        assert_eq!(state.units.iter().filter(|u| u.sq == 1 && u.card == card).count(), 1);
    }
}

#[test]
fn kiss_of_death_allows_spirit_or_undead_to_kill_minion_here() {
    let mut state = realm("Kiss of Death");
    let undead = summon_token_at(&mut state, "Skeleton", 0, 1, Region::Surface).unwrap();
    let victim = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id: undead,
        target_sq: None,
        target_unit: Some(victim),
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&action));
    apply(&mut state, 0, action).unwrap();
    assert!(state.unit_index(victim).is_none());
}

#[test]
fn lash_deals_one_damage_and_untaps_nearby_minion() {
    let mut state = realm("Lash");
    let m = summon_token_at(&mut state, "Bosk Troll", 0, 1, Region::Surface).unwrap();
    let m_idx = state.unit_index(m).unwrap();
    state.units[m_idx].tapped = true;
    cast(&mut state, None, Some(m));
    let u = &state.units[state.unit_index(m).unwrap()];
    assert_eq!(u.damage, 1);
    assert!(!u.tapped);
}

#[test]
fn mad_dash_draws_card_and_grants_movement_bonus() {
    use sorcery_engine::grid::Loc;
    use sorcery_engine::movement::MovePath;
    let mut state = realm("Mad Dash");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let ally_idx = state.unit_index(ally).unwrap();
    state.units[ally_idx].entered_turn = 1;
    let range = |s: &GameState| s.movement_range(&s.units[s.unit_index(ally).unwrap()]);
    let base = range(&state);
    cast(&mut state, None, None);
    assert_eq!(range(&state), base);
    apply(&mut state, 0, Action::DeclareDrawSplit { sites: 0 }).unwrap();
    assert_eq!(range(&state), base);
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    assert_eq!(state.players[0].hand.len(), 1);
    assert_eq!(range(&state), base);
    apply(&mut state, 0, Action::ChooseUnit { unit_id: ally }).unwrap();
    assert_eq!(range(&state), base + 1);
    let two_steps = MovePath::from_steps(&[
        Loc { sq: 2, region: Region::Surface },
        Loc { sq: 3, region: Region::Surface },
    ])
    .unwrap();
    apply(
        &mut state,
        0,
        Action::MoveByPath {
            unit_id: ally,
            path: two_steps,
            attack: None,
        },
    )
    .unwrap();
    assert_eq!(state.units[state.unit_index(ally).unwrap()].sq, 3);
    end_turn(&mut state);
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    let two_back = MovePath::from_steps(&[
        Loc { sq: 2, region: Region::Surface },
        Loc { sq: 1, region: Region::Surface },
    ])
    .unwrap();
    assert!(apply(
        &mut state,
        0,
        Action::MoveByPath {
            unit_id: ally,
            path: two_back,
            attack: None,
        },
    )
    .is_err());
}

#[test]
fn power_of_flight_grants_airborne_until_next_turn_and_draws_spell() {
    let mut state = realm("Power of Flight");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    cast(&mut state, None, Some(ally));
    assert!(state.unit_keywords(&state.units[state.unit_index(ally).unwrap()]).has(Keywords::AIRBORNE));
    assert_eq!(state.players[0].hand.len(), 1);
    end_turn(&mut state);
    assert!(state.unit_keywords(&state.units[state.unit_index(ally).unwrap()]).has(Keywords::AIRBORNE));
}

#[test]
fn powerwish_sacrifices_all_minions_and_buffs_avatars() {
    let mut state = realm("Powerwish");
    summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    summon_token_at(&mut state, "Foot Soldier", 0, 2, Region::Surface).unwrap();
    summon_token_at(&mut state, "Foot Soldier", 1, 3, Region::Surface).unwrap();
    for minion in state.units.iter_mut().filter(|unit| !unit.is_avatar) {
        minion.ward = true;
    }
    cast(&mut state, None, None);
    assert!(state.units.iter().all(|u| u.is_avatar));
    assert_eq!(state.avatar_of(0).unwrap().power_mod, 2);
    assert_eq!(state.avatar_of(1).unwrap().power_mod, 1);
}

#[test]
fn raze_destroys_allied_site_and_artifacts_there() {
    let mut state = realm("Raze");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    spawn_artifact(&mut state, "Sword and Shield", 0, 1, None);
    cast_unit(&mut state, ally);
    assert!(state.sites[1].unwrap().is_rubble);
    assert!(state.artifacts.is_empty());
}

#[test]
fn rescue_returns_minion_from_cemetery_to_hand() {
    let mut state = realm("Rescue");
    let minion = card_by_name("Bosk Troll").unwrap();
    state.players[0].cemetery.push(minion);
    cast(&mut state, None, Some(0));
    assert!(state.players[0].cemetery.contains(&card_by_name("Rescue").unwrap()));
    assert!(!state.players[0].cemetery.contains(&minion));
    assert!(state.players[0].hand.contains(&minion));
}

#[test]
fn satanic_panic_kills_all_demons_and_target_minion() {
    let mut state = realm("Satanic Panic");
    let demon = summon_token_at(&mut state, "Pith Imp", 1, 1, Region::Surface).unwrap();
    let other = summon_token_at(&mut state, "Foot Soldier", 1, 2, Region::Surface).unwrap();
    cast(&mut state, None, Some(other));
    assert!(state.unit_index(demon).is_none());
    assert!(state.unit_index(other).is_none());
}

#[test]
fn casting_at_artifacts_uses_only_visible_identities_not_the_first_row() {
    let mut state = realm("Shatter");
    let hidden = summon_token_at(&mut state, "Field Laborers", 1, 1, Region::Surface).unwrap();
    let i = state.unit_index(hidden).unwrap();
    state.units[i].stealth = true;
    for carrier in [Some(hidden), None, None] {
        spawn_artifact(&mut state, "Sword and Shield", 1, 1, carrier);
    }
    let caster_id = state.players[0].avatar_unit_id;
    let target = |target_unit| Action::CastMagic {
        caster_id, hand_idx: 0, target_sq: Some(1), target_unit,
    };
    let actions = expand_actions_without_hooks(&state, 0);
    let [hidden, first, second] = [0, 1, 2].map(|i| state.artifacts[i].id);
    assert!(!actions.contains(&target(Some(hidden))));
    assert!(actions.contains(&target(Some(first))));
    assert!(actions.contains(&target(Some(second))));
    assert!(apply(&mut state, 0, target(None)).is_err());
    assert!(apply(&mut state, 0, target(Some(hidden))).is_err());
    apply(&mut state, 0, target(Some(second))).unwrap();
    assert_eq!(state.artifacts.iter().map(|a| a.id).collect::<Vec<_>>(), [hidden, first]);
}

#[test]
fn shatter_destroys_nearby_artifact_or_disabled_minion() {
    let mut state = realm("Shatter");
    spawn_artifact(&mut state, "Sword and Shield", 1, 1, None);
    let caster_id = state.players[0].avatar_unit_id;
    apply(&mut state, 0, Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: Some(1), target_unit: None,
    }).unwrap();
    assert!(state.artifacts.is_empty());

    let mut state2 = realm("Shatter");
    let disabled = summon_token_at(&mut state2, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let dis_idx = state2.unit_index(disabled).unwrap();
    state2.units[dis_idx].disabled = true;
    cast(&mut state2, None, Some(disabled));
    assert!(state2.unit_index(disabled).is_none());
}

#[test]
fn stone_rain_repeats_damage_for_each_site_in_hand() {
    let mut state = realm("Stone Rain");
    state.players[0].hand.push(card_by_name("Valley").unwrap());
    state.players[0].hand.push(card_by_name("Pond").unwrap());
    let troll = summon_token_at(&mut state, "Bosk Troll", 1, 1, Region::Surface).unwrap();
    cast(&mut state, Some(1), None);
    assert!(state.unit_index(troll).is_none());
}

// "Deal 1 damage to everything atop it, repeating for each site in your hand": each repeat is its own damage.
#[test]
fn stone_rain_breaks_a_ward_and_then_damages_the_minion() {
    let mut state = realm("Stone Rain");
    state.players[0].hand.push(card_by_name("Valley").unwrap());
    state.players[0].hand.push(card_by_name("Pond").unwrap());
    let troll = summon_token_at(&mut state, "Bosk Troll", 1, 1, Region::Surface).unwrap();
    let index = state.unit_index(troll).unwrap();
    state.units[index].ward = true;
    cast(&mut state, Some(1), None);
    let troll = state.units[state.unit_index(troll).unwrap()];
    assert_eq!((troll.ward, troll.damage), (false, 2));
    assert!(state.players[0].cemetery.contains(&card_by_name("Stone Rain").unwrap()));
}

// Codex, Ward: "Craterize would deal no damage at all if it targeted a warded site."
#[test]
fn stone_rain_on_a_warded_enemy_site_breaks_the_ward_and_deals_no_damage() {
    for (controller, ward, damage) in [(1, false, 0), (0, true, 2)] {
        let mut state = realm("Stone Rain");
        state.players[0].hand.push(card_by_name("Valley").unwrap());
        let site = state.sites[1].as_mut().unwrap();
        (site.controller, site.owner, site.ward) = (controller, controller, true);
        let troll = summon_token_at(&mut state, "Bosk Troll", 1, 1, Region::Surface).unwrap();
        cast(&mut state, Some(1), None);
        assert_eq!(state.sites[1].unwrap().ward, ward);
        assert_eq!(state.units[state.unit_index(troll).unwrap()].damage, damage);
    }
}

fn teleport(state: &mut GameState, unit_id: u16, target: u8, landing: Option<u8>) {
    cast(state, Some(target), None);
    let offers = expand_actions_without_hooks(state, 0);
    let place = Action::Teleport {
        unit_id,
        dest: Loc { sq: landing.unwrap_or(target), region: Region::Surface },
    };
    if landing.is_some() {
        assert!(offers.contains(&place), "{place:?}");
        apply(state, 0, place).unwrap();
    } else {
        assert!(!offers.iter().any(|action| matches!(action,
            Action::Teleport { unit_id: id, .. } | Action::TeleportFootprint { unit_id: id, .. } if *id == unit_id
        )));
        assert!(apply(state, 0, place).is_err());
    }
}

#[test]
fn teleport_moves_ally_to_surface_of_target_site() {
    let mut state = realm("Teleport");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Underground).unwrap();
    teleport(&mut state, ally, 8, Some(8));
    let u = &state.units[state.unit_index(ally).unwrap()];
    assert_eq!((u.sq, u.region), (8, Region::Surface));
}

// Dark Alley: "The first minion that enters here gains Stealth." Cage of Sidrak FAQ: teleportation can move minions out.
#[test]
fn teleport_makes_the_ally_enter_the_site() {
    let mut state = realm("Teleport");
    state.sites[8] = Some(Site::played(card_by_name("Dark Alley").unwrap(), 0, 8));
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    teleport(&mut state, ally, 8, Some(8));
    let unit = &state.units[state.unit_index(ally).unwrap()];
    assert_eq!((unit.sq, unit.stealth), (8, true));

    let mut state = realm("Teleport");
    let prisoner = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    state.players[0].hand.insert(0, card_by_name("Cage of Sidrak").unwrap());
    let cage = expand_actions_without_hooks(&state, 0).into_iter()
        .find(|action| matches!(action, Action::CastArtifact { hand_idx: 0, .. })).unwrap();
    apply(&mut state, 0, cage).unwrap();
    assert!(state.units[state.unit_index(prisoner).unwrap()].is_disabled());
    teleport(&mut state, prisoner, 8, Some(8));
    let unit = &state.units[state.unit_index(prisoner).unwrap()];
    assert_eq!((unit.sq, unit.is_disabled()), (8, false));
}

// Codex, Teleporting Oversized Units: it must fit, with the destination among the locations it ends up on.
#[test]
fn teleport_puts_an_oversized_ally_where_it_fits() {
    // The Giant's anchor can't be on 19, the last corner, but another part can.
    for (name, at, lands) in [("Mountain Giant", 10, 13), ("Jormungand", 0, 0)] {
        let mut state = realm("Teleport");
        let ally = summon_token_at(&mut state, name, 0, at, Region::Surface).unwrap();
        let target = if name == "Jormungand" { 7 } else { 19 };
        teleport(&mut state, ally, target, (lands != at).then_some(lands));
        assert_eq!(state.units[state.unit_index(ally).unwrap()].sq, lands);
    }
}

// Codex, Burrowing or Submerging Oversized Units: it fails "since not all parts of the Giant can be burrowed".
#[test]
fn buried_alive_fails_on_an_oversized_minion_partly_on_water() {
    let mut state = realm("Buried Alive");
    let giant = summon_token_at(&mut state, "Mountain Giant", 1, 5, Region::Surface).unwrap();
    state.sites[11] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 11));
    let caster = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[caster].sq = 7;
    let casts: Vec<_> = expand_actions_without_hooks(&state, 0).into_iter()
        .filter(|action| matches!(action, Action::CastMagic { target_unit: Some(id), .. } if *id == giant)).collect();
    apply(&mut state, 0, casts[0].clone()).unwrap();
    assert_eq!(state.units[state.unit_index(giant).unwrap()].region, Region::Surface);
}

#[test]
fn undead_ambush_summons_skeletons_at_adjacent_sites() {
    let mut state = realm("Undead Ambush");
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    cast_unit(&mut state, enemy);
    // Square 6 is (col 1, row 1), adjacent to 1, 5, 7, 11 (4 sites).
    let skeletons = state.units.iter().filter(|u| u.card.def().name == "Skeleton").count();
    assert_eq!(skeletons, 4);
}

#[test]
fn artifact_choices_use_turn_order_then_destroy_together() {
    let mut state = realm("Blasphemy");
    let second = summon_token_at(&mut state, "Field Laborers", 1, 1, Region::Surface).unwrap();
    let first = summon_token_at(&mut state, "Field Laborers", 0, 1, Region::Surface).unwrap();
    for owner in [0, 1, 0] {
        spawn_artifact(&mut state, "Sword and Shield", owner, 1, None);
    }
    let pick = |i: usize| Action::ChooseArtifact { artifact_id: Some(state.artifacts[i].id) };
    let [a, b, c] = [pick(0), pick(1), pick(2)];
    let life = state.avatar_of(0).unwrap().life;
    cast(&mut state, None, None);
    assert_eq!(state.avatar_of(0).unwrap().life, life - 2);
    assert_eq!(state.action_player(), 0);
    assert_eq!(expand_actions_without_hooks(&state, 0), [a, b, c]);
    assert!(apply(&mut state, 1, b).is_err());
    apply(&mut state, 0, c).unwrap();
    assert_eq!(state.action_player(), 1);
    assert_eq!(expand_actions_without_hooks(&state, 1), [a, b]);
    assert!(apply(&mut state, 1, c).is_err());
    assert_eq!(state.artifacts.len(), 3);
    for id in [first, second] {
        assert!(!state.units[state.unit_index(id).unwrap()].tapped);
    }
    apply(&mut state, 1, b).unwrap();
    assert_eq!(state.artifacts.len(), 1);
    assert_eq!(a, Action::ChooseArtifact { artifact_id: Some(state.artifacts[0].id) });
    assert!(!state.has_pending_response());
    for id in [first, second] {
        let u = &state.units[state.unit_index(id).unwrap()];
        assert!(u.tapped && u.skip_untap);
    }
    for p in &state.players {
        assert!(p.cemetery.contains(&card_by_name("Sword and Shield").unwrap()));
    }
}

#[test]
fn several_minions_with_one_local_artifact_need_no_reply() {
    let mut state = realm("Blasphemy");
    for seat in [0, 1] {
        summon_token_at(&mut state, "Field Laborers", seat, 1, Region::Surface).unwrap();
    }
    spawn_artifact(&mut state, "Sword and Shield", 1, 1, None);
    spawn_artifact(&mut state, "Sword and Shield", 1, 2, None);
    cast(&mut state, None, None);
    assert!(!state.has_pending_response());
    assert_eq!(state.artifacts.len(), 1);
    assert_eq!(state.artifacts[0].sq, 2);
    assert_eq!(state.players[1].cemetery.len(), 1);
}

#[test]
fn ward_cancels_only_the_target_dependent_part_of_a_spell() {
    let mut state = realm("Grievous Insult");
    let id = summon_token_at(&mut state, "Field Laborers", 1, 1, Region::Surface).unwrap();
    let i = state.unit_index(id).unwrap();
    state.units[i].ward = true;
    let spells = state.players[0].spellbook.len();
    cast(&mut state, None, Some(id));
    let u = &state.units[state.unit_index(id).unwrap()];
    assert!(!u.ward && !u.silenced && !u.tapped);
    assert_eq!(state.players[0].spellbook.len(), spells - 1);
    assert_eq!(state.players[0].hand.as_slice(), [card_by_name("Zap!").unwrap()]);
}

#[test]
fn simultaneous_minion_hits_break_one_site_ward_without_losing_life() {
    let mut state = realm("Blasphemy");
    for p in [0, 1] {
        summon_token_at(&mut state, "Field Laborers", p, 1, Region::Surface).unwrap();
    }
    state.sites[1].as_mut().unwrap().ward = true;
    let life = state.avatar_of(0).unwrap().life;
    cast(&mut state, None, None);
    assert!(!state.sites[1].unwrap().ward);
    assert_eq!(state.avatar_of(0).unwrap().life, life);
}

#[test]
fn an_additional_victim_must_be_outside_the_affected_tribe() {
    let mut state = realm("Satanic Panic");
    let demon = summon_token_at(&mut state, "Pith Imp", 1, 1, Region::Surface).unwrap();
    let other = summon_token_at(&mut state, "Field Laborers", 1, 1, Region::Surface).unwrap();
    let pick = |target_unit| Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: None, target_unit,
    };
    let actions = expand_actions_without_hooks(&state, 0);
    assert!(actions.contains(&pick(Some(other))));
    assert!(!actions.contains(&pick(None)));
    assert!(!actions.contains(&pick(Some(demon))));
}

#[test]
fn evil_cannot_receive_ward_and_losing_redemption_clears_the_mark() {
    use sorcery_engine::effects::{banish_minion, grant_ward};
    use sorcery_engine::engine::check_state_based_with;
    let mut state = realm("Bless");
    let id = summon_token_at(&mut state, "Hellhounds", 0, 1, Region::Surface).unwrap();
    let marked = |s: &GameState| s.units[s.unit_index(id).unwrap()].ward;
    grant_ward(&mut state, id);
    assert!(!marked(&state));
    cast(&mut state, None, Some(id));
    assert!(!marked(&state));
    let saint = summon_token_at(&mut state, "Saint of Redemption", 0, 2, Region::Surface).unwrap();
    grant_ward(&mut state, id);
    assert!(marked(&state));
    banish_minion(&mut state, saint, false);
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert!(!marked(&state));
}

#[test]
fn recovery_uses_the_swapped_pile_and_returns_the_spell_to_its_owner() {
    let mut state = realm("Rescue");
    let card = |name| card_by_name(name).unwrap();
    state.sites[7] = Some(Site::played(card("Mismanaged Mortuary"), 1, 7));
    state.players[0].cemetery.push(card("Bosk Troll"));
    state.players[1].cemetery.extend(["Blink", "Foot Soldier"].map(card));
    let caster_id = state.players[0].avatar_unit_id;
    let own = Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: None, target_unit: Some(0),
    };
    assert!(!state.actions(0).contains(&own));
    cast(&mut state, None, Some(1));
    assert_eq!(state.players[0].hand, [card("Foot Soldier")]);
    assert_eq!(state.players[0].cemetery.as_slice(), ["Bosk Troll", "Rescue"].map(card));
    assert_eq!(state.players[1].cemetery.as_slice(), [card("Blink")]);
}

// Gnome Hollows: "Units with 3 or more power can't enter this site." Headless Haunt FAQ: a teleport into it fails, "and it
// remains where it was."
#[test]
fn teleport_cannot_put_a_strong_ally_on_gnome_hollows() {
    for (name, lands) in [("Cave Trolls", 1), ("Foot Soldier", 8)] {
        let mut state = realm("Teleport");
        state.sites[8] = Some(Site::played(card_by_name("Gnome Hollows").unwrap(), 0, 8));
        let ally = summon_token_at(&mut state, name, 0, 1, Region::Surface).unwrap();
        teleport(&mut state, ally, 8, (lands == 8).then_some(8));
        assert_eq!(state.units[state.unit_index(ally).unwrap()].sq, lands, "{name}");
    }
}
