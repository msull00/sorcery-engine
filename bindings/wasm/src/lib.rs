//! WebAssembly bindings for `sorcery-engine` with compile-time TypeScript types.
//!
//! `tsify` generates `.d.ts` definitions directly from these Rust structs so
//! TypeScript callers get compile-time safety with no hand-maintained schemas.

use serde::{Deserialize, Serialize};
use tsify_next::Tsify;
use wasm_bindgen::prelude::*;

#[cfg(feature = "deck")]
use sorcery_engine::session::{
    CardId, DeckEntry, DeckSpec, DeckZone, GameFormat, card_by_name, validate_entries,
};
#[cfg(feature = "session")]
use sorcery_engine::session::{
    Choice, ChoiceSource, Decision, DeckChoice, EntityRef, GameConfig, MovePath, Player, Replay,
    ReplayError, Session, Viewer,
};

#[cfg(feature = "deck")]
#[derive(Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub enum JsGameFormat {
    Constructed,
    Casual,
    Limited,
}

#[cfg(feature = "deck")]
impl From<JsGameFormat> for GameFormat {
    fn from(f: JsGameFormat) -> Self {
        match f {
            JsGameFormat::Constructed => GameFormat::Constructed,
            JsGameFormat::Casual => GameFormat::Casual,
            JsGameFormat::Limited => GameFormat::Limited,
        }
    }
}

#[cfg(feature = "deck")]
#[derive(Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub enum JsDeckZone {
    Avatar,
    Spellbook,
    Atlas,
    Collection,
}

#[cfg(feature = "deck")]
impl From<JsDeckZone> for DeckZone {
    fn from(z: JsDeckZone) -> Self {
        match z {
            JsDeckZone::Avatar => DeckZone::Avatar,
            JsDeckZone::Spellbook => DeckZone::Spellbook,
            JsDeckZone::Atlas => DeckZone::Atlas,
            JsDeckZone::Collection => DeckZone::Collection,
        }
    }
}

#[cfg(feature = "deck")]
#[derive(Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct JsDeckRow {
    pub zone: JsDeckZone,
    pub name: String,
    pub quantity: usize,
}

#[cfg(feature = "deck")]
#[derive(Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct JsDeckSpec {
    pub avatar: u16,
    pub spellbook: Vec<u16>,
    pub atlas: Vec<u16>,
    pub collection: Vec<u16>,
}

#[cfg(feature = "deck")]
fn card_id(raw: u16) -> CardId {
    CardId(raw)
}

#[cfg(feature = "deck")]
impl From<JsDeckSpec> for DeckSpec {
    fn from(d: JsDeckSpec) -> Self {
        DeckSpec {
            avatar: card_id(d.avatar),
            spellbook: d.spellbook.into_iter().map(card_id).collect(),
            atlas: d.atlas.into_iter().map(card_id).collect(),
            collection: d.collection.into_iter().map(card_id).collect(),
        }
    }
}

#[cfg(feature = "session")]
#[derive(Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct JsGameConfig {
    pub decks: [JsDeckSpec; 2],
    #[serde(default)]
    pub references: [Option<u16>; 2],
    pub seed: u32,
    pub first_player: u8,
    pub format: JsGameFormat,
}

#[cfg(feature = "session")]
impl From<JsGameConfig> for GameConfig {
    fn from(config: JsGameConfig) -> Self {
        GameConfig {
            decks: config.decks.map(Into::into),
            references: config.references.map(|card| card.map(card_id)),
            seed: config.seed,
            first_player: config.first_player,
            format: config.format.into(),
        }
    }
}

/// A pile as decisions serialize it, or its bare name.
#[cfg(feature = "session")]
#[derive(Tsify, Serialize, Deserialize)]
#[serde(untagged)]
pub enum JsDeckChoice {
    Choice(#[tsify(type = "{ variant: \"Spellbook\" } | { variant: \"Atlas\" }")] DeckChoice),
    Name(String),
}

/// One more step of a voluntary route. `path` is opaque to JavaScript.
#[cfg(feature = "session")]
#[derive(Serialize)]
struct RouteExtension {
    path: MovePath,
    destination: Option<sorcery_engine::grid::Loc>,
}

#[cfg(feature = "session")]
#[derive(Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JsChoiceSource {
    Realm {
        #[tsify(type = "{ unit: number } | { artifact: number } | { aura: number } | { site: number }")]
        entity: EntityRef,
    },
    Hand { index: usize },
    Cemetery { owner: u8, index: usize },
    Collection {
        #[tsify(type = "number | [number, number, number]")]
        card: CardId,
    },
    Deck { deck: JsDeckChoice },
    Stolen { index: usize },
    Prompt,
}

