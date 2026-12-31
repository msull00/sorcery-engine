// SPDX-License-Identifier: MPL-2.0
use sorcery_engine::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let deck = DeckSpec::new("Magician")?.spellbook(60, "Grey Wolves")?;
    let mut game = GameConfig::new([deck.clone(), deck]).seed(17).deal()?;
    while game.phase == Phase::Mulligan {
        let player = game.pending_decisions().next().unwrap().player();
        game.apply(player, Action::KeepHand)?;
    }
    for decision in game.pending_decisions() {
        println!(
            "Both players kept. Legal actions for player {} = {}",
            decision.player(),
            decision.actions().len()
        );
    }
    Ok(())
}
