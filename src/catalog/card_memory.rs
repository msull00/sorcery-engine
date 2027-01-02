//! What the realm remembers about the cards in it, beyond their own rows.
//!
//! A card that fills its belly, chooses a companion or spends its one use stays changed for as long
//! as it is in the realm. Each module keeps its own table of such rows. This list names them all, so
//! Kairos the Archivist returns what a card remembered with the card. His archive includes an effect
//! if it "is currently applying to a card in the realm", but no global effects (FAQ).
//!
//! A new table belongs here if its rows are about cards in the realm. The test below compares every
//! table of the state before and after, and fails for one that was left out.
use super::minion_turn_choices::Frozen;
use crate::cards::CardId;
use crate::state::{GameState, PlayerId};

/// The card that a row is about: a unit, artifact or Aura by its id, a site by when it entered.
enum About {
    Card(u16),
    Site(u32),
}

impl From<u16> for About {
    fn from(id: u16) -> Self {
        Self::Card(id)
    }
}

/// The cards that returned to an earlier state.
pub(crate) struct Returned {
    pub(crate) ids: Vec<u16>,
    /// When each site entered.
    pub(crate) sites: Vec<u32>,
}

impl Returned {
    fn includes(&self, about: impl Into<About>) -> bool {
        match about.into() {
            About::Card(id) => self.ids.contains(&id),
            About::Site(entered_at) => self.sites.contains(&entered_at),
        }
    }
}

/// When the realm forgets a row. These are all the durations in the Codex (Start Phase, End Phase,
/// Ongoing Effects, Transform), and every table has to name one:
/// - `this_turn`: "Effects that last for your turn now end", just before the turn is over.
/// - `happened`: what was done this turn. It stays true until the turn is over, so it covers whoever
///   dies as the effects end.
/// - `used`: the same, but the row names its turn and no longer counts on a later one.
/// - `until`: "Abilities that last until next turn now end", at the start of that player's turn.
/// - `stays`: no listed duration. It lasts as long as the card is the same object in the realm, and
///   a card that transforms is.
enum Moment {
    EffectsEnd,
    TurnOver,
    TurnStarts(PlayerId),
}

macro_rules! forget {
    ($moment:ident, $rows:expr, $row:ty, this_turn) => {
        if matches!($moment, Moment::EffectsEnd) && !$rows.is_empty() {
            $rows.clear();
        }
    };
    ($moment:ident, $rows:expr, $row:ty, happened) => {
        if matches!($moment, Moment::TurnOver) && !$rows.is_empty() {
            $rows.clear();
        }
    };
    ($moment:ident, $rows:expr, $row:ty, until($until:expr)) => {
        if let Moment::TurnStarts(player) = $moment && !$rows.is_empty() {
            let until: fn(&$row) -> PlayerId = $until;
            $rows.retain(|row| until(row) != player);
        }
    };
    ($moment:ident, $rows:expr, $row:ty, used($turn:expr)) => {};
    ($moment:ident, $rows:expr, $row:ty, stays) => {};
}

macro_rules! turn_of_use {
    (used($turn:expr)) => { Some($turn) };
    ($($other:tt)*) => { None };
}

/// Each line gives a table, its rows, where it is, the card that a row is about, and when it ends.
macro_rules! card_memory {
    ($($table:ident: $row:ty = $($place:ident).+, $subject:expr, $ends:ident $(($when:expr))?;)*) => {
        #[derive(Clone, Debug)]
        #[cfg_attr(feature = "serde", derive(serde::Serialize))]
        pub(crate) struct CardMemory {$(
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
            $table: Vec<$row>,
        )*}

        impl CardMemory {
            pub(crate) fn of(state: &GameState) -> Self {
                Self { $($table: state.$($place).+.clone(),)* }
            }

            /// The cards that returned remember what they did then, and nothing since.
            /// Something used on turn `then` is used on the current turn.
            pub(crate) fn recall(&self, state: &mut GameState, returned: &Returned, then: u16) {
                let now = state.turn;
                $({
                    let about = |row: &$row| {
                        let subject: fn(&$row) -> _ = $subject;
                        returned.includes(subject(row))
                    };
                    let used: Option<fn(&mut $row) -> &mut u16> = turn_of_use!($ends $(($when))?);
                    let rows = &mut state.$($place).+;
                    rows.retain(|row| !about(row));
                    rows.extend(self.$table.iter().filter(|row| about(row)).copied().map(|mut row| {
                        if let Some(used) = used && *used(&mut row) == then {
                            *used(&mut row) = now;
                        }
                        row
                    }));
                })*
            }

            fn forget(state: &mut GameState, moment: Moment) {
                $(forget!(moment, state.$($place).+, $row, $ends $(($when))?);)*
            }
        }
    };
}