/// Resolve a card name (including pre-game marks) and return its build-local ID, or `undefined`.
#[cfg(feature = "deck")]
#[wasm_bindgen(js_name = cardByName)]
pub fn card_by_name_js(name: &str) -> Option<u16> {
    card_by_name(name).map(|id| id.0)
}

/// Validate typed `{ zone, name, quantity }` deck rows against `format`.
/// Returns an array of violation strings (empty when legal).
#[cfg(feature = "deck")]
#[wasm_bindgen(js_name = validateDeck)]
pub fn validate_deck(format: JsGameFormat, rows: Vec<JsDeckRow>) -> Vec<String> {
    let mut entries = Vec::with_capacity(rows.len());
    let mut unknown = Vec::new();
    for row in rows {
        match card_by_name(&row.name) {
            Some(card) => entries.push(DeckEntry {
                zone: row.zone.into(),
                card,
                quantity: row.quantity,
            }),
            None => unknown.push(format!("unknown card: {}", row.name)),
        }
    }
    if !unknown.is_empty() {
        return unknown;
    }
    match validate_entries(format.into(), &entries) {
        Ok(()) => Vec::new(),
        Err(violations) => violations.into_iter().map(|v| v.to_string()).collect(),
    }
}

#[cfg(feature = "session")]
fn js_error(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&error.to_string())
}

#[cfg(feature = "session")]
fn parse_path(path: Option<String>) -> Result<MovePath, JsValue> {
    path.map_or(Ok(MovePath::default()), |text| {
        serde_json::from_value(text.into())
            .map_err(|e| JsValue::from_str(&format!("invalid path: {e}")))
    })
}

#[cfg(feature = "session")]
fn choice_json(choice: Option<Choice>) -> Result<Option<String>, JsValue> {
    choice.as_ref().map(serde_json::to_string).transpose().map_err(js_error)
}

/// Hosted match session exposed to JavaScript/TypeScript with typed inputs.
#[cfg(feature = "session")]
#[wasm_bindgen]
pub struct WasmSession {
    inner: Session,
    decisions: [Option<Decision>; 2],
}

#[cfg(feature = "session")]
#[wasm_bindgen]
impl WasmSession {
    /// Create a validated match session from a typed `JsGameConfig`.
    #[wasm_bindgen(constructor)]
    pub fn new(config: JsGameConfig) -> Result<WasmSession, JsValue> {
        let inner = Session::new(config.into()).map_err(js_error)?;
        Ok(Self::from_session(inner))
    }

    fn from_session(inner: Session) -> Self {
        Self { inner, decisions: [None, None] }
    }

    /// Like the constructor, but keep a recovery log for `replayJson`.
    /// `build` names the engine revision that `restoreJson` must match.
    pub fn recording(config: JsGameConfig, build: &str) -> Result<WasmSession, JsValue> {
        let inner = Session::recording(config.into(), build).map_err(|e| match e {
            ReplayError::Setup(deal) => js_error(deal),
            other => js_error(other),
        })?;
        Ok(Self::from_session(inner))
    }

    /// Trusted host only. The recovery log as JSON, or `undefined` when the session is not recording.
    #[wasm_bindgen(js_name = replayJson)]
    pub fn replay_json(&self) -> Result<Option<String>, JsValue> {
        self.inner.replay().map(serde_json::to_string).transpose().map_err(js_error)
    }

    /// Rebuild a session from `replayJson` output and continue recording.
    #[wasm_bindgen(js_name = restoreJson)]
    pub fn restore_json(replay_json: &str, build: &str) -> Result<WasmSession, JsValue> {
        let replay: Replay = serde_json::from_str(replay_json)
            .map_err(|e| JsValue::from_str(&format!("invalid Replay JSON: {e}")))?;
        Ok(Self::from_session(replay.restore(build).map_err(js_error)?))
    }

    /// Current accepted revision count.
    pub fn revision(&self) -> u64 {
        self.inner.revision()
    }

