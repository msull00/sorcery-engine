//! Official FAQs for Garden of Eden.
use crate::support::*;

/// FAQ, Garden of Eden: "Morgana will only draw 1 spell into her hand, resulting in a total of only 1 spell drawn by
/// that player that turn."
#[test]
fn morganas_own_hand_counts_toward_the_one_spell() {
    for (garden, first_draw, drawn) in [
        (true, DeckChoice::Atlas, 1), (true, DeckChoice::Spellbook, 0),
        (false, DeckChoice::Atlas, 3), (false, DeckChoice::Spellbook, 3),
    ] {
        let mut state = realm();
        if garden {
            site(&mut state, 4, 0, "Garden of Eden");
        }
        state.players[0].spellbook = vec![card("Wild Boars"); 10].into();
        pass_turn(&mut state);
        act(&mut state, 1, Action::EndTurn);
        act(&mut state, 0, Action::DrawChoice { deck: first_draw });
        let spells = state.players[0].spellbook.len();
        let unit_id = cast_minion(&mut state, "Morgana le Fay", at(2, Surface));
        act(&mut state, 0, Action::OrderGenesis { unit_id });
        let label = format!("Garden of Eden: {garden}, first draw: {first_draw:?}");
        assert_eq!(spells - state.players[0].spellbook.len(), drawn, "{label}");
        // Only she can cast them.
        let mut hers: Vec<usize> = offers(&state, 0).into_iter().filter_map(|action| match action {
            Action::CastSpell { source: CastSource::Private(index), .. } => Some(index),
            _ => None,
        }).collect();
        hers.dedup();
        assert_eq!(hers.len(), drawn, "{label}");
    }
}
