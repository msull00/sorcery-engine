//! Unofficial deterministic rules engine for Sorcery.
//!
//! Start with [session] to host a match. It owns the authoritative game,
//! projects each decision for one viewer and rejects expired responses.
//! Use [session::GameConfig::deal] for trusted local play and [simulation]
//! for policy experiments with full information.
//!
//! [prelude] imports the usual local game types. [game] owns trusted play.
//! Low-level [engine] and [actions] functions require a registry or explicitly
//! omit hooks. The optional `analysis` API reads compiler reports.
//!
//! [ecs] exposes privileged storage, queries and replay machinery.
//! Generated tables and numeric card IDs depend on the exact build.
//! The `ecs-replay` feature adds serialization and private session recovery.
//! The `copy-profile` feature instruments state copying.

pub mod abilities_layer;
pub mod actions;
mod archive;
mod artifact_activation;
mod artifact_life;
mod aura_expiry;
pub mod cards;
mod casting;
/// Advanced native rule helpers. Ordinary play uses [game].
pub mod catalog;
#[cfg(feature = "catalogue")]
mod catalogue;
mod cemetery;
mod collection;
mod combat;
mod courts;
mod damage;
pub mod deck;
pub mod ecs;
pub mod effects;
pub mod engine;
#[path = "generated/artifact_subtypes.rs"]
mod generated_artifact_subtypes;
#[path = "generated/cards.rs"]
pub mod generated_cards;
#[path = "generated/effects.rs"]
pub mod generated_effects;
#[path = "generated/rule_permissions.rs"]
mod generated_rule_permissions;
pub mod grid;
mod hooks;
pub mod movement;
pub mod ongoing;
mod random;
mod replication;
mod resolution;
mod resting;
mod revelation;
mod search;
pub mod session;
pub mod simulation;
mod sites;
pub mod stackvec;
pub mod state;
mod summon;
mod traps;
mod turn;
mod unit_magic;

pub use hooks::StaticScriptRegistry;

pub use ongoing::tribes;

/// Typed declarations for a single revealed spell. These compile to the
/// same values returned by the catalogue's start and end trigger queries.
///
/// ```
/// use sorcery_engine::{cards::card_by_name, reveal::*};
/// let lilith = card_by_name("Lilith").unwrap();
/// let rule = reveal_top(Opponent).minions(SummonHere).rest(Bottom);
/// assert_eq!(lilith.end_reveal(), Some(rule));
/// let mother = card_by_name("Mother Nature").unwrap();
/// assert_eq!(mother.start_reveal(), Some(reveal_top(Controller).minions(MaySummonHere)));
/// ```
pub mod reveal {
    pub use crate::summon::reveal::{
        FromDeck, FromDeck::*, OnMinion, OnMinion::*, Position, Position::*, RevealTop,
        TopSpell, reveal_top,
    };
}

pub mod game;

#[cfg(feature = "analysis")]
pub mod analysis;

/// Private match recovery and diagnostic snapshots. Requires `ecs-replay`.
#[cfg(feature = "ecs-replay")]
pub mod replay {
    pub use crate::ecs::{random_tape, snapshot};
    pub use crate::session::{Replay, ReplayError};
}

/// Common imports for a trusted game. Hosted request and reply types live in [crate::session].
pub mod prelude {
    pub use crate::cards::{CardId, CardMark, UnknownCardName, card_by_name};
    pub use crate::ecs::world::Player;
    pub use crate::simulation::{GameLimits, Simulation};
    pub use crate::game::{
        Action, ActionError, DeckChoice, DeckSpec, GameConfig, GameFormat, GameState,
        LocalDecision, Phase, PlayerId, SetupError, StaticScriptRegistry, TournamentRules,
    };
    pub use crate::grid::{Loc, Region};
}

static RULES: std::sync::LazyLock<StaticScriptRegistry> =
    std::sync::LazyLock::new(StaticScriptRegistry::build);