    /// Seat indices (`0` or `1`) that can currently act.
    #[wasm_bindgen(js_name = pendingPlayers)]
    pub fn pending_players(&self) -> Vec<u8> {
        self.inner.pending_players().map(u8::from).collect()
    }

    /// Return a full renderable `Observation` as JSON for `seat` (`0 | 1`),
    /// or a public-only spectator observation when `seat = 255`.
    #[wasm_bindgen(js_name = observeJson)]
    pub fn observe_json(&self, seat: u8) -> Result<String, JsValue> {
        let obs = match seat {
            0 | 1 => self.inner.observe(Player::try_from(seat).unwrap()),
            _ => self.inner.observe_spectator(),
        };
        serde_json::to_string(&obs).map_err(js_error)
    }

    /// Issue and cache the current decision for `seat` (`0` or `1`), returning JSON or `undefined`.
    #[wasm_bindgen(js_name = decisionJson)]
    pub fn decision_json(&mut self, seat: u8) -> Result<Option<String>, JsValue> {
        let player = Player::try_from(seat).map_err(js_error)?;
        let decision = self.inner.decision(player);
        let json = decision
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(js_error)?;
        self.decisions[usize::from(seat)] = decision;
        Ok(json)
    }

    /// Return JSON array of legal `Choice`s from a typed `JsChoiceSource`.
    #[wasm_bindgen(js_name = choicesFrom)]
    pub fn choices_from(&self, seat: u8, source: JsChoiceSource) -> Result<String, JsValue> {
        let decision = self.cached(seat)?;
        let src = match source {
            JsChoiceSource::Realm { entity } => ChoiceSource::Realm { entity },
            JsChoiceSource::Hand { index } => ChoiceSource::Hand { index },
            JsChoiceSource::Cemetery { owner, index } => ChoiceSource::Cemetery {
                owner: Player::try_from(owner).map_err(js_error)?,
                index,
            },
            JsChoiceSource::Collection { card } => ChoiceSource::Collection { card },
            JsChoiceSource::Deck { deck } => ChoiceSource::Deck {
                deck: match deck {
                    JsDeckChoice::Choice(deck) => deck,
                    JsDeckChoice::Name(name) => match name.as_str() {
                        "Spellbook" | "spellbook" => DeckChoice::Spellbook,
                        "Atlas" | "atlas" => DeckChoice::Atlas,
                        other => return Err(JsValue::from_str(&format!("unknown deck: {other}"))),
                    },
                },
            },
            JsChoiceSource::Stolen { index } => ChoiceSource::Stolen { index },
            JsChoiceSource::Prompt => ChoiceSource::Prompt,
        };
        let choices = decision.choices_from(src);
        serde_json::to_string(&choices).map_err(js_error)
    }

    /// JSON array of `{ path, destination }`, one per legal next step after `path`.
    /// Leave `path` out to start a route for `unit_id`.
    #[wasm_bindgen(js_name = routeExtensionsJson)]
    pub fn route_extensions_json(
        &self, seat: u8, unit_id: u16, path: Option<String>,
    ) -> Result<String, JsValue> {
        let decision = self.cached(seat)?;
        let player = Player::try_from(seat).map_err(js_error)?;
        let routes: Vec<_> = self.inner
            .route_extensions(player, decision, unit_id, parse_path(path)?)
            .map_err(js_error)?
            .into_iter()
            .map(|path| RouteExtension { path, destination: path.destination() })
            .collect();
        serde_json::to_string(&routes).map_err(js_error)
    }

    /// The JSON `Choice` that moves `unit_id` along `path`, or `undefined` when it is not offered.
    #[wasm_bindgen(js_name = routeChoiceJson)]
    pub fn route_choice_json(
        &self, seat: u8, unit_id: u16, path: Option<String>,
    ) -> Result<Option<String>, JsValue> {
        choice_json(self.cached(seat)?.route_choice(unit_id, parse_path(path)?))
    }

    /// The JSON `Choice` for live IDs from one entry of the decision's `cargo` array,
    /// or `undefined` when that load is not offered.
    #[wasm_bindgen(js_name = cargoChoiceJson)]
    pub fn cargo_choice_json(
        &self, seat: u8, group: usize, artifacts: Vec<u16>, passengers: Vec<u16>,
    ) -> Result<Option<String>, JsValue> {
        choice_json(self.cached(seat)?.cargo_choice(group, &artifacts, &passengers))
    }