impl CardMemory {
    pub(crate) fn effects_end(state: &mut GameState) {
        Self::forget(state, Moment::EffectsEnd);
    }

    pub(crate) fn turn_over(state: &mut GameState) {
        Self::forget(state, Moment::TurnOver);
    }

    pub(crate) fn turn_starts(state: &mut GameState, player: PlayerId) {
        Self::forget(state, Moment::TurnStarts(player));
    }
}

card_memory! {
    copied_tokens: u16 = realm.copied_tokens, |id| *id, stays;
    artifact_copies: u16 = realm.artifact_copies, |id| *id, stays;
    artifact_uses: (u16, u16) = artifact_used_turn, |row| row.0, used(|row| &mut row.1);
    artifact_entries: (u16, u16) = realm.artifact_entry_turns, |row| row.0, stays;
    artifact_counters: (u16, u8) = realm.artifact_counters, |row| row.0, stays;
    artifact_levels: (u16, u16) = equipment_rules.artifact_levels, |row| row.0, stays;
    aura_counters: (u16, u8) = realm.aura_turn_counters, |row| row.0, stays;
    aura_visited: (u16, u32) = site_modifiers.aura_visited, |row| row.0, stays;
    tapped_auras: u16 = realm.tapped_auras, |id| *id, stays;
    orbs_copied: (u16, u16) = orbs_copied, |row| row.0, used(|row| &mut row.1);
    busts: (u16, CardId) = borrowed_abilities.busts, |row| row.0, stays;
    goblets: (u16, i16) = equipment_rules.stored_sacrifice_power, |row| row.0, stays;
    flame_stops: (u16, u8, u32) = collection_access.flame_stops, |row| row.0, stays;
    souls: super::permanent_actions::Soul = permanent_actions.souls, |soul| soul.artifact, stays;
    grants: crate::abilities_layer::Grant = abilities_layer.grants, |grant| grant.unit, used(|grant| &mut grant.turn);
    becomings: super::identity_control::Becoming = identity_control.becomings, |becoming| becoming.unit, until(|becoming| becoming.until);
    puppets: super::identity_control::Puppet = identity_control.puppets, |puppet| puppet.victim, stays;
    warps: super::warp::Effect = warps, |warp| warp.unit_id, this_turn;
    mix_buffs: super::artifacts_avatars::MixBuff = mix_buffs, |buff| buff.unit_id, this_turn;
    brands: u16 = persecutor_brands, |id| *id, this_turn;
    power_curses: super::witch::PowerCurse = witch_curses.power, |curse| curse.target, until(|curse| curse.expires_for);
    draws_on_attack: super::immediate_magic::DrawOnAttack = immediate_magic.draw_on_attack, |draw| draw.target, this_turn;
    blades: super::borrowed_abilities::Blade = borrowed_abilities.blades, |blade| blade.unit, used(|blade| &mut blade.turn);
    blazes: super::forced_travel::Blaze = forced_travel.blazing, |blaze| blaze.unit, used(|blaze| &mut blaze.turn);
    bound: u16 = zone_choices.bound, |id| *id, stays;
    dormant: crate::casting::Fixture = zone_choices.dormant, |sleeper| match *sleeper {
        crate::casting::Fixture::Artifact(id) => About::Card(id),
        crate::casting::Fixture::Site(site) => About::Site(site.entered_at),
    }, stays;
    cocooned: u16 = minion_flights.cocooned, |id| *id, stays;
    encased: (u16, PlayerId) = equipment_rules.encased_units, |row| row.0, until(|row| row.1);
    ice: (u16, u8) = minion_drags.ice, |row| row.0, stays;
    frozen: (u16, Frozen) = minion_turn_choices.frozen, |&(_, thing)| match thing {
        Frozen::Unit(id) => About::Card(id),
        Frozen::Site(site) => About::Site(site.entered_at),
    }, stays;
    love_potions: (u16, u16, PlayerId, u16) = equipment_rules.control_until_bearer_leaves, |row| row.0, stays;
    infiltrators: (u16, PlayerId, u16) = immediate_magic.control_while_stealthed, |row| row.0, stays;
    heal_on_strike: (u16, PlayerId) = immediate_magic.heal_on_strike, |row| row.0, this_turn;
    voidwalkers: u16 = special_actions.voidwalk_until_exit, |id| *id, stays;
    castle_haunts: super::minion_conditions::SummoningSite = minion_conditions.castle_haunt_sites, |home| home.unit_id, stays;
    hollow_ones: u16 = minion_conditions.hollow_one_enabled, |id| *id, stays;
    gnarled: u16 = minion_conditions.gnarled_untapped_this_turn, |id| *id, happened;
    road_to_perdition: (u16, i16) = site_triggers.road_to_perdition_mods, |row| row.0, this_turn;
    demons: u16 = minion_triggers.demons, |id| *id, stays;
    monuments: u16 = minion_drags.monuments, |id| *id, stays;
    companions: (u16, u16) = minion_drags.companions, |row| row.0, stays;
    quests: (u16, u8, u32) = minion_drags.quests, |row| row.0, stays;
    sinterfee: super::minion_entry::SiteBinding = minion_entry.sinterfee, |row| row.source, stays;
    // The Ghoul is protected and the Angel banished, so these rows are about them.
    damion_ghouls: (u16, u16) = minion_entry.damion_ghouls, |row| row.1, stays;
    angels: (u16, u16) = genesis_zones.angels, |row| row.1, stays;
    lingering: (u16, CardId) = minion_drags.lingering, |row| row.0, stays;
    returned: u16 = minion_drags.returned, |id| *id, happened;
    escaping: u16 = permanent_actions.escaping, |id| *id, stays;
    blunderbore: u16 = minion_conditions.blunderbore_banish, |id| *id, stays;
    altars: (u8, u32) = permanent_actions.altars_used, |row| About::Site(row.1), stays;
    bellies: (u16, i16) = minion_turn_choices.bellies, |row| row.0, stays;
    eaten: (u16, u8) = borrowed_abilities.eaten, |row| row.0, stays;
    spent_aims: u16 = minion_entry.spent_aims, |id| *id, stays;
    spent_settlers: u16 = genesis_zones.settlers_spent, |id| *id, stays;
    borrowed_uses: (u16, u16, CardId) = abilities_layer.borrowed_uses, |row| row.0, happened;
    abilities_used: (u16, CardId) = abilities_layer.used, |row| row.0, happened;
    staff_casts: (u16, u16) = equipment_rules.bearer_magic_casts, |row| row.0, happened;
}