#[cfg(test)]
mod tests {
    use super::cards::{Keywords, card_by_name};
    use super::engine::{Action, DeckSpec, apply_action_without_hooks, create_game};
    use super::grid::{Loc, Region, TerrainMasks, bit, reachable_masks, sq_of};
    use std::time::Instant;

    #[test]
    fn card_db_loaded_with_baldassare_and_tokens() {
        const { assert!(super::generated_cards::CARD_COUNT >= 1140) };
        assert!(card_by_name("The Doom of Dilmun").is_some());
        assert!(card_by_name("Krampus Crew").is_some());
        assert!(card_by_name("Treasure").is_some());
        assert!(card_by_name("Seeker").is_some());
    }

    #[test]
    fn bitboard_bfs_supports_regions_and_magellan_wrap() {
        let mut terrain = TerrainMasks::default();
        terrain.land = bit(sq_of(0, 0)) | bit(sq_of(1, 0));
        terrain.water = bit(sq_of(4, 0));
        terrain.void = super::grid::ALL_SQUARES_MASK & !(terrain.land | terrain.water);
        terrain.wrap = true;

        // Airborne + Voidwalk diagonal wrap from (0,0) -> (4,3) void in 1 step
        let kw_air_void = Keywords(Keywords::AIRBORNE | Keywords::VOIDWALK);
        let m = reachable_masks(terrain, Loc { sq: sq_of(0, 0), region: Region::Surface }, kw_air_void, false, 1);
        assert_ne!(m[Region::Void as usize] & bit(sq_of(4, 3)), 0);

        // Burrowing + Submerge underground -> underwater across wrapped edge (0,0) -> (4,0)
        let kw_bur_sub = Keywords(Keywords::BURROWING | Keywords::SUBMERGE);
        let m2 = reachable_masks(terrain, Loc { sq: sq_of(0, 0), region: Region::Underground }, kw_bur_sub, false, 1);
        assert_ne!(m2[Region::Underwater as usize] & bit(sq_of(4, 0)), 0);
    }

    #[test]
    fn core_game_loop_and_clone_throughput() {
        let av = card_by_name("Ironclad").unwrap();
        let site = card_by_name("Steppe").unwrap();
        let minion = card_by_name("Sand Worm").unwrap();
        let deck = DeckSpec {
            collection: Vec::new(),
            avatar: av,
            atlas: vec![site; 30],
            spellbook: vec![minion; 60],
        };
        let mut g = create_game([deck.clone(), deck], 42);
        apply_action_without_hooks(&mut g, 0, Action::KeepHand).unwrap();
        apply_action_without_hooks(&mut g, 1, Action::KeepHand).unwrap();

        let p = g.active_player;
        let site_idx = g.players[p as usize].hand.iter().position(|c| *c == site).unwrap();
        let sq = g.avatar_of(p).unwrap().sq;
        apply_action_without_hooks(&mut g, p, Action::AvatarPlaySite { hand_idx: site_idx, sq }).unwrap();
        assert_eq!(g.available_mana(p), 1);

        let legal = super::actions::expand_actions_without_hooks(&g, p);
        assert!(legal.contains(&Action::EndTurn));

        // Micro-benchmark: 10,000 GameState clones + terrain bitboard + BFS
        let t0 = Instant::now();
        let mut acc = 0u32;
        for _ in 0..10_000 {
            let c = g.clone();
            let tm = c.terrain_masks();
            let r = reachable_masks(tm, Loc { sq, region: Region::Surface }, Keywords(Keywords::BURROWING | Keywords::AIRBORNE), false, 2);
            acc ^= r[0] ^ r[1];
        }
        let dt = t0.elapsed();
        eprintln!("[sorcery-engine] 10,000 clone+terrain+BFS in {:?} (acc={})", dt, acc);
    }
}

// Keep every Rust block in the integrator guide executable.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme {}

#[cfg(doctest)]
#[doc = include_str!("../docs/integration.md")]
mod integration_guide {}