    fn cached(&self, seat: u8) -> Result<&Decision, JsValue> {
        self.decisions
            .get(usize::from(seat))
            .and_then(|d| d.as_ref())
            .ok_or_else(|| JsValue::from_str("no cached decision for seat; call decisionJson first"))
    }

    /// Concede for `seat`. The opponent wins and every cached decision expires.
    pub fn concede(&mut self, seat: u8) -> Result<(), JsValue> {
        let player = Player::try_from(seat).map_err(js_error)?;
        self.inner.concede(player).map_err(js_error)?;
        self.decisions = [None, None];
        Ok(())
    }

    /// Independent position for analysis. Issue fresh decisions on this session.
    #[wasm_bindgen(js_name = forkForStudy)]
    pub fn fork_for_study(&self) -> WasmSession {
        Self::from_session(self.inner.fork_for_study())
    }

    /// Trusted host only. Returns the accepted action and public effects as JSON.
    #[wasm_bindgen(js_name = submitWithReceiptJson)]
    pub fn submit_with_receipt_json(&mut self, seat: u8, choice_json: &str) -> Result<String, JsValue> {
        let (player, choice) = self.parse_choice(seat, choice_json)?;
        let receipt = self.inner
            .submit_with_receipt(player, self.decisions[usize::from(seat)].as_ref().unwrap(), choice)
            .map_err(js_error)?;
        self.decisions = [None, None];
        serde_json::to_string(&receipt).map_err(js_error)
    }

    /// Submit a JSON `Choice` against the cached decision for `seat`.
    #[wasm_bindgen(js_name = submitJson)]
    pub fn submit_json(&mut self, seat: u8, choice_json: &str) -> Result<(), JsValue> {
        let (player, choice) = self.parse_choice(seat, choice_json)?;
        let decision = self.decisions[usize::from(seat)].as_ref().unwrap();
        self.inner
            .submit(player, decision, choice)
            .map_err(js_error)?;
        self.decisions = [None, None];
        Ok(())
    }

    fn parse_choice(&self, seat: u8, choice_json: &str) -> Result<(Player, Choice), JsValue> {
        let player = Player::try_from(seat).map_err(js_error)?;
        let choice: Choice = serde_json::from_str(choice_json)
            .map_err(|e| JsValue::from_str(&format!("invalid Choice JSON: {e}")))?;
        self.cached(seat)?;
        Ok((player, choice))
    }

    /// Return viewer-redacted events after `since_revision` as JSON.
    #[wasm_bindgen(js_name = eventsSinceJson)]
    pub fn events_since_json(&self, seat: u8, since_revision: u64) -> Result<String, JsValue> {
        let viewer = match seat {
            0 | 1 => Viewer::Seat(Player::try_from(seat).unwrap()),
            _ => Viewer::spectator(),
        };
        let events = self.inner.events_since(viewer, since_revision);
        serde_json::to_string(&events).map_err(js_error)
    }
}

// Error paths build a `JsValue`, which only exists on wasm32. These cover the rest.
#[cfg(all(test, feature = "session"))]
mod tests {
    use super::*;
    use serde_json::{Value, from_str, json};
    use sorcery_engine::{
        effects::summon_token_at,
        engine::create_game_in_format,
        grid::Region,
        state::{Artifact, GameState, Phase, Site},
    };

    fn config() -> JsGameConfig {
        let id = |name| card_by_name(name).unwrap().0;
        let deck = || JsDeckSpec {
            avatar: id("Magician"),
            spellbook: vec![id("Grey Wolves"); 60],
            atlas: vec![],
            collection: vec![],
        };
        JsGameConfig {
            decks: [deck(), deck()],
            references: [None; 2],
            seed: 17,
            first_player: 0,
            format: JsGameFormat::Constructed,
        }
    }

    /// One unit on square 6 of a board full of sites, in the first seat's main phase.
    fn board(unit: &str) -> (GameState, u16) {
        let deck = || DeckSpec {
            avatar: card_by_name("Sorcerer").unwrap(),
            spellbook: vec![],
            atlas: vec![],
            collection: vec![],
        };
        let mut state = create_game_in_format([deck(), deck()], 1, 0, GameFormat::Constructed);
        (state.phase, state.turn) = (Phase::Main, 3);
        for (sq, site) in state.sites.iter_mut().enumerate() {
            *site = Some(Site::played(card_by_name("Valley").unwrap(), 0, sq as u8));
        }
        let id = summon_token_at(&mut state, unit, 0, 6, Region::Surface).unwrap();
        state.units.iter_mut().find(|u| u.id == id).unwrap().entered_turn = 1;
        (state, id)
    }