#[cfg(all(test, feature = "serde"))]
mod tests {
    use crate::state::GameState;
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};

    /// Tables whose rows aren't about a card in the realm, so a card's return leaves them alone.
    const ABOUT_SOMETHING_ELSE: [&str; 31] = [
        // What a player did or has.
        ".air_thresholds_cast_this_turn", ".cemetery_copy_used_turn", ".drawn_this_turn",
        ".equipment_rules.avatar_of_fire_turn", ".harbinger_used_turn", ".immediate_magic.prevention_per_ally",
        ".permanent_actions.summoned", ".prohibited_spells", ".site_modifiers.gained_affinity",
        ".site_modifiers.spells_drawn_this_turn", ".skipped_turns", ".templar_discount_used_turn",
        ".witch_curses.active_tax", ".witch_curses.pending_tax", ".cast_costs.blood_mana",
        ".immediate_magic.empowerment", ".immediate_magic.strike_doublings", ".minion_entry.tax_active",
        ".minion_entry.tax_pending", ".site_modifiers.max_cast_power",
        // What holds at a location.
        ".destination_cast_grants", ".minion_conditions.silencing_snow",
        ".court_disables", ".nearby_protection", ".site_modifiers.areas", ".site_spellcasters",
        // Cards in no zone of the realm.
        ".pith_spells", ".private_spells",
        // What has happened, and what is still to resolve.
        ".minion_drags.deaths", ".site_triggers.stepped_out_of", ".zone_choices.starts",
    ];

    fn first_number(row: &Value) -> Option<u64> {
        match row {
            Value::Number(number) => number.as_u64(),
            Value::Array(items) => items.first().and_then(first_number),
            Value::Object(fields) => ["unit", "unit_id", "artifact", "victim", "target", "source"].iter()
                .find_map(|name| fields.get(*name)).or_else(|| fields.values().next()).and_then(first_number),
            _ => None,
        }
    }

    /// The rows of every table that start with one of these cards.
    fn rows(path: &str, value: &Value, ids: &BTreeSet<u64>, out: &mut BTreeMap<String, BTreeSet<String>>) {
        match value {
            Value::Object(fields) => for (name, field) in fields {
                rows(&format!("{path}.{name}"), field, ids, out);
            },
            Value::Array(items) => for item in items.iter().filter(|item| first_number(item).is_some_and(|id| ids.contains(&id))) {
                out.entry(path.to_owned()).or_default().insert(item.to_string());
            },
            _ => {}
        }
    }

    fn remembered(state: &GameState, ids: &BTreeSet<u64>) -> BTreeMap<String, BTreeSet<String>> {
        let Value::Object(mut state) = serde_json::to_value(state).unwrap() else { unreachable!() };
        for part in ["archive", "units", "artifacts", "auras", "animated_artifacts", "sites", "players"] {
            state.remove(part);
        }
        let mut out = BTreeMap::new();
        rows("", &Value::Object(state), ids, &mut out);
        out.retain(|table, _| !ABOUT_SOMETHING_ELSE.contains(&table.as_str()));
        // These name the watching Idols and the Legion, which can freeze a later minion too.
        out.remove(".permanent_actions.tapped");
        out.remove(".minion_turn_choices.frozen");
        out
    }

    fn archive(state: &GameState) -> Value {
        serde_json::to_value(&state.archive).unwrap()
    }

    /// Each card in the realm. A Mimic takes the place of an artifact but is another card.
    fn cards(state: &GameState) -> BTreeSet<(u64, &'static str)> {
        state.units.iter().map(|unit| (unit.id, unit.physical_card()))
            .chain(state.artifacts.iter().map(|artifact| (artifact.id, state.artifact_physical_card(artifact))))
            .chain(state.auras.iter().map(|aura| (aura.id, aura.copied_from.unwrap_or(aura.card))))
            .map(|(id, card)| (u64::from(id), card.def().name)).collect()
    }

    #[test]
    fn a_card_that_returns_to_an_earlier_state_remembers_what_it_did_then() {
        let mut playing = 0;
        let mut recorded: Option<GameState> = None;
        crate::random_games::play(40, |seed, game, _, dice| {
            if playing != seed {
                (playing, recorded) = (seed, None);
            }
            if game.has_pending_response() || dice.roll(30) != 0 {
                return;
            }
            // Kairos may have archived the realm again since.
            if let Some(then) = recorded.take().filter(|then| archive(then) == archive(game)) {
                let mut state = GameState::clone(game);
                // The same turn number, so that what was used then is still used now.
                state.turn = then.turn;
                crate::archive::restore(&mut state, 0, false);
                let back: BTreeSet<u64> = cards(&then).intersection(&cards(&state)).map(|(id, _)| *id).collect();
                let (then, now) = (remembered(&then, &back), remembered(&state, &back));
                for table in then.keys().chain(now.keys()).collect::<BTreeSet<_>>() {
                    assert_eq!(then.get(table), now.get(table), "game {seed}: {table}");
                }
            }
            crate::archive::capture(game);
            recorded = Some(GameState::clone(game));
        });
    }
}
