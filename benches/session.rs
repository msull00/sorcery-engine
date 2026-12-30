//! Hosted `Session` loop throughput (decision projection, submit, and event diffing).
//!
//! Run: `cargo bench --locked --bench session`

mod common;

use common::rich_deck;
use sorcery_engine::engine::Action;
use sorcery_engine::session::{Choice, GameConfig, GameFormat, Player, Session, Viewer};
use std::time::Instant;

fn main() {
    let matches = 50u32;
    let max_steps = 100usize;
    let mut sess_steps = 0usize;
    let mut sess_events = 0usize;

    let t0 = Instant::now();
    for seed in 0..matches {
        let mut session = Session::for_study(GameConfig {
            references: [None; 2],
            decks: [rich_deck(seed as usize), rich_deck(seed as usize + 1)],
            first_player: (seed & 1) as u8,
            seed,
            format: GameFormat::Constructed,
        })
        .unwrap();
        for _ in 0..max_steps {
            let Some(seat) = session.pending_players().next() else {
                break;
            };
            let Some(decision) = session.decision(seat) else {
                break;
            };
            let vis = &decision.observation().visible_choices;
            if vis.is_empty() {
                break;
            }
            let idx = vis
                .iter()
                .position(|a| {
                    matches!(
                        a,
                        Action::KeepHand
                            | Action::AvatarPlaySite { .. }
                            | Action::DrawChoice { .. }
                            | Action::CastMinion { .. }
                            | Action::EndTurn
                    )
                })
                .unwrap_or(0);
            let prev = session.revision();
            session.submit(seat, &decision, Choice::Visible(idx)).unwrap();
            for v in [
                Viewer::from(Player::try_from(0).unwrap()),
                Viewer::from(Player::try_from(1).unwrap()),
                Viewer::spectator(),
            ] {
                sess_events += session.events_since(v, prev).len();
            }
            sess_steps += 1;
        }
    }
    let dt = t0.elapsed();
    println!(
        "session: {sess_steps} steps ({sess_events} projected events, {matches} matches) in {dt:.2?} ({:.2} us/step)",
        (dt.as_secs_f64() * 1e6) / sess_steps.max(1) as f64
    );
}