    fn parse(json: Option<String>) -> Value {
        from_str(&json.unwrap()).unwrap()
    }

    #[test]
    fn a_conceded_recording_restores_to_the_same_result() {
        let plain = WasmSession::new(config()).unwrap();
        assert_eq!(plain.replay_json().unwrap(), None);

        let mut live = WasmSession::recording(config(), "fixture").unwrap();
        live.decision_json(0).unwrap().unwrap();
        live.submit_json(0, r#"{"Visible":0}"#).unwrap();
        live.decision_json(1).unwrap().unwrap();
        live.concede(1).unwrap();
        assert!(live.decisions.iter().all(Option::is_none));

        let log = live.replay_json().unwrap().unwrap();
        let restored = WasmSession::restore_json(&log, "fixture").unwrap();
        assert_eq!(restored.revision(), 2);
        assert!(restored.pending_players().is_empty());
        for seat in [0, 1, 255] {
            assert_eq!(restored.observe_json(seat).unwrap(), live.observe_json(seat).unwrap());
            assert_eq!(
                restored.events_since_json(seat, 0).unwrap(),
                live.events_since_json(seat, 0).unwrap()
            );
        }
        assert_eq!(restored.replay_json().unwrap().unwrap(), log);
    }

    #[test]
    fn a_route_is_built_one_destination_at_a_time() {
        let (state, unit) = board("Cloud Spirit");
        let mut game = WasmSession::from_session(Session::from_study_state(state));
        game.decision_json(0).unwrap().unwrap();
        let first = from_str::<Value>(&game.route_extensions_json(0, unit, None).unwrap()).unwrap();
        let step = first.as_array().unwrap().iter()
            .find(|step| step["destination"] == json!({ "sq": 7, "region": { "variant": "Surface" } }))
            .unwrap();
        let path = step["path"].as_str().unwrap().to_owned();
        let choice = parse(game.route_choice_json(0, unit, Some(path.clone())).unwrap());
        assert_eq!(choice["Route"]["path"], path);
        game.submit_json(0, &choice.to_string()).unwrap();
        assert_eq!(game.inner.state().units.iter().find(|u| u.id == unit).unwrap().sq, 7);
    }

    #[test]
    fn a_large_load_is_chosen_by_live_id() {
        let (mut state, carrier) = board("Beast of Burden");
        let riders: Vec<_> = (0..18)
            .map(|_| summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap())
            .collect();
        let id = state.alloc_id();
        state.artifacts.push(Artifact {
            facing: 0,
            id,
            card: card_by_name("Bull Whip").unwrap(),
            owner: 0,
            controller: 0,
            sq: 6,
            region: Region::Surface,
            carried_by: None,
            tapped: false,
        });
        let mut game = WasmSession::from_session(Session::from_study_state(state));
        let decision = parse(game.decision_json(0).unwrap());
        let group = decision["cargo"].as_array().unwrap().iter()
            .position(|menu| menu["carrier"] == carrier && menu["pickup"] == true)
            .unwrap();
        assert_eq!(game.cargo_choice_json(0, group, vec![], vec![]).unwrap(), None);
        let choice = game.cargo_choice_json(0, group, vec![id], riders[..2].to_vec()).unwrap();
        game.submit_json(0, &choice.unwrap()).unwrap();
        let held = |unit: &u16| {
            game.inner.state().units.iter().find(|u| u.id == *unit).unwrap().carried_by == Some(carrier)
        };
        assert!(riders[..2].iter().all(held));
        assert!(!riders[2..].iter().any(held));
    }

    #[test]
    fn choice_sources_accept_every_documented_form() {
        for deck in [json!({ "variant": "Atlas" }), json!("Atlas"), json!("atlas")] {
            let source = json!({ "type": "deck", "deck": deck });
            assert!(serde_json::from_value::<JsChoiceSource>(source).is_ok());
        }
        for card in [json!(3), json!([3, 1, 0])] {
            let source = json!({ "type": "collection", "card": card });
            assert!(serde_json::from_value::<JsChoiceSource>(source).is_ok());
        }
    }
}
