use crate::{
    actions::expand_actions_without_hooks,
    cards::card_by_name,
    ecs::observation::observe_for_policy,
    effects::NoopRegistry,
    engine::{Action, DeckChoice, DeckSpec, apply_action_without_hooks, create_game_with_first},
    grid::Region,
    state::{Phase, Site},
};

#[test]
fn turn_control_routes_private_choices_and_waits_for_actual_turns() {
    for skip in [false, true] {
        let card = |n| card_by_name(n).unwrap();
        let deck = DeckSpec {
            avatar: card("Avatar of Air"),
            spellbook: vec![],
            atlas: vec![],
            collection: vec![],
        };
        let mut s = create_game_with_first([deck.clone(), deck], 42, 0);
        s.phase = Phase::Main;
        s.turn = 3;
        for (sq, site) in s.sites.iter_mut().enumerate() {
            let player = (sq >= 10) as u8;
            *site = Some(Site::played(
                card(if sq % 10 == 1 {
                    "Spire"
                } else {
                    "Active Volcano"
                }),
                player,
                sq as u8,
            ));
        }
        let cast = |sq| Action::CastMinion {
            hand_idx: 0,
            sq,
            region: Region::Surface,
        };

        let draw = Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        };
        let control = card("Courtesan Thaïs");
        let zap = card("Zap!");
        s.players[0].hand = vec![control];
        s.players[1].hand = vec![card("Hyter Sprites"), control];
        for p in &mut s.players {
            p.spellbook.extend([zap; 5]);
        }
        apply_action_without_hooks(&mut s, 0, cast(2)).unwrap();
        s.skipped_turns[1] = skip as u8;
        apply_action_without_hooks(&mut s, 0, Action::EndTurn).unwrap();
        if skip {
            assert_eq!((s.active_player, s.action_player()), (0, 1));
            apply_action_without_hooks(&mut s, 1, draw).unwrap();
            apply_action_without_hooks(&mut s, 1, Action::EndTurn).unwrap();
        }
        assert_eq!(
            (s.active_player, s.action_player(), s.action_seat()),
            (1, 0, 1)
        );
        assert!(expand_actions_without_hooks(&s, 1).is_empty());
        let before = format!("{s:?}");
        assert!(apply_action_without_hooks(&mut s, 1, draw).is_err());
        assert_eq!(before, format!("{s:?}"));
        apply_action_without_hooks(&mut s, 0, draw).unwrap();
        let view = |s: &crate::state::GameState, p: u8| {
            observe_for_policy(s, p.try_into().unwrap(), &NoopRegistry)
        };
        assert_eq!(view(&s, 0).controlled.unwrap().hand, s.players[1].hand);
        assert_eq!(view(&s, 0).hand, s.players[0].hand);
        assert!(view(&s, 1).controlled.is_none());
        assert!(expand_actions_without_hooks(&s, 0).contains(&cast(17)));
        apply_action_without_hooks(&mut s, 0, cast(17)).unwrap();
        let name = Action::ChooseCard { card: Some(zap) };
        assert!(view(&s, 1).visible_choices.is_empty());
        assert!(view(&s, 0).visible_choices.contains(&name));
        assert!(apply_action_without_hooks(&mut s, 1, name).is_err());
        apply_action_without_hooks(&mut s, 0, name).unwrap();
        assert!(s.prohibited_spells.contains(&(1, zap)));
        if !skip {
            apply_action_without_hooks(&mut s, 0, cast(17)).unwrap();
        }
        apply_action_without_hooks(&mut s, 0, Action::EndTurn).unwrap();
        if !skip {
            for chooser in [1, 0] {
                assert_eq!((s.active_player, s.action_player()), (1 - chooser, chooser));
                apply_action_without_hooks(&mut s, chooser, draw).unwrap();
                apply_action_without_hooks(&mut s, chooser, Action::EndTurn).unwrap();
            }
        }
        assert!(!s.turn_controlled);
        assert_eq!(s.action_player(), s.active_player);
    }
}
